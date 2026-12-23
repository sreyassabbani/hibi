//! Local, path-scoped snapshots of saved documents, and the History dialog over them and the
//! note's undo tree. As `History.tsx` in Electron.
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use hibi_theme::{Colors, metrics, type_scale};
use rune::{El, Family, Key, KeyEvent, ScrollSpec, Span, TextEdit, TextStyle, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};

use crate::history_points::{self as points, Lines};
use crate::undo_tree::{Change, Tree};
use crate::{State, UI, color, editing, session::Origin, ui, undo_history};

const LIMIT: usize = 100;
const MAX_TOTAL: u64 = 64 * 1024 * 1024;
const MAX_COPY: u64 = 2 * 1024 * 1024;
const GAP_MS: u128 = 180_000;

#[derive(Default)]
pub struct History {
    pub folder: Option<PathBuf>,
    panel: Option<Panel>,
    /// Asking before every note's undo steps go.
    confirm_clear: bool,
    /// Writes undo trees off the UI thread.
    pub writer: crate::disk::Writer,
    /// What the kept undo steps take up, shared with the writer's saves.
    sizes: Arc<Mutex<undo_history::Sizes>>,
    /// Milliseconds tests move the clock ahead by.
    pub skew: u64,
}

struct Panel {
    note: usize,
    versions: Vec<Version>,
    all_steps: bool,
    entries: Vec<Entry>,
    selected: Option<usize>,
    preview: Vec<Lines>,
    /// The note as the entries were read.
    revision: u64,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    /// A step taken along undo and redo, from All steps.
    Step(Option<usize>),
    /// A point, returned to as one new edit.
    Point(Option<usize>),
    Version(usize),
}

struct Entry {
    target: Target,
    label: String,
    /// Depth in the tree of steps, from 1.
    level: usize,
}

struct Version {
    path: PathBuf,
    time: u128,
    automatic: bool,
    size: u64,
}

fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn entries(dir: &Path) -> io::Result<Vec<Version>> {
    let mut versions = Vec::new();
    let files = match fs::read_dir(dir) {
        Ok(files) => files,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(versions),
        Err(err) => return Err(err),
    };
    for file in files {
        let file = file?;
        let name = file.file_name();
        let Some((time, kind)) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".txt"))
            .and_then(|n| n.split_once('-'))
        else {
            continue;
        };
        let Ok(time) = time.parse() else { continue };
        if !matches!(kind, "auto" | "manual") || !file.file_type()?.is_file() {
            continue;
        }
        versions.push(Version {
            path: file.path(),
            time,
            automatic: kind == "auto",
            size: file.metadata()?.len(),
        });
    }
    versions.sort_by_key(|a| std::cmp::Reverse(a.time));
    Ok(versions)
}

fn read(version: &Version) -> io::Result<String> {
    let mut source = String::new();
    fs::File::open(&version.path)?
        .take(MAX_COPY + 1)
        .read_to_string(&mut source)?;
    if source.len() as u64 > MAX_COPY {
        return Err(io::Error::other("This copy is larger than 2 MiB."));
    }
    Ok(source)
}

impl History {
    fn directory(&self, path: &Path) -> Option<PathBuf> {
        Some(undo_history::directory(self.folder.as_ref()?, path))
    }

    pub fn now(&self) -> u64 {
        clock() + self.skew
    }

    /// Keeps the note's undo tree as of this save, or removes it when that's turned off.
    pub fn save_undo(&mut self, path: &Path, tree: &Tree, enabled: bool) -> io::Result<()> {
        let Some(root) = self.folder.clone() else {
            return Ok(());
        };
        if !enabled {
            self.writer.flush();
            return undo_history::forget(&undo_history::directory(&root, path));
        }
        let (path, tree, sizes) = (path.to_owned(), tree.clone(), self.sizes.clone());
        self.writer
            .run("Couldn’t keep undo history.".into(), move || {
                let mut sizes = sizes.lock().unwrap_or_else(PoisonError::into_inner);
                undo_history::save(&root, &path, &tree, &mut sizes)
            });
        Ok(())
    }

    pub fn load_undo(&self, path: &Path, edit: &mut TextEdit, tree: &mut Tree) {
        self.writer.flush();
        if let Some(dir) = self.directory(path) {
            undo_history::load(&dir, edit, tree);
        }
    }

    /// Removes every note's kept undo steps.
    pub fn clear_undo(&self) -> io::Result<()> {
        self.writer.flush();
        self.folder
            .as_deref()
            .map_or(Ok(()), undo_history::clear_all)
    }

