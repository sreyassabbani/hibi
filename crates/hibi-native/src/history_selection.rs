//! History of a selection: what counts as the passage, following it back through the versions,
//! and the timeline of the passage alone, which stands where the note's timeline did. See
//! "History of a selection" in docs/history-plan.md.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use hibi_lezer_md::{Parser, Span};
use rune::{El, FieldMenuContext, PopupItem, PopupMenu, Tx, Waker};

use super::{
    DELETED, Panel, Target, compare, load, read_more, rebuild, refresh, relist, reveal_selected,
};
use crate::editing;
use crate::history_text::follow;
use crate::history_timeline::{At, Input, Key, Moment, Timeline, system_zone};
use crate::session::{Note, State};

/// How many commits past the text cap are read at once while the passage goes on.
const MORE: usize = 20;

/// What the panel is narrowed to.
pub(super) struct Scope {
    /// The passage in the note as the panel read it.
    range: Range<usize>,
    /// Texts the note had before a change was put back into the passage, with where it was in
    /// each, newest first.
    known: Vec<(Arc<str>, Range<usize>)>,
    /// Each text the timeline lists, whole, and where the passage is in it.
    placed: HashMap<At<Target>, (Arc<str>, Range<usize>)>,
    /// The note's timeline, while the passage is followed back through it.
    job: Option<(Receiver<Vec<Range<usize>>>, Timeline<Target>)>,
    /// Commits the passage goes back to that aren't read.
    unread: Vec<usize>,
    /// Versions that can't be read, so nothing is known of the passage in them.
    pub(super) unreadable: usize,
}

impl Scope {
    fn new(range: Range<usize>) -> Self {
        Self {
            range,
            known: Vec::new(),
            placed: HashMap::new(),
            job: None,
            unread: Vec::new(),
            unreadable: 0,
        }
    }

    pub(super) fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// Whether the passage is still being followed, or read.
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn reading(&self) -> bool {
        !self.unread.is_empty()
    }

    /// How many lines of its note come before the passage in the text `at`.
    pub(super) fn lines_above(&self, at: At<Target>) -> u32 {
        self.placed.get(&at).map_or(0, |(text, range)| {
            text[..range.start].matches('\n').count() as u32
        })
    }

    /// What to put around the passage of the text `at` so that it renders as it does in its
    /// note: a part of a code block, of math or of a table means nothing alone.
    pub(super) fn frame(&self, at: At<Target>, parser: &Parser) -> (String, String) {
        self.placed
            .get(&at)
            .map_or_else(Default::default, |(text, range)| {
                frame(text, &parser.parse(text).unwrap_or_default(), range)
            })
    }

    /// Follows the edit that put `with` where `range` of the passage was.
    pub(super) fn edited(&mut self, before: Arc<str>, range: &Range<usize>, with: &str) {
        self.known.insert(0, (before, self.range.clone()));
        self.range.end = self.range.end - range.len() + with.len();
    }
}

/// Code, math and tables need their fences or header to render as themselves.
fn frame(text: &str, nodes: &[Span], range: &Range<usize>) -> (String, String) {
    let holds = |n: &&Span| n.from <= range.start && range.end <= n.to;
    let line = |from: usize| text[from..].split('\n').next().unwrap_or_default();
    let block = nodes
        .iter()
        .filter(holds)
        .find(|n| matches!(n.kind, "FencedCode" | "BlockMath" | "Table"));
    let Some(node) = block else {
        return Default::default();
    };
    let opening = line(node.from);
    let inside = range.start > node.from + opening.len();
    match node.kind {
        "Table" => {
            let delimiter = line((node.from + opening.len() + 1).min(node.to));
            if range.start > node.from + opening.len() + 1 + delimiter.len() {
                (format!("{opening}\n{delimiter}\n"), String::new())
            } else {
                Default::default()
            }
        }
        _ => {
            let source = &text[node.from..node.to];
            let closing = source.rsplit('\n').next().unwrap_or_default();
            let before = if inside {
                format!("{opening}\n")
            } else {
                String::new()
            };
            let after = if range.end + closing.len() < node.to {
                format!("\n{closing}")
            } else {
                String::new()
            };
            (before, after)
        }
    }
}

