//! Daily notes in the app: Open today's daily note, and keeping today's note's lists of changed
//! notes up to date while Hibi runs.
//!
//! The folder is read on its own thread after it changes, when a workspace opens and when the
//! date changes. A note that is open gets the change in its buffer, which autosave writes.

pub mod menu;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hibi_lezer_md::Span;
use hibi_workspace::daily::{self as notes, Date, Day, Layout, Memory, Report, Request, Zoned};
use hibi_workspace::{Entry, write_atomic_if_unchanged};
use rune::{TextEdit, Tx, WakeKey, Waker};

use crate::session::{Note, Origin, State, Tab};

const WAKE: WakeKey = WakeKey::new(0x4849_4244);
/// Seconds after the last change on disk before reading the folder, and at most after the first.
const QUIET: f64 = 2.0;
const LONGEST: f64 = 10.0;
/// A note typed in this recently is left alone for now.
const TYPING: f64 = 2.0;
/// A timer doesn't run while the computer sleeps, so the date is looked at this often.
const DATE_CHECK: f64 = 900.0;

type Slot = Arc<Mutex<Option<io::Result<Report>>>>;

#[derive(Default)]
pub struct Daily {
    /// Replaces the computer's clock, for tests and scenes.
    pub clock: Option<Zoned>,
    waker: Option<Waker>,
    /// The workspace and day the rest belongs to.
    watching: Option<(PathBuf, Date)>,
    /// The folder changed since the last poll.
    changed: bool,
    due: Option<f64>,
    first_change: Option<f64>,
    /// The next run also looks at an earlier day.
    past: bool,
    running: Option<Slot>,
    /// A result that still has to reach its notes.
    waiting: Option<Report>,
    /// When each note was last edited.
    typed: HashMap<usize, f64>,
    memory: Memory,
}

impl Daily {
    fn now(&self) -> Zoned {
        self.clock.clone().unwrap_or_else(Zoned::now)
    }

    pub fn today(&self) -> Date {
        self.now().date()
    }

    pub fn attach_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    pub fn changed_on_disk(&mut self) {
        self.changed = true;
    }

    /// The workspace's files went from `old` to `new`. Outside Git only this sees deletions.
    pub fn rescanned(&mut self, old: &[Entry], new: &[Entry]) {
        let notes = |entries: &[Entry]| -> BTreeSet<String> {
            entries
                .iter()
                .filter(|e| !e.dir && e.path.ends_with(".md"))
                .map(|e| e.path.clone())
                .collect()
        };
        let (old, new) = (notes(old), notes(new));
        self.memory.deleted.extend(old.difference(&new).cloned());
        for path in new.difference(&old) {
            self.memory.deleted.remove(path);
        }
    }

    /// Whether a run is being read or waiting to reach its note.
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.changed || self.due.is_some() || self.running.is_some() || self.waiting.is_some()
    }
}

fn prefs(s: &State) -> Option<(&Path, &crate::prefs::WorkspacePrefs)> {
    let root = s.workspace.as_ref()?.root.as_path();
    Some((root, s.ui.prefs.canonical_workspace_prefs(root)?))
}

/// Whether the open workspace has daily notes.
pub fn enabled(s: &State) -> bool {
    prefs(s).is_some_and(|(_, prefs)| prefs.daily_notes)
}

fn logged_root(s: &State) -> Option<PathBuf> {
    prefs(s)
        .filter(|(_, prefs)| prefs.daily_notes && prefs.daily_log)
        .map(|(root, _)| root.to_owned())
}

/// Where the workspace keeps its daily notes.
pub fn layout(s: &State) -> Layout {
    Layout::detect(s.workspace_files().iter().map(String::as_str))
}

/// Dates in these are only text.
const PROTECTED: [&str; 15] = [
    "Frontmatter",
    "FencedCode",
    "CodeBlock",
    "InlineCode",
    "InlineMath",
    "InlineMathLines",
    "BlockMath",
    "HTMLBlock",
    "CommentBlock",
    "Comment",
    "HTMLTag",
    "WikiLink",
    "Link",
    "Image",
    "URL",
];