    pub fn moved(&mut self, from: PathBuf, to: PathBuf) {
        if let Some(root) = self.folder.clone() {
            let sizes = self.sizes.clone();
            self.writer
                .run("Couldn’t move undo history.".into(), move || {
                    let moved = undo_history::relocate(&root, &from, &to);
                    sizes.lock().unwrap_or_else(PoisonError::into_inner).reset();
                    moved
                });
        }
    }

    pub fn trashed(&mut self, path: PathBuf) {
        if let Some(root) = self.folder.clone() {
            self.writer
                .run("Couldn’t remove undo history.".into(), move || {
                    undo_history::trashed(&root, &path)
                });
        }
    }

    pub fn prune_missing(&mut self) {
        if let Some(root) = self.folder.clone() {
            let now = self.now();
            self.writer
                .run("Couldn’t tidy undo history.".into(), move || {
                    undo_history::prune_missing(&root, now)
                });
        }
    }

    /// Keeps a moved file's saved versions and undo with it.
    pub fn relocate(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (Some(old), Some(new)) = (self.directory(from), self.directory(to)) else {
            return Ok(());
        };
        if !old.is_dir() {
            return Ok(());
        }
        self.sizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reset();
        if !new.exists() {
            return fs::rename(old, new);
        }
        // Versions of an earlier file at this path stay beside the moved ones.
        for entry in fs::read_dir(&old)? {
            let entry = entry?;
            fs::rename(entry.path(), new.join(entry.file_name()))?;
        }
        fs::remove_dir(old)
    }

    /// Whether a History dialog is up.
    pub fn open(&self) -> bool {
        self.panel.is_some() || self.confirm_clear
    }

    pub fn ask_clear(&mut self) {
        self.confirm_clear = true;
    }

    /// Record the old bytes before replacing a file. Returns when the version holding them
    /// was kept.
    pub fn before(&self, path: &Path, source: &str) -> io::Result<Option<u64>> {
        self.keep(path, source, true, true)
    }

    pub fn after(&self, path: &Path, source: &str, automatic: bool) -> io::Result<Option<u64>> {
        self.keep(path, source, automatic, false)
    }