/// The nodes whose syntax goes with what they format.
fn formats(kind: &str) -> bool {
    kind.starts_with("ATXHeading")
        || matches!(
            kind,
            "Emphasis"
                | "StrongEmphasis"
                | "Strikethrough"
                | "Highlight"
                | "InlineCode"
                | "InlineMath"
                | "Link"
                | "Image"
                | "Autolink"
                | "WikiLink"
                | "Embed"
                | "Superscript"
                | "Subscript"
                | "FencedCode"
                | "BlockMath"
        )
}

/// Takes in the syntax the formatted view hides around whatever `range` covers all of.
fn with_syntax(text: &str, nodes: &[Span], mut range: Range<usize>) -> Range<usize> {
    let mut marks: Vec<Range<usize>> = nodes
        .iter()
        .filter(|n| n.kind.ends_with("Mark") || matches!(n.kind, "URL" | "LinkTitle" | "CodeInfo"))
        .map(|n| n.from..n.to)
        .collect();
    marks.sort_by_key(|mark| mark.start);
    let blank = |at: usize| text.as_bytes()[at].is_ascii_whitespace();
    loop {
        let before = range.clone();
        for node in nodes.iter().filter(|n| formats(n.kind)) {
            if node.from >= range.end || node.to <= range.start {
                continue;
            }
            // Where its writing starts and ends, past what marks it.
            let (mut start, mut end) = (node.from, node.to);
            let wiki = text[node.from..node.to].strip_prefix("[[");
            if let Some(inner) = wiki {
                start = node.from + 2 + inner.find('|').map_or(0, |at| at + 1);
                end = node.to - 2.min(node.to - start);
            }
            while start < end {
                match marks.iter().find(|m| m.start <= start && start < m.end) {
                    Some(mark) => start = mark.end,
                    None if blank(start) => start += 1,
                    None => break,
                }
            }
            while end > start {
                match marks.iter().find(|m| m.start < end && end <= m.end) {
                    Some(mark) => end = mark.start,
                    None if blank(end - 1) => end -= 1,
                    None => break,
                }
            }
            if range.start <= start && range.end >= end {
                range = range.start.min(node.from)..range.end.max(node.to);
            }
        }
        if range == before {
            return range;
        }
    }
}

/// The passage a selection stands for: without the blank space at its ends, with the hidden
/// syntax of what it covers, and in whole words, since that is how it is followed. `None` when
/// nothing is written in it.
pub(super) fn passage(text: &str, nodes: &[Span], selected: Range<usize>) -> Option<Range<usize>> {
    let trim = |range: Range<usize>| {
        let part = &text[range.clone()];
        let start = range.start + (part.len() - part.trim_start().len());
        start..start + part.trim().len()
    };
    let range = trim(selected);
    if range.is_empty() {
        return None;
    }
    let mut range = trim(with_syntax(text, nodes, range));
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let before = |at: usize| text[..at].chars().next_back();
    let after = |at: usize| text[at..].chars().next();
    while word(after(range.start)) && word(before(range.start)) {
        range.start -= before(range.start).map_or(1, char::len_utf8);
    }
    while word(before(range.end)) && word(after(range.end)) {
        range.end += after(range.end).map_or(1, char::len_utf8);
    }
    Some(range)
}

const MENU_ITEM: &str = "history-selection";