/// Whether an `@` at byte `at` can't start a date.
fn protected(nodes: &[Span], at: usize) -> bool {
    nodes
        .iter()
        .any(|n| n.from <= at && at < n.to && PROTECTED.contains(&n.kind))
}

/// The byte ranges where an `@` can't start a date, sorted and apart. Nodes come in the order
/// they start, so one pass joins them.
fn protected_ranges(nodes: &[Span]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for n in nodes.iter().filter(|n| PROTECTED.contains(&n.kind)) {
        match ranges.last_mut() {
            Some(last) if n.from <= last.end => last.end = last.end.max(n.to),
            _ => ranges.push(n.from..n.to),
        }
    }
    ranges
}

/// Each `@2026.12.20` in a note and its day. They are links only where daily notes are on.
pub fn mentions(text: &str, nodes: &[Span]) -> impl Iterator<Item = (Range<usize>, Date)> {
    // Found on the first mention, as most notes have none.
    let ranges = std::cell::OnceCell::new();
    notes::mentions(text).filter(move |(range, _)| {
        let ranges: &Vec<Range<usize>> = ranges.get_or_init(|| protected_ranges(nodes));
        let after = ranges.partition_point(|r| r.end <= range.start);
        ranges.get(after).is_none_or(|r| r.start > range.start)
    })
}

pub fn open_today(s: &mut State, tx: &mut Tx) {
    open_day(s, s.daily.today(), tx);
}

/// Opens a day's note, creating it empty if there is none.
pub fn open_day(s: &mut State, date: Date, tx: &mut Tx) {
    if !enabled(s) {
        return;
    }
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        return;
    };
    let rel = layout(s).path(date);
    let path = root.join(&rel);
    if !path.exists() {
        let created = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| write_atomic_if_unchanged(&path, "", None));
        if let Err(err) = created {
            s.error = Some(format!("Couldn’t create {rel}. {err}"));
            return;
        }
        s.rescan();
    }
    s.open_workspace_file(&rel, tx);
}

/// Note `index` was just edited.
pub fn edited(s: &mut State, index: usize, now: f64) {
    s.daily.typed.insert(index, now);
    let edit = &s.notes[index].edit;
    s.suggest.typed = Some((edit.model_id(), edit.content_revision(), edit.focus));
}

fn start(s: &mut State, root: PathBuf) {
    let slot: Slot = Arc::default();
    let request = Request {
        root,
        now: s.daily.now(),
        past: std::mem::take(&mut s.daily.past),
        memory: s.daily.memory.clone(),
    };
    let (result, waker) = (slot.clone(), s.daily.waker.clone());
    std::thread::spawn(move || {
        let report = notes::collect(request);
        *result.lock().unwrap_or_else(|e| e.into_inner()) = Some(report);
        if let Some(wake) = waker {
            wake();
        }
    });
    s.daily.running = Some(slot);
}

fn receive(s: &mut State) {
    let Some(report) = s
        .daily
        .running
        .as_ref()
        .and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).take())
    else {
        return;
    };
    s.daily.running = None;
    let mut report = match report {
        Ok(report) => report,
        Err(err) => {
            eprintln!("Hibi: Couldn’t list today’s changes. {err}");
            return;
        }
    };
    // A run that outlived its day or workspace says nothing about this one.
    let current = s.daily.watching.as_ref().is_some_and(|(root, date)| {
        *date == report.date && report.memory.root.as_deref() == Some(root)
    });
    if !current {
        return;
    }
    let memory = std::mem::take(&mut report.memory);
    s.daily.memory.deleted.extend(memory.deleted);
    s.daily.memory.born.extend(memory.born);
    s.daily.memory.old.extend(memory.old);
    // Earlier days still to be written stay.
    if report.past.is_empty()
        && let Some(waiting) = s.daily.waiting.take()
    {
        report.past = waiting.past;
    }
    s.daily.waiting = Some(report);
}