    fn keep(
        &self,
        path: &Path,
        source: &str,
        automatic: bool,
        before: bool,
    ) -> io::Result<Option<u64>> {
        let Some(dir) = self.directory(path) else {
            return Ok(None);
        };
        if source.len() as u64 > MAX_COPY {
            return Ok(None);
        }
        let mut versions = entries(&dir)?;
        let time = u128::from(self.now());
        if let Some(last) = versions.first() {
            if last.size == source.len() as u64 && read(last)? == source {
                // A manual save promotes a matching autosave so it survives automatic pruning.
                if !automatic && last.automatic {
                    fs::rename(&last.path, dir.join(format!("{}-manual.txt", last.time)))?;
                }
                return Ok(Some(last.time as u64));
            }
            if !before && automatic && time.saturating_sub(last.time) < GAP_MS {
                return Ok(None);
            }
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        let time = versions.first().map_or(time, |v| time.max(v.time + 1));
        let kind = if automatic { "auto" } else { "manual" };
        hibi_workspace::write_atomic(&dir.join(format!("{time}-{kind}.txt")), source)?;
        let mut intervals = HashSet::new();
        if automatic {
            intervals.insert(interval(time, time));
        }
        let mut i = 0;
        while i < versions.len() {
            let version = &versions[i];
            if version.automatic && !intervals.insert(interval(time, version.time)) {
                fs::remove_file(&version.path)?;
                versions.remove(i);
            } else {
                i += 1;
            }
        }
        let mut size = versions.iter().map(|v| v.size).sum::<u64>() + source.len() as u64;
        while versions.len() >= LIMIT || size > MAX_TOTAL {
            let old = versions
                .iter()
                .rposition(|v| v.automatic)
                .unwrap_or(versions.len() - 1);
            let old = versions.remove(old);
            fs::remove_file(old.path)?;
            size -= old.size;
        }
        Ok(Some(time as u64))
    }
}

fn interval(now: u128, time: u128) -> (u128, u128) {
    const HOUR: u128 = 60 * 60 * 1000;
    const DAY: u128 = 24 * HOUR;
    let age = now.saturating_sub(time);
    let width = if age >= 7 * DAY {
        DAY
    } else if age >= DAY {
        HOUR
    } else {
        GAP_MS
    };
    (width, time / width)
}

/// The steps as a tree, oldest first. A step undo replaced sits one level in, under the step
/// it left from.
fn step_entries(tree: &Tree, now: u64) -> Vec<Entry> {
    if tree.steps.is_empty() {
        return Vec::new();
    }
    let children = points::children(tree);
    let current = |step| {
        if step == tree.current {
            " · Current"
        } else {
            ""
        }
    };
    let mut entries = vec![Entry {
        target: Target::Step(None),
        label: format!("{}{}", points::Reason::Oldest.label(), current(None)),
        level: 1,
    }];
    // Depth first without recursion: a line of steps can be long.
    let top = &children[0];
    let mut walk: Vec<(usize, usize)> = top
        .iter()
        .rev()
        .map(|&i| (i, if Some(&i) == top.last() { 2 } else { 3 }))
        .collect();
    while let Some((i, level)) = walk.pop() {
        let step = &tree.steps[i];
        entries.push(Entry {
            target: Target::Step(Some(i)),
            label: format!(
                "{} · {}{}",
                points::step_time(step.time, now),
                points::summary(tree, step.parent, Some(i)),
                current(Some(i))
            ),
            level,
        });
        let next = &children[i + 1];
        walk.extend(next.iter().rev().map(|&child| {
            let branch = usize::from(Some(&child) != next.last());
            (child, level + branch)
        }));
    }
    entries
}

/// Points to return to and saved versions, newest first.
fn point_entries(tree: &Tree, versions: &[Version], now: u64) -> Vec<Entry> {
    let oldest = versions.last().map_or(u64::MAX, |v| v.time as u64);
    let found = points::points(tree, now, oldest);
    let listed: HashSet<Option<usize>> = found.iter().map(|p| p.step).collect();
    // A point's summary covers the edits since the point before it.
    let previous = |step: usize| {
        let mut parent = tree.steps[step].parent;
        while let Some(i) = parent.filter(|_| !listed.contains(&parent)) {
            parent = tree.steps[i].parent;
        }
        parent
    };
    let mut entries: Vec<(u64, Entry)> = found
        .iter()
        .map(|point| {
            let mut label = format!(
                "{} · {}",
                points::date_time(point.time),
                point.reason.label()
            );
            if let Some(i) = point.step {
                label = format!(
                    "{label} · {}",
                    points::summary(tree, previous(i), point.step)
                );
            }
            let entry = Entry {
                target: Target::Point(point.step),
                label,
                level: 1,
            };
            (point.time, entry)
        })
        .collect();
    let saved: Vec<points::Saved> = versions
        .iter()
        .map(|v| points::Saved {
            time: v.time as u64,
            automatic: v.automatic,
        })
        .collect();
    let times: Vec<u64> = found.iter().map(|p| p.time).collect();
    for (i, show) in points::shown(&saved, now, tree, &times)
        .into_iter()
        .enumerate()
    {
        if show {
            let time = saved[i].time;
            let entry = Entry {
                target: Target::Version(i),
                label: format!("{} · Saved version", points::date_time(time)),
                level: 1,
            };
            entries.push((time, entry));
        }
    }
    entries.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    entries.into_iter().map(|(_, entry)| entry).collect()
}

/// Reads the entries of the list shown, choosing the current step in All steps.
fn list(s: &mut State, all_steps: bool) {
    let now = s.history.now();
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let tree = &s.notes[panel.note].tree;
    panel.all_steps = all_steps;
    panel.selected = None;
    panel.preview.clear();
    panel.revision = tree.revision;
    panel.entries = if all_steps {
        step_entries(tree, now)
    } else {
        point_entries(tree, &panel.versions, now)
    };
    if all_steps
        && let Some(i) = panel
            .entries
            .iter()
            .position(|e| e.target == Target::Step(tree.current))
    {
        select(s, i);
    }
}

pub fn show(s: &mut State, tx: &mut Tx) {
    let Some(index) = s.active_note() else { return };
    let mut panel = Panel {
        note: index,
        versions: Vec::new(),
        all_steps: false,
        entries: Vec::new(),
        selected: None,
        preview: Vec::new(),
        revision: 0,
        error: None,
    };
    if let Origin::File(path) = &s.notes[index].origin
        && let Some(dir) = s.history.directory(path)
    {
        match entries(&dir) {
            Ok(versions) => panel.versions = versions,
            Err(err) => panel.error = Some(format!("Couldn’t read history. {err}")),
        }
    }
    s.history.panel = Some(panel);
    list(s, false);
    tx.focus(LIST, false);
}

/// A capture of History over a note with an abandoned branch.
pub fn points_scene(s: &mut State) {
    s.samples();
    let edit = |s: &mut State, seconds: u64, change: fn(&mut TextEdit)| {
        s.history.skew += seconds * 1000;
        let now = s.history.now();
        let note = &mut s.notes[0];
        change(&mut note.edit);
        note.tree.observe(&note.edit, now);
        note.reparse(&s.parser);
    };
    edit(s, 0, |e| {
        e.set_caret(e.text.len());
        e.undo_group(|e| e.insert("\nThe first thought of the morning, kept.\n"));
    });
    edit(s, 20, |e| {
        e.undo_group(|e| e.insert("Then a second thought, which was taken back.\n"));
    });
    edit(s, 20, TextEdit::undo);
    edit(s, 30, |e| {
        e.undo_group(|e| e.insert("A different direction altogether.\n"));
    });
    s.history.panel = Some(Panel {
        note: 0,
        versions: Vec::new(),
        all_steps: false,
        entries: Vec::new(),
        selected: None,
        preview: Vec::new(),
        revision: 0,
        error: None,
    });
    list(s, false);
    select(s, 0);
}

pub fn steps_scene(s: &mut State) {
    points_scene(s);
    list(s, true);
    select(s, 2);
}

fn close(s: &mut State, tx: &mut Tx) {
    s.history.panel = None;
    s.focus_active(tx);
}

fn select(s: &mut State, i: usize) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let note = &s.notes[panel.note];
    let Some(entry) = panel.entries.get(i) else {
        return;
    };
    // The entries name steps by place, which an edit or a reload since may have moved.
    if panel.revision != note.tree.revision {
        panel.selected = None;
        panel.preview.clear();
        panel.error = Some(STALE.into());
        return;
    }
    let current = &note.edit.text;
    let hunks = match entry.target {
        Target::Step(step) | Target::Point(step) => Ok(note.tree.hunks(note.tree.current, step)),
        Target::Version(at) => read(&panel.versions[at]).map(|version| {
            Change::between(current, &version)
                .map(|c| crate::undo_tree::Hunk {
                    from: c.at,
                    to: c.at + c.removed.len(),
                    insert: c.inserted,
                })
                .into_iter()
                .collect()
        }),
    };
    match hunks {
        Ok(hunks) => {
            panel.selected = Some(i);
            panel.preview = points::change_lines(current, &hunks);
            panel.error = None;
        }
        Err(err) => {
            panel.selected = None;
            panel.preview.clear();
            panel.error = Some(format!("Couldn’t open this version. {err}"));
        }
    }
}