/// Adds "History of selection" to the editor's own context menu.
pub(crate) fn menu(field: El) -> El {
    field.field_menu(
        |s: &mut State, context: &FieldMenuContext, menu: PopupMenu| {
            let (a, b) = context.selection();
            let text = s.active_note().map(|i| &s.notes[i].edit.text);
            let written = text
                .and_then(|text| text.get(a..b))
                .is_some_and(|part| !part.trim().is_empty());
            let item = PopupItem::new(MENU_ITEM, "History of selection").enabled(written);
            menu.separator().item(item)
        },
        |s: &mut State, id: &str, _, tx: &mut Tx| {
            if id == MENU_ITEM && !s.modal() {
                super::show_selection(s, tx);
            }
        },
    )
}

/// Whether the pane in use has writing selected, which "History of selection" needs.
pub(crate) fn selected(s: &State) -> bool {
    s.active_note().is_some_and(|i| {
        let edit = &s.notes[i].edit;
        !edit.text[editing::selection(edit)].trim().is_empty()
    })
}

/// The passage of `note`'s selection, unless it is the whole note, whose history is the note's.
pub(super) fn scope_of(note: &Note) -> Option<Scope> {
    let text = &note.edit.text;
    let range = passage(text, note.nodes(), editing::selection(&note.edit))?;
    let whole = text[..range.start].trim().is_empty() && text[range.end..].trim().is_empty();
    (!whole).then(|| Scope::new(range))
}

/// The timeline of the passage, from the note's and where the passage is in its moments.
fn narrowed(
    scope: &mut Scope,
    whole: &Timeline<Target>,
    ranges: &[Range<usize>],
    clock: u64,
) -> Timeline<Target> {
    let now = whole.text(At::Now).cloned().unwrap_or_default();
    let readable: Vec<(&Moment<Target>, bool)> =
        whole.every().filter(|(m, _)| m.text.is_some()).collect();
    let cut = |text: &str, range: &Range<usize>| Arc::<str>::from(&text[range.clone()]);
    let mut parts: Vec<(Moment<Target>, bool)> = Vec::new();
    scope.placed = HashMap::from([(At::Now, (now.clone(), scope.range()))]);
    let reached = readable.len().min(ranges.len());
    for (i, &(moment, hidden)) in readable.iter().take(reached).enumerate() {
        let text = moment.text.clone().unwrap_or_default();
        let part = cut(&text, &ranges[i]);
        // It changed the passage, or is where the passage first appeared. The oldest one
        // followed isn't known to be that while older ones wait to be read.
        let changed = match readable.get(i + 1).zip(ranges.get(i + 1)) {
            Some(((older, _), range)) => older
                .text
                .as_ref()
                .is_some_and(|older| older[range.clone()] != *part),
            None => i + 1 < readable.len() || scope.unread.is_empty(),
        };
        if changed || hidden {
            scope
                .placed
                .insert(At::Moment(moment.id), (text, ranges[i].clone()));
            let mut moment = moment.clone();
            moment.text = Some(part);
            parts.push((moment, hidden));
        }
    }
    let older = parts
        .iter()
        .position(|&(_, hidden)| hidden)
        .map(|at| parts.remove(at).0);
    let input = Input {
        now: cut(&now, &scope.range),
        local: Vec::new(),
        commits: parts.into_iter().map(|(moment, _)| moment).collect(),
        older,
    };
    Timeline::new(input, clock, system_zone)
}

/// Follows the passage through `whole`, the note's timeline, off the UI thread. Puts the
/// passage's timeline in the panel if that takes no longer than `wait`, and else leaves it to
/// [`take`].
pub(super) fn follow_back(
    panel: &mut Panel,
    whole: Timeline<Target>,
    clock: u64,
    wait: Duration,
    wake: Option<Waker>,
) {
    let Some(scope) = &mut panel.scope else {
        panel.timeline = whole;
        return;
    };
    // Up to the first commit that isn't read: passing over it could lose the passage.
    let mut texts = Vec::new();
    scope.unread.clear();
    scope.unreadable = 0;
    for (moment, _) in whole.every() {
        match (&moment.text, moment.id) {
            (Some(text), _) if scope.unread.is_empty() => texts.push(text.clone()),
            (None, Target::Git(at)) if moment.pending && scope.unread.len() < MORE => {
                scope.unread.push(at);
            }
            (None, id) if !moment.pending => {
                let why = panel.unreadable.get(&id);
                scope.unreadable += usize::from(why.is_none_or(|why| why != DELETED));
            }
            _ => {}
        }
    }
    let mut known = vec![(panel.now.clone(), scope.range())];
    known.extend(scope.known.iter().cloned());
    let job = load::spawn(wake, move || follow(&known, &texts));
    match job.recv_timeout(wait) {
        Ok(ranges) => {
            scope.job = None;
            panel.timeline = settle(scope, &whole, &ranges, clock);
        }
        Err(_) => scope.job = Some((job, whole)),
    }
}