/// Runs on every frame the app is awake. Returns whether anything shown changed.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(root) = logged_root(s) else {
        if s.daily.watching.take().is_some() {
            s.daily.waiting = None;
            s.daily.due = None;
            s.daily.first_change = None;
            tx.cancel_wake(WAKE);
        }
        s.daily.changed = false;
        return false;
    };
    let time = s.daily.now();
    let watching = (root.clone(), time.date());
    if s.daily.watching.as_ref() != Some(&watching) {
        if s.daily
            .watching
            .as_ref()
            .is_some_and(|(old, _)| *old == root)
        {
            // A new day: what was made yesterday is old now.
            let memory = &mut s.daily.memory;
            memory.old.append(&mut memory.born);
            memory.deleted.clear();
        } else {
            s.daily.memory = Memory::default();
        }
        s.daily.watching = Some(watching);
        s.daily.waiting = None;
        s.daily.past = true;
        s.daily.changed = true;
    }
    s.daily.memory.root = Some(root.clone());
    if std::mem::take(&mut s.daily.changed) {
        let first = *s.daily.first_change.get_or_insert(now);
        s.daily.due = Some((now + QUIET).min(first + LONGEST));
    }
    receive(s);
    let mut visible = false;
    let mut retry = false;
    if let Some(report) = s.daily.waiting.take() {
        let today = update(s, &root, &report.today, false, now, tx);
        visible = today == Updated::Changed;
        let mut later = today == Updated::Later;
        // Oldest first, and none after one that couldn't be written: it would hide that one
        // from the next look.
        for day in &report.past {
            match update(s, &root, day, true, now, tx) {
                Updated::Unchanged => {}
                Updated::Changed => visible = true,
                stopped => {
                    later |= stopped == Updated::Later;
                    break;
                }
            }
        }
        if later {
            retry = true;
            s.daily.waiting = Some(report);
        }
    }
    if s.daily.running.is_none() && s.daily.due.is_some_and(|due| now >= due) {
        s.daily.due = None;
        s.daily.first_change = None;
        start(s, root);
    }
    let midnight = time
        .date()
        .tomorrow()
        .ok()
        .and_then(|day| day.to_zoned(time.time_zone().clone()).ok())
        .map_or(DATE_CHECK, |next| {
            (next.timestamp().as_second() - time.timestamp().as_second()) as f64 + 1.0
        });
    let mut wake = now + midnight.min(DATE_CHECK);
    if s.daily.running.is_some() || retry {
        wake = now + if retry { 0.5 } else { 0.1 };
    }
    if let Some(due) = s.daily.due
        && s.daily.running.is_none()
    {
        wake = wake.min(due);
    }
    tx.wake_at_key(WAKE, wake);
    visible
}

#[derive(PartialEq)]
enum Updated {
    Unchanged,
    Changed,
    /// Someone is typing in it.
    Later,
    /// It has something to settle first.
    Blocked,
}