/// Takes the note back to the chosen entry.
fn act(s: &mut State, tx: &mut Tx) {
    let Some(panel) = &s.history.panel else {
        return;
    };
    let Some(target) = panel.selected.map(|i| panel.entries[i].target) else {
        return;
    };
    let index = panel.note;
    let note = &mut s.notes[index];
    if target == Target::Step(note.tree.current) {
        return;
    }
    // Offsets and steps read before an edit made since would change other text.
    let stale = panel.revision != note.tree.revision;
    let done = !stale
        && match target {
            Target::Step(step) => note.tree.go(&mut note.edit, step),
            Target::Point(step) => {
                let mut hunks = note.tree.hunks(note.tree.current, step);
                hunks.retain(|h| note.edit.text.get(h.from..h.to) != Some(&h.insert));
                // Later changes first, so earlier offsets stay as they are.
                note.edit.undo_group(|edit| {
                    for h in hunks.iter().rev() {
                        editing::replace(edit, h.from..h.to, &h.insert);
                    }
                });
                true
            }
            Target::Version(at) => match read(&panel.versions[at]) {
                Ok(source) => {
                    if let Some(c) = Change::between(&note.edit.text, &source) {
                        editing::replace(&mut note.edit, c.at..c.at + c.removed.len(), &c.inserted);
                    }
                    true
                }
                Err(err) => {
                    let message = format!("Couldn’t open this version. {err}");
                    if let Some(panel) = &mut s.history.panel {
                        panel.error = Some(message);
                    }
                    return;
                }
            },
        };
    if !done {
        if let Some(panel) = &mut s.history.panel {
            panel.error = Some(STALE.into());
        }
        return;
    }
    s.history.panel = None;
    s.edited(index, tx);
    s.focus_active(tx);
}