/// [`narrowed`], with what remains to be read forgotten once the passage is known to end.
fn settle(
    scope: &mut Scope,
    whole: &Timeline<Target>,
    ranges: &[Range<usize>],
    clock: u64,
) -> Timeline<Target> {
    let readable = whole.every().filter(|(m, _)| m.text.is_some()).count();
    let before_unread = whole
        .every()
        .take_while(|(m, _)| !m.pending)
        .filter(|(m, _)| m.text.is_some())
        .count();
    if ranges.len() < before_unread.min(readable) {
        scope.unread.clear();
    }
    narrowed(scope, whole, ranges, clock)
}

/// Takes the passage's timeline once it is followed. Whether it came.
pub(super) fn take(panel: &mut Panel, clock: u64) -> bool {
    let Some(scope) = &mut panel.scope else {
        return false;
    };
    let Some(ranges) = scope.job.as_ref().and_then(|(job, _)| job.try_recv().ok()) else {
        return false;
    };
    let Some((_, whole)) = scope.job.take() else {
        return false;
    };
    panel.timeline = settle(scope, &whole, &ranges, clock);
    true
}

/// Reads the next commits the passage goes back to.
pub(super) fn read_on(s: &mut State, tx: Option<&mut Tx>) {
    let unread = s.history.panel.as_ref().and_then(|panel| {
        let scope = panel
            .scope
            .as_ref()
            .filter(|scope| !scope.busy() && !panel.all_steps)?;
        Some(scope.unread.clone()).filter(|unread| !unread.is_empty())
    });
    if let Some(unread) = unread {
        read_more(s, unread, tx);
    }
}

/// Shows the whole note again, on the version that was selected.
pub(super) fn leave(s: &mut State, tx: &mut Tx) {
    let now = s.history.now();
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let Some(_) = panel.scope.take() else {
        return;
    };
    let version = |key: Option<Key<Target>>| {
        key.map(|key| panel.timeline.restore(key).map_or(key, Key::Moment))
    };
    let (selected, second) = (version(panel.selected), version(panel.second));
    (panel.selected, panel.second, panel.pinned) = (selected, second, selected);
    rebuild(panel, now, Duration::ZERO, None);
    relist(s);
    if let Some(panel) = &mut s.history.panel {
        panel.pinned = panel.selected.and_then(|key| compare::resolve(panel, key));
    }
    refresh(s, Some(tx));
    reveal_selected(s, tx);
}

/// Puts `older`, the passage as a version had it, in place of the passage, and selects it.
pub(super) fn restore(note: &mut Note, range: Range<usize>, older: &str) {
    let mut older = older.to_owned();
    // In the note's own line endings, which the diff shows nothing of.
    let text = &note.edit.text;
    let lines = text.matches('\n').count();
    let crlf = text.matches("\r\n").count();
    if lines > 0 && crlf == lines {
        older = older.replace("\r\n", "\n").replace('\n', "\r\n");
    } else if lines > 0 && crlf == 0 {
        older = older.replace("\r\n", "\n");
    }
    let from = range.start;
    editing::replace(&mut note.edit, range, &older);
    note.edit.set_selection(from, from + older.len());
}

#[cfg(test)]
#[path = "history_selection_tests.rs"]
mod tests;