/// Brings one daily note's lists up to date, in its buffer if it is open. An earlier day's note
/// only gains them or entries in them.
fn update(s: &mut State, root: &Path, day: &Day, earlier: bool, now: f64, tx: &mut Tx) -> Updated {
    let path = root.join(&day.path);
    let edits = |text: &str| {
        if earlier {
            notes::backfill(text, &day.lists)
        } else {
            notes::rewrite(text, &day.lists)
        }
    };
    let open = s
        .notes
        .iter()
        .position(|note| matches!(&note.origin, Origin::File(p) if *p == path))
        .filter(|&i| s.tabs.contains(&Tab::Note(i)) || s.notes[i].changed());
    if let Some(i) = open {
        // A change from elsewhere comes in first, or saving would look like a clash with it.
        s.sync_from_disk(i);
        let note = &s.notes[i];
        let changes = edits(&note.edit.text);
        // A conflicted buffer isn't saved, and an undone step is still to be redone.
        if changes.is_empty() {
            return Updated::Unchanged;
        }
        if note.conflict.is_some() || note.edit.history_len().1 > 0 {
            return Updated::Blocked;
        }
        let typed = s.daily.typed.get(&i).copied();
        if note.edit.is_composing() || typed.is_some_and(|at| now - at < TYPING) {
            return Updated::Later;
        }
        let clean = !note.changed();
        let spot = |edit: &TextEdit| (edit.model_id(), edit.content_revision(), edit.focus);
        let at_trigger = s.suggest.typed == Some(spot(&note.edit));
        amend(&mut s.notes[i], &changes);
        s.edited(i, tx);
        // That edit wasn't typed: it neither counts as typing nor opens or closes the `@` menu.
        match typed {
            Some(at) => s.daily.typed.insert(i, at),
            None => s.daily.typed.remove(&i),
        };
        s.suggest.typed = at_trigger.then(|| spot(&s.notes[i].edit));
        if clean && !s.ui.prefs.autosave.enabled {
            s.write_note(i, true);
        }
        return Updated::Changed;
    }
    if earlier {
        let new = !path.exists();
        return match notes::write_day(root, day) {
            Ok(false) => Updated::Unchanged,
            Ok(true) => {
                if new {
                    s.rescan();
                }
                Updated::Changed
            }
            Err(err) => {
                // Read again, in case it was only changing just then.
                s.daily.changed = true;
                s.daily.past = true;
                eprintln!("Hibi: Couldn’t update {}. {err}", day.path);
                Updated::Blocked
            }
        };
    }
    let before = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return Updated::Unchanged,
    };
    let text = before.as_deref().unwrap_or("");
    let changes = edits(text);
    if changes.is_empty() {
        return Updated::Unchanged;
    }
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            write_atomic_if_unchanged(&path, &notes::apply(text, &changes), before.as_deref())
        });
    match written {
        Ok(true) => {
            if before.is_none() {
                s.rescan();
            }
            Updated::Changed
        }
        // It changed while being read. The next run sees the new text.
        Ok(false) => {
            s.daily.changed = true;
            Updated::Unchanged
        }
        Err(err) => {
            s.error = Some(format!("Couldn’t update {}. {err}", day.path));
            Updated::Changed
        }
    }
}

/// Makes `edits` part of the last undo step, so undoing what was typed isn't preceded by undoing
/// lists nobody typed. The caret stays on its text, and before text added where it is.
fn amend(note: &mut Note, edits: &[notes::Edit]) {
    let mut carets = note.edit.carets();
    let mut text = note.edit.text.clone();
    for (range, insert) in edits.iter().rev() {
        let follow = |at: usize| {
            if at <= range.start {
                at
            } else if at >= range.end {
                at - range.len() + insert.len()
            } else {
                range.start + insert.len().min(at - range.start)
            }
        };
        for caret in &mut carets {
            (caret.anchor, caret.focus) = (follow(caret.anchor), follow(caret.focus));
        }
        text.replace_range(range.clone(), insert);
    }
    note.edit.amend_text(text);
    // Rune maps carets across everything from the first edit to the last, so put them back.
    let spots = |carets: &[rune::Caret]| -> Vec<(usize, usize)> {
        carets.iter().map(|c| (c.anchor, c.focus)).collect()
    };
    if spots(&note.edit.carets()) != spots(&carets) {
        note.edit.set_carets(carets[0], carets[1..].iter().copied());
    }
}