fn keep_history(s: &mut State, _: &mut Tx) {
    s.history.confirm_clear = false;
}

/// Forgets open notes' undo steps and every note's kept ones.
fn clear_history(s: &mut State, _: &mut Tx) {
    s.history.confirm_clear = false;
    for note in &mut s.notes {
        note.edit.clear_history();
        note.tree = Tree::new(&note.edit.text);
    }
    if let Err(err) = s.history.clear_undo() {
        s.ui.error = Some(format!("Couldn’t remove saved undo history. {err}"));
    }
}

fn confirm_clear(k: &Kit, overlays: &mut Vec<El>) {
    let actions = row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new("Cancel")
                .on_press(keep_history)
                .build(k)
                .key("cancel-clear-undo-history"),
        )
        .child(
            crate::ui::danger_button(k, "Clear")
                .on_press(clear_history)
                .build(k)
                .key("confirm-clear-undo-history"),
        );
    Dialog::alert("clear-undo", "Clear undo history?")
        .description("Open and closed notes lose their undo steps. You can’t undo this.")
        .open(true)
        .width(400.0)
        .fit()
        .close_button(false)
        .on_close_tx(keep_history)
        .child(actions)
        .build(k, overlays);
}

const STALE: &str = "The note changed while History was open. Open it again.";

const LIST: &str = "history-entries";

/// Arrows, Home, End and Return in the list, as a listbox and a tree take them.
pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(panel) = &s.history.panel else {
        return false;
    };
    if panel.entries.is_empty() || !tx.focus_within(LIST) {
        return false;
    }
    let last = panel.entries.len() - 1;
    let at = panel.selected;
    let level = |i: usize| panel.entries[i].level;
    let next = match event.key {
        Key::Down => Some(at.map_or(0, |i| (i + 1).min(last))),
        Key::Up => Some(at.map_or(0, |i| i.saturating_sub(1))),
        Key::Home => Some(0),
        Key::End => Some(last),
        // As in a tree, Left goes to the item holding this one, Right to the first it holds.
        Key::Left if panel.all_steps => {
            at.and_then(|i| (0..i).rev().find(|&j| level(j) < level(i)))
        }
        Key::Right if panel.all_steps => at
            .filter(|&i| i < last && level(i + 1) > level(i))
            .map(|i| i + 1),
        Key::Enter => {
            act(s, tx);
            return true;
        }
        _ => return false,
    };
    if let Some(next) = next {
        select(s, next);
        tx.scroll_into_view_in(LIST, entry_key(s, next));
    }
    true
}

/// The element key of entry `i`.
fn entry_key(s: &State, i: usize) -> String {
    let Some(panel) = &s.history.panel else {
        return String::new();
    };
    match panel.entries[i].target {
        Target::Step(step) => {
            format!("history-step-{}", step.map_or(-1, |i| i as isize))
        }
        Target::Point(step) => {
            format!("history-point-{}", step.map_or(-1, |i| i as isize))
        }
        Target::Version(at) => format!("history-version-{at}"),
    }
}

/// The changed text with its surrounding lines, removed text struck and added text underlined.
fn changes(lines: &[Lines], theme: &Colors) -> El {
    let mut summary = String::new();
    let (mut spans, mut struck) = (Vec::new(), Vec::new());
    let deleted = color(theme.status_danger);
    let inserted = color(theme.accent);
    for (i, change) in lines.iter().enumerate() {
        if i > 0 {
            summary.push_str("\n…\n");
        }
        summary.push_str(&change.before);
        let start = summary.len();
        summary.push_str(&change.removed);
        let middle = summary.len();
        summary.push_str(&change.added);
        let end = summary.len();
        summary.push_str(&change.after);
        if middle > start {
            spans.push(Span::new(start, middle).color(deleted));
            struck.push((start, middle));
        }
        if end > middle {
            let mut added = Span::new(middle, end).color(inserted);
            added.underline = Some(inserted);
            spans.push(added);
        }
    }
    let mono = TextStyle::new(type_scale::UI, 400.0)
        .family(Family::Named(type_scale::FONT_MONO))
        .lh(type_scale::UI * 1.6);
    let mut shown = text(summary).font(mono).wrap().spans(spans);
    for (start, end) in struck {
        shown = shown.strike(start, end, Some(deleted));
    }
    shown
}

fn note_of_list(message: &str) -> El {
    text(message.to_owned()).font(UI).wrap()
}