/// A note with its lists, and the `@` menu open below them, for the `daily` scene.
pub fn scene(s: &mut State) {
    let dir = std::env::temp_dir().join("hibi-native-scene-daily");
    let _ = std::fs::remove_dir_all(&dir);
    let note = "# Sunday\n\nGym, then write up the lab from @2026.12.18.\n\n%% LIST CREATED %%\n- [[Lab report]]\n- [[Reading list]]\n%% END %%\n%% LIST MODIFIED %%\n- [[Roadmap]]\n%% END %%\n%% LIST DELETED %%\n%% END %%\n\nCall the lab @";
    for (path, text) in [
        ("2026/12/18.md", "Friday\n"),
        ("2026/12/19.md", "Saturday\n"),
        ("2026/12/20.md", note),
        ("Lab report.md", "# Lab report\n"),
        ("Reading list.md", "# Reading list\n"),
        ("Roadmap.md", "# Roadmap\n"),
    ] {
        let file = dir.join(path);
        let _ = std::fs::create_dir_all(file.parent().expect("parent"));
        let _ = std::fs::write(file, text);
    }
    if let Err(err) = s.open_workspace(&dir) {
        s.error = Some(err.to_string());
        return;
    }
    let root = dir.canonicalize().unwrap_or(dir);
    s.ui.prefs.edit_workspace(&root, |w| w.daily_notes = true);
    s.daily.clock = "2026-12-20T10:00[UTC]".parse().ok();
    if let Some(ws) = &mut s.workspace {
        ws.name = "Notes".into();
        for folder in ["2026", "2026/12"] {
            ws.tree.set_expanded(folder, true);
        }
    }
    if s.open_file(&root.join("2026/12/20.md")).is_ok()
        && let Some(i) = s.active_note()
    {
        let edit = &mut *s.notes[i].edit;
        edit.set_caret(edit.text.len());
        edit.focused = true;
        edited(s, i, 0.0);
    }
}

#[cfg(test)]
mod amend_tests {
    use super::*;

    #[test]
    fn several_edits_keep_every_caret_and_stay_in_the_last_undo_step() {
        let mut state = State::load(None).unwrap();
        state.add(
            "test.md".into(),
            Origin::Draft,
            "a\n[one]\nmiddle 🌱\n[two]\nend\n".into(),
        );
        let note = state.notes.last_mut().unwrap();
        let before = note.edit.text.clone();
        note.edit.set_caret(0);
        note.edit.insert("z");
        // One caret between the edits, one after both and the primary inside the second.
        let at = |text: &str, find: &str| text.find(find).unwrap();
        let spots = ["two", "middle", "end"].map(|find| at(&note.edit.text, find));
        note.edit.set_caret(spots[0] + 1);
        assert!(note.edit.add_caret(spots[1]));
        assert!(note.edit.add_caret(spots[2]));
        let one = at(&note.edit.text, "one");
        let two = at(&note.edit.text, "two");
        let steps = note.edit.history_len();
        amend(
            note,
            &[
                (one..one + 3, "first list".into()),
                (two..two + 3, "2".into()),
            ],
        );
        let text = note.edit.text.clone();
        assert_eq!(text, "za\n[first list]\nmiddle 🌱\n[2]\nend\n");
        let focus: Vec<usize> = note.edit.carets().iter().map(|c| c.focus).collect();
        assert_eq!(
            focus,
            [at(&text, "2]") + 1, at(&text, "middle"), at(&text, "end")]
        );
        assert_eq!(note.edit.history_len(), steps);
        note.edit.undo();
        assert_eq!(note.edit.text, before);
    }
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn mentions_skip_the_same_places_as_the_single_check() {
        let source = "@2026.01.01 `@2026.01.02` [@2026.01.03](a) **@2026.01.04**\n\n```\n@2026.01.05\n```\n\n[[@2026.01.06]] ![x](@2026.01.07) @2026.01.08\n\n> <!-- @2026.01.09 --> @2026.01.10\n"
            .repeat(50);
        let nodes = hibi_lezer_md::parse(&source).unwrap();
        let slow: Vec<_> = notes::mentions(&source)
            .filter(|(range, _)| !protected(&nodes, range.start))
            .collect();
        assert!(!slow.is_empty() && slow.len() < notes::mentions(&source).count());
        assert_eq!(mentions(&source, &nodes).collect::<Vec<_>>(), slow);
    }
}