pub fn overlay(s: &State, window: (f32, f32), k: &Kit, overlays: &mut Vec<El>) {
    if s.history.confirm_clear {
        return confirm_clear(k, overlays);
    }
    let Some(panel) = &s.history.panel else {
        return;
    };
    let theme = &s.ui.scheme(true).colors;
    let height = (window.1 * 0.5).clamp(160.0, 440.0);
    let mode = |label: &'static str, all_steps: bool, key: &'static str| {
        Button::new(label)
            .variant(if panel.all_steps == all_steps {
                ButtonVariant::Submit
            } else {
                ButtonVariant::default()
            })
            .on_press(move |s: &mut State, tx: &mut Tx| {
                list(s, all_steps);
                tx.focus(LIST, false);
            })
            .build(k)
            .key(key)
    };
    let mut body = col().padding(metrics::SPACE_4).gap(metrics::SPACE_3).child(
        row()
            .gap(metrics::SPACE_1)
            .child(mode("Points", false, "history-points"))
            .child(mode("All steps", true, "history-steps")),
    );
    if panel.entries.is_empty() {
        body = body.child(
            note_of_list(if panel.all_steps {
                "This note has no undo steps yet."
            } else {
                "Points to return to appear as you edit and save this note."
            })
            .key("history-empty"),
        );
    } else {
        let current = s.notes[panel.note].tree.current;
        let mut rows = col()
            .key(LIST)
            .focusable(true)
            .w(240.0)
            .h(height)
            .gap(metrics::SPACE_1)
            .clip_rounded(0.0)
            .scroll(ScrollSpec::default());
        for (i, entry) in panel.entries.iter().enumerate() {
            let chosen = panel.selected == Some(i);
            let weight = if entry.target == Target::Step(current) {
                600.0
            } else {
                400.0
            };
            let ink = if chosen {
                theme.selection_ink
            } else {
                theme.ink
            };
            let item = row()
                .w_full()
                .padding(metrics::SPACE_2)
                .radius(metrics::RADIUS_CONTROL)
                .hover(color(theme.hover))
                .preserve_focus_on_press(true)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    select(s, i);
                    tx.focus(LIST, false);
                })
                // Indented by its depth in the tree of steps.
                .child(row().w((entry.level - 1).min(8) as f32 * metrics::SPACE_3))
                .child(
                    text(entry.label.clone())
                        .font(TextStyle { weight, ..UI })
                        .color(color(ink))
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                );
            let item = if chosen {
                ui::selected(
                    item,
                    "history-selection",
                    color(theme.selection),
                    metrics::RADIUS_CONTROL,
                )
            } else {
                item
            };
            rows = rows.child(item.key(entry_key(s, i)));
        }
        let preview = match panel.selected {
            None => note_of_list("Choose a point to see what returning to it changes."),
            Some(_) if panel.preview.is_empty() => note_of_list("The text is the same as now."),
            Some(_) => changes(&panel.preview, theme),
        };
        body = body.child(
            row().w_full().gap(metrics::SPACE_3).child(rows).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .h(height)
                    .padding(metrics::SPACE_3)
                    .radius(metrics::RADIUS_CONTROL)
                    .fill(color(theme.surface))
                    .clip_rounded(metrics::RADIUS_CONTROL)
                    .scroll(ScrollSpec::default())
                    .child(preview.key("history-preview")),
            ),
        );
    }
    if let Some(error) = &panel.error {
        body = body.child(
            note_of_list(error)
                .color(color(theme.status_danger))
                .key("history-error"),
        );
    }
    let usable = panel
        .selected
        .is_some_and(|i| panel.entries[i].target != Target::Step(s.notes[panel.note].tree.current));
    let action = if panel.all_steps {
        Button::new("Go to step")
    } else {
        Button::new("Restore")
    };
    body = body.child(
        row()
            .w_full()
            .gap(metrics::SPACE_2)
            .justify_end()
            .child(
                Button::new("Cancel")
                    .on_press(close)
                    .build(k)
                    .key("history-cancel"),
            )
            .child(
                action
                    .variant(ButtonVariant::Submit)
                    .disabled(!usable)
                    .on_press(act)
                    .build(k)
                    .key(if panel.all_steps {
                        "history-go-to-step"
                    } else {
                        "history-restore"
                    }),
            ),
    );
    Dialog::new("note-history", "History")
        .open(true)
        .width(674.0)
        .fit()
        .on_close_tx(close)
        .child(body)
        .build(k, overlays);
}
