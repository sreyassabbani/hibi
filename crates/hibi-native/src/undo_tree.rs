//! A note's undo steps as a tree. Rune keeps one line of undo and redo and drops the redo
//! steps at the next edit. This tree follows that line, so it keeps the steps Rune drops as
//! branches, times every step, and can hand Rune the line through any state again.
//! As `DocumentSession` in Electron.

use crate::snapshot::Snapshot;
use rune::TextEdit;
use serde_json::{Value, json};

/// A pause this long starts a new step.
pub const PAUSE: u64 = 5_000;
/// Steady typing starts a new step this often.
pub const TYPING: u64 = 3 * 60 * 1000;
/// An edit that changes this many UTF-16 units, such as a paste, is a step of its own.
pub const LARGE: usize = 200;
/// Past these, branches go first, oldest first, then the oldest steps.
const MAX_STEPS: usize = 512;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const JOIN_OPERATIONS: u32 = 256;
const JOIN_BYTES: usize = 128 * 1024;
/// One replacement: the bytes at `at` that were `removed` are now `inserted`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub at: usize,
    pub removed: String,
    pub inserted: String,
}

impl Change {
    /// Only trust a single splice from this exact editor revision. Grouped edits,
    /// replacement buffers and history jumps can skip revisions.
    fn splice(before: &str, version: Option<(u64, u64)>, edit: &TextEdit) -> Option<Self> {
        let delta = edit.last_edit()?;
        if version != Some((edit.model_id(), delta.prev_rev))
            || delta.new_rev != edit.content_revision()
            || before.len() + delta.inserted as usize != edit.text.len() + delta.removed as usize
        {
            return None;
        }
        let at = delta.at as usize;
        Some(Self {
            at,
            removed: before.get(at..at + delta.removed as usize)?.to_owned(),
            inserted: edit.text.get(at..at + delta.inserted as usize)?.to_owned(),
        })
    }

    /// The one replacement that takes `from` to `to`, or `None` when they're the same.
    pub fn between(from: &str, to: &str) -> Option<Self> {
        if from == to {
            return None;
        }
        let (a, b) = (from.as_bytes(), to.as_bytes());
        // Compare whole chunks first when Rune has no usable splice.
        const CHUNK: usize = 4096;
        let same = a
            .as_chunks::<CHUNK>()
            .0
            .iter()
            .zip(b.as_chunks::<CHUNK>().0.iter())
            .take_while(|(x, y)| x == y)
            .count()
            * CHUNK;
        let mut start = same
            + a[same..]
                .iter()
                .zip(&b[same..])
                .take_while(|(x, y)| x == y)
                .count();
        while !from.is_char_boundary(start) || !to.is_char_boundary(start) {
            start -= 1;
        }
        let (x, y) = (&a[start..], &b[start..]);
        let same = x
            .rchunks_exact(CHUNK)
            .zip(y.rchunks_exact(CHUNK))
            .take_while(|(x, y)| x == y)
            .count()
            * CHUNK;
        let mut end = same
            + x[..x.len() - same]
                .iter()
                .rev()
                .zip(y[..y.len() - same].iter().rev())
                .take_while(|(x, y)| x == y)
                .count();
        while !from.is_char_boundary(a.len() - end) || !to.is_char_boundary(b.len() - end) {
            end -= 1;
        }
        Some(Self {
            at: start,
            removed: from[start..a.len() - end].to_owned(),
            inserted: to[start..b.len() - end].to_owned(),
        })
    }

    /// Replaces `old` with `new` at `at`, if `old` is there.
    fn swap(text: &mut String, at: usize, old: &str, new: &str) -> bool {
        let end = at.saturating_add(old.len());
        if text.get(at..end) != Some(old) {
            return false;
        }
        text.replace_range(at..end, new);
        true
    }

    pub fn apply(&self, text: &mut String) -> bool {
        Self::swap(text, self.at, &self.removed, &self.inserted)
    }

    pub fn revert(&self, text: &mut String) -> bool {
        Self::swap(text, self.at, &self.inserted, &self.removed)
    }

    /// UTF-16 units it removes and inserts.
    pub fn units(&self) -> usize {
        self.removed.encode_utf16().count() + self.inserted.encode_utf16().count()
    }

    fn bytes(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }

    /// `first` and then `next` as one replacement, as [`Self::between`] would find it, without
    /// building either text. `text` is the one between them. The outer `None` means they don't
    /// fit it, and the inner one that together they change nothing.
    fn joined(first: &Self, next: &Self, text: &str) -> Option<Option<Self>> {
        let made = first.at..first.at + first.inserted.len();
        let taken = next.at..next.at + next.removed.len();
        if text.get(made.clone())? != first.inserted || text.get(taken.clone())? != next.removed {
            return None;
        }
        // The stretch of `text` that holds both.
        let (from, to) = (made.start.min(taken.start), made.end.max(taken.end));
        let removed = [&text[from..made.start], &first.removed, &text[made.end..to]].concat();
        let inserted = [
            &text[from..taken.start],
            &next.inserted,
            &text[taken.end..to],
        ]
        .concat();
        if removed == inserted {
            return Some(None);
        }
        let before = Around {
            head: &text[..from],
            mid: &removed,
            tail: &text[to..],
        };
        let after = Around {
            mid: &inserted,
            ..before
        };
        let shorter = before.len().min(after.len());
        let mut start = from;
        while start < shorter && before.byte(start) == after.byte(start) {
            start += 1;
        }
        while !before.boundary(start) || !after.boundary(start) {
            start -= 1;
        }
        // Both end in the same tail, which needs no reading.
        let most = shorter - start;
        let mut end = before.tail.len().min(most);
        while end < most && before.byte(before.len() - end - 1) == after.byte(after.len() - end - 1)
        {
            end += 1;
        }
        while !before.boundary(before.len() - end) || !after.boundary(after.len() - end) {
            end -= 1;
        }
        Some(Some(Self {
            at: start,
            removed: before.slice(start, before.len() - end),
            inserted: after.slice(start, after.len() - end),
        }))
    }
}

/// A text in three parts, read as one.
#[derive(Clone, Copy)]
struct Around<'a> {
    head: &'a str,
    mid: &'a str,
    tail: &'a str,
}

impl Around<'_> {
    fn len(&self) -> usize {
        self.head.len() + self.mid.len() + self.tail.len()
    }

    fn byte(&self, at: usize) -> u8 {
        let (head, mid) = (self.head.len(), self.head.len() + self.mid.len());
        if at < head {
            self.head.as_bytes()[at]
        } else if at < mid {
            self.mid.as_bytes()[at - head]
        } else {
            self.tail.as_bytes()[at - mid]
        }
    }

    fn boundary(&self, at: usize) -> bool {
        at == 0 || at == self.len() || (self.byte(at) as i8) >= -0x40
    }

    fn slice(&self, from: usize, to: usize) -> String {
        let mut out = String::with_capacity(to - from);
        let mut start = 0;
        for part in [self.head, self.mid, self.tail] {
            let end = start + part.len();
            if from < end && to > start {
                out.push_str(&part[from.max(start) - start..to.min(end) - start]);
            }
            start = end;
        }
        out
    }
}

/// Where a [`Change`] happened and how many bytes it took out and put in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Splice {
    pub at: usize,
    pub removed: usize,
    pub inserted: usize,
}

/// Bytes `from..to` of a starting text replaced with `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

/// Adds a replacement of `len` bytes at `at`, in the text `hunks` lead to, to `hunks`, which
/// stay sorted, apart from each other and in the starting text's offsets.
pub fn compose(hunks: &mut Vec<Hunk>, at: usize, len: usize, insert: &str) {
    let end = at + len;
    // Where each hunk's text starts in the current document, less where it started.
    let mut delta = 0isize;
    let shift = |n: usize, by: isize| n.saturating_add_signed(by);
    let grows = |h: &Hunk| h.insert.len() as isize - (h.to - h.from) as isize;
    let mut first = 0;
    while first < hunks.len() && shift(hunks[first].from, delta) + hunks[first].insert.len() < at {
        delta += grows(&hunks[first]);
        first += 1;
    }
    let mut after = delta;
    let mut last = first;
    let mut last_delta = delta;
    while last < hunks.len() && shift(hunks[last].from, after) <= end {
        last_delta = after;
        after += grows(&hunks[last]);
        last += 1;
    }
    let mut hunk = Hunk {
        from: shift(at, -delta),
        to: shift(end, -after),
        insert: insert.to_owned(),
    };
    if first < last {
        let head = &hunks[first];
        let start = shift(head.from, delta);
        if start <= at {
            hunk.from = head.from;
            hunk.insert.insert_str(0, &head.insert[..at - start]);
        }
        let tail = &hunks[last - 1];
        let start = shift(tail.from, last_delta);
        if start + tail.insert.len() >= end {
            hunk.to = tail.to;
            hunk.insert.push_str(&tail.insert[end - start..]);
        }
    }
    hunks.splice(first..last, [hunk]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The step whose state this one leaves, earlier in the list. `None` is the oldest state.
    pub parent: Option<usize>,
    pub change: Change,
    pub started: u64,
    pub time: u64,
    pub operations: u32,
    /// Part of the same Rune undo step as its parent.
    pub joined: bool,
    /// Where redo goes from here.
    pub next: Option<usize>,
    /// When a save kept this step's text as a saved version.
    pub saved: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    /// In the order they were made, so parents come first.
    pub steps: Vec<Step>,
    pub current: Option<usize>,
    /// Where redo goes from the oldest state.
    pub root_next: Option<usize>,
    pub root_saved: Option<u64>,
    /// The note's text, the state at `current`.
    pub text: Snapshot,
    /// Changes whenever the steps or the current one do.
    pub revision: u64,
    /// Rune's undo and redo counts when last seen.
    depth: (usize, usize),
    group_id: u64,
    version: Option<(u64, u64)>,
    /// Whether the current step may still take more typing.
    open: bool,
    /// The last edit took its whole step back; this says whether that step was joined.
    emptied: Option<bool>,
}

impl Tree {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned().into(),
            ..Default::default()
        }
    }

    /// Share the saved file with the undo cursor until the next modification.
    pub fn snapshot(&self, text: String) -> Snapshot {
        if *self.text == text {
            self.text.clone()
        } else {
            text.into()
        }
    }

    pub fn next_of(&self, at: Option<usize>) -> Option<usize> {
        at.map_or(self.root_next, |i| self.steps[i].next)
    }

    fn set_next(&mut self, at: Option<usize>, next: Option<usize>) {
        match at {
            Some(i) => self.steps[i].next = next,
            None => self.root_next = next,
        }
    }

    /// The steps from the oldest state to `at`, oldest first.
    pub fn path(&self, at: Option<usize>) -> Vec<usize> {
        let mut path: Vec<usize> = std::iter::successors(at, |&i| self.steps[i].parent).collect();
        path.reverse();
        path
    }

    /// The steps to undo from `from` and redo to reach `to`, in the order to take them.
    pub fn route(&self, from: Option<usize>, to: Option<usize>) -> (Vec<usize>, Vec<usize>) {
        let (a, b) = (self.path(from), self.path(to));
        let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        (
            a[shared..].iter().rev().copied().collect(),
            b[shared..].to_vec(),
        )
    }

    /// One set of replacements that takes the text of state `from` to that of `to`.
    pub fn hunks(&self, from: Option<usize>, to: Option<usize>) -> Vec<Hunk> {
        let (undo, redo) = self.route(from, to);
        let mut hunks = Vec::new();
        for i in undo {
            let c = &self.steps[i].change;
            compose(&mut hunks, c.at, c.inserted.len(), &c.removed);
        }
        for i in redo {
            let c = &self.steps[i].change;
            compose(&mut hunks, c.at, c.removed.len(), &c.inserted);
        }
        hunks
    }

    /// The text of state `at`; `None` if the stored steps don't fit each other.
    pub fn text_of(&self, at: Option<usize>) -> Option<String> {
        let (undo, redo) = self.route(self.current, at);
        let mut text = self.text.to_string();
        let fits = undo.iter().all(|&i| self.steps[i].change.revert(&mut text))
            && redo.iter().all(|&i| self.steps[i].change.apply(&mut text));
        fits.then_some(text)
    }

    /// The Rune model and revision last seen.
    pub fn version(&self) -> Option<(u64, u64)> {
        self.version
    }

    /// Follow Rune and return the one replacement the last edit made.
    /// Undo and redo return `None`, which leaves the caller to parse the whole note.
    pub fn observe(&mut self, edit: &TextEdit, now: u64) -> Option<Splice> {
        let (undo, redo) = edit.history_len();
        let previous = self
            .version
            .replace((edit.model_id(), edit.content_revision()));
        let (undid, redid) = std::mem::replace(&mut self.depth, (undo, redo));
        let group_id = std::mem::replace(&mut self.group_id, edit.history_group_id());
        // Neither the text nor the history moved, so there is nothing to compare.
        if previous == self.version && (undid, redid) == (undo, redo) {
            return None;
        }
        let text = edit.text.as_str();
        if redo > redid {
            self.open = false;
            if &*self.text != text && !self.travel(true, redo - redid, text) {
                self.record(text, true, now);
            }
        } else if redo < redid && (redo > 0 || self.reaches(false, redid, text).is_some()) {
            self.open = false;
            if &*self.text != text && !self.travel(false, redid - redo, text) {
                self.record(text, true, now);
            }
        } else {
            // A splice says what changed; only without one are the texts compared.
            let change = Change::splice(&self.text, previous, edit)
                .or_else(|| Change::between(&self.text, text))?;
            if change.removed == change.inserted {
                return None;
            }
            let new_step = redid > 0
                || undo > undid
                || self.emptied == Some(false)
                || group_id != self.group_id;
            return self.record_change(text, change, new_step, now);
        }
        None
    }

    /// The state `groups` Rune steps back or ahead, if its text is `expect`.
    fn reaches(&self, back: bool, groups: usize, expect: &str) -> Option<Option<usize>> {
        let mut at = self.current;
        for _ in 0..groups {
            if back {
                loop {
                    let step = &self.steps[at?];
                    at = step.parent;
                    if !step.joined {
                        break;
                    }
                }
            } else {
                at = Some(self.next_of(at)?);
                while let Some(next) = self.next_of(at).filter(|&i| self.steps[i].joined) {
                    at = Some(next);
                }
            }
        }
        (self.text_of(at)? == expect).then_some(at)
    }

    /// Moves along undo or redo to where Rune went. False when the tree can't say where.
    fn travel(&mut self, back: bool, groups: usize, expect: &str) -> bool {
        let found = self.reaches(back, groups, expect).or_else(|| {
            // Rune's steps and these can differ after trimming: find the text itself.
            let line: Vec<Option<usize>> = if back {
                let mut line: Vec<_> = self.path(self.current).into_iter().map(Some).collect();
                line.pop();
                line.reverse();
                line.push(None);
                line
            } else {
                std::iter::successors(self.next_of(self.current), |&i| self.steps[i].next)
                    .map(Some)
                    .collect()
            };
            // One working text follows the line, a step at a time.
            let mut text = self.text.to_string();
            let mut from = self.current;
            for at in line {
                let fits = if back {
                    from.is_some_and(|i| self.steps[i].change.revert(&mut text))
                } else {
                    at.is_some_and(|i| self.steps[i].change.apply(&mut text))
                };
                if !fits {
                    return None;
                }
                if text == expect {
                    return Some(at);
                }
                from = at;
            }
            None
        });
        // Several Rune steps were recorded as one: keep the state between them too.
        let Some(to) = found else {
            return back && self.split(expect);
        };
        self.point(to);
        self.current = to;
        self.text = expect.to_owned().into();
        self.revision += 1;
        true
    }

    /// Puts a state reading `text` between the current step and its parent, and goes there.
    fn split(&mut self, text: &str) -> bool {
        let Some(i) = self.current else { return false };
        let mut parent = self.text.to_string();
        if !self.steps[i].change.revert(&mut parent) {
            return false;
        }
        let (Some(first), Some(second)) = (
            Change::between(&parent, text),
            Change::between(text, &self.text),
        ) else {
            return false;
        };
        let mut between = self.steps[i].clone();
        between.change = first;
        between.saved = None;
        // It goes before step `i`, so the steps from there on move up one.
        let moved = |at: &mut Option<usize>| *at = at.map(|n| if n >= i { n + 1 } else { n });
        for step in &mut self.steps {
            moved(&mut step.parent);
            moved(&mut step.next);
        }
        moved(&mut self.root_next);
        let parent = self.steps[i].parent;
        if self.next_of(parent) == Some(i + 1) {
            self.set_next(parent, Some(i));
        }
        between.next = Some(i + 1);
        between.parent = parent;
        self.steps[i].parent = Some(i);
        self.steps[i].joined = false;
        self.steps[i].change = second;
        self.steps.insert(i, between);
        self.current = Some(i);
        self.text = text.to_owned().into();
        self.revision += 1;
        true
    }

    /// Whether every step fits the state it leaves from, as a stored tree must.
    pub fn fits(&self) -> bool {
        let Some(mut text) = self.text_of(None) else {
            return false;
        };
        let mut children = vec![Vec::new(); self.steps.len() + 1];
        for (i, step) in self.steps.iter().enumerate() {
            children[step.parent.map_or(0, |p| p + 1)].push(i);
        }
        // Each step is applied on the way down and taken back on the way up.
        let mut walk: Vec<(usize, bool)> = children[0].iter().map(|&i| (i, false)).collect();
        while let Some((i, done)) = walk.pop() {
            let change = &self.steps[i].change;
            if done {
                if !change.revert(&mut text) {
                    return false;
                }
                continue;
            }
            if !change.apply(&mut text) {
                return false;
            }
            walk.push((i, true));
            walk.extend(children[i + 1].iter().map(|&child| (child, false)));
        }
        true
    }

    /// Makes redo lead to `to` from every state before it.
    fn point(&mut self, to: Option<usize>) {
        let mut from = None;
        for i in self.path(to) {
            self.set_next(from, Some(i));
            from = Some(i);
        }
    }

    fn record(&mut self, text: &str, new_step: bool, now: u64) -> Option<Splice> {
        let change = Change::between(&self.text, text)?;
        self.record_change(text, change, new_step, now)
    }

    fn record_change(
        &mut self,
        text: &str,
        change: Change,
        new_step: bool,
        now: u64,
    ) -> Option<Splice> {
        let splice = Splice {
            at: change.at,
            removed: change.removed.len(),
            inserted: change.inserted.len(),
        };
        let large = change.units() >= LARGE;
        let join = self
            .current
            .filter(|&i| !new_step && !large && self.open && self.takes_more(i, now));
        self.emptied = None;
        // Apply only the splice. The saved snapshot detaches once on the first edit.
        if let Some(i) = join
            && change.removed.is_empty()
            && self.steps[i].change.removed.is_empty()
            && change.at == self.steps[i].change.at + self.steps[i].change.inserted.len()
        {
            let step = &mut self.steps[i];
            step.change.inserted.push_str(&change.inserted);
            step.operations += 1;
            step.time = now;
            change.apply(self.text.make_mut());
        } else if let Some(i) = join {
            if let Some(joined) = Change::joined(&self.steps[i].change, &change, &self.text) {
                match joined {
                    Some(change) => {
                        let step = &mut self.steps[i];
                        step.change = change;
                        step.operations += 1;
                        step.time = now;
                    }
                    // Typed and taken back: no step is left.
                    None => {
                        let step = &self.steps[i];
                        let (parent, joined) = (step.parent, step.joined);
                        self.current = parent;
                        self.remove(i);
                        self.emptied = Some(joined);
                        self.open = false;
                    }
                }
            }
            change.apply(self.text.make_mut());
        } else {
            change.apply(self.text.make_mut());
            let at = self.steps.len();
            self.steps.push(Step {
                parent: self.current,
                change,
                started: now,
                time: now,
                operations: 1,
                joined: !new_step && self.current.is_some(),
                next: None,
                saved: None,
            });
            self.set_next(self.current, Some(at));
            self.current = Some(at);
            self.open = true;
        }
        debug_assert_eq!(&*self.text, text);
        self.revision += 1;
        self.trim();
        Some(splice)
    }

    /// Whether step `i`, the current one, can take another edit into it.
    fn takes_more(&self, i: usize, now: u64) -> bool {
        let step = &self.steps[i];
        step.saved.is_none()
            && now.saturating_sub(step.time) < PAUSE
            && now.saturating_sub(step.started) < TYPING
            && step.operations < JOIN_OPERATIONS
            && step.change.bytes() < JOIN_BYTES
            && !(step.operations == 1 && step.change.units() >= LARGE)
            // A state other steps leave from stays as it is.
            && !self.steps[i + 1..].iter().any(|s| s.parent == Some(i))
    }

    /// A save took this text: the step stops taking typing, and keeps when it was saved.
    /// `previous` is the text the save replaced and when that version was kept.
    pub fn saved_as(&mut self, previous: Option<(&str, u64)>, version: Option<u64>) {
        if let Some((text, time)) = previous
            && self.root_saved.is_none()
            && self.text_of(None).as_deref() == Some(text)
        {
            self.root_saved = Some(time);
        }
        self.open = false;
        if let Some(time) = version {
            match self.current {
                Some(i) => self.steps[i].saved = Some(time),
                None => self.root_saved = Some(time),
            }
        }
    }

    /// Steps the text of state `to`, and Rune's undo and redo lead through it.
    pub fn go(&mut self, edit: &mut TextEdit, to: Option<usize>) -> bool {
        let Some(text) = self.text_of(to) else {
            return false;
        };
        let caret = Change::between(&self.text, &text).map(|c| c.at + c.inserted.len());
        self.point(to);
        self.current = to;
        self.text = text.clone().into();
        self.open = false;
        self.emptied = None;
        self.revision += 1;
        if edit.text != text {
            edit.replace_text(text);
        }
        if let Some(caret) = caret {
            edit.set_caret(caret);
        }
        self.project(edit);
        true
    }

    /// Gives Rune the undo and redo steps through the current state. `edit` holds its text.
    pub fn project(&mut self, edit: &mut TextEdit) {
        edit.clear_history();
        if let Some(history) = self.rune_history()
            && edit.text == *self.text
        {
            edit.restore_history_json_str(&history.to_string());
        }
        self.seen(edit);
    }

    /// Builds the tree from the one line of steps Rune holds, as an earlier build kept it.
    pub fn import(&mut self, edit: &TextEdit, time: u64) {
        let mut probe = edit.clone();
        let (undo, redo) = probe.history_len();
        for _ in 0..undo {
            probe.undo();
        }
        let mut tree = Self::new(&probe.text);
        for _ in 0..undo + redo {
            probe.redo();
            tree.record(&probe.text, true, time);
            tree.open = false;
        }
        if tree.go_back_to(&edit.text, redo) {
            tree.revision = self.revision + 1;
            tree.seen(edit);
            *self = tree;
        }
    }

    /// Steps back `redo` steps from the newest state, which should leave `text`.
    fn go_back_to(&mut self, text: &str, redo: usize) -> bool {
        for _ in 0..redo {
            let Some(i) = self.current else { return false };
            if !self.steps[i].change.revert(self.text.make_mut()) {
                return false;
            }
            self.current = self.steps[i].parent;
        }
        &*self.text == text
    }

    /// Takes Rune's counts as they are, after its history was set from outside.
    pub fn seen(&mut self, edit: &TextEdit) {
        self.depth = edit.history_len();
        self.group_id = edit.history_group_id();
        self.version = Some((edit.model_id(), edit.content_revision()));
        self.open = false;
    }

    /// The line through the current state as `TextEdit::restore_history_json_str` reads it.
    fn rune_history(&self) -> Option<Value> {
        const STEPS: usize = TextEdit::MAX_HISTORY_STEPS;
        // Splits a line of steps into Rune's: each starts at a step that isn't joined.
        let groups = |line: &[usize]| -> Vec<Vec<usize>> {
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for &i in line {
                match groups.last_mut() {
                    Some(group) if self.steps[i].joined => group.push(i),
                    _ => groups.push(vec![i]),
                }
            }
            groups
        };
        let hunks = |group: &[usize]| {
            let mut hunks = Vec::new();
            for &i in group {
                let c = &self.steps[i].change;
                compose(&mut hunks, c.at, c.removed.len(), &c.inserted);
            }
            hunks
        };
        let mut undo = Vec::new();
        let mut text = self.text.to_string();
        for group in groups(&self.path(self.current)).iter().rev().take(STEPS) {
            let after = text.len();
            for &i in group.iter().rev() {
                if !self.steps[i].change.revert(&mut text) {
                    return None;
                }
            }
            undo.extend(rune_step(&text, after, &hunks(group))?);
        }
        undo.reverse();
        let line: Vec<usize> =
            std::iter::successors(self.next_of(self.current), |&i| self.steps[i].next).collect();
        let mut redo = Vec::new();
        let mut text = if line.is_empty() {
            String::new()
        } else {
            self.text.to_string()
        };
        for group in groups(&line).iter().take(STEPS) {
            // The hunks are in the offsets of the text before the group, so the step is made
            // from it first and then the group applied.
            let (mut removed, mut inserted) = (0, 0);
            for &i in group {
                removed += self.steps[i].change.removed.len();
                inserted += self.steps[i].change.inserted.len();
            }
            let after = (text.len() + inserted).checked_sub(removed)?;
            redo.extend(rune_step(&text, after, &hunks(group))?);
            for &i in group {
                if !self.steps[i].change.apply(&mut text) {
                    return None;
                }
            }
        }
        // Rune takes the next step to redo from the end.
        redo.reverse();
        (!undo.is_empty() || !redo.is_empty())
            .then(|| json!({ "v": 2, "d": &*self.text, "undo": undo, "redo": redo }))
    }

    fn bytes(&self) -> usize {
        self.steps.iter().map(|s| s.change.bytes() + 64).sum()
    }

    /// Removes step `i`, which no other step leaves from, or which is the only one that leaves
    /// the oldest state and becomes it.
    fn remove(&mut self, i: usize) {
        self.steps.remove(i);
        let moved = |at: &mut Option<usize>| {
            *at = match *at {
                Some(n) if n == i => None,
                Some(n) if n > i => Some(n - 1),
                other => other,
            }
        };
        for step in &mut self.steps {
            moved(&mut step.parent);
            moved(&mut step.next);
        }
        moved(&mut self.current);
        moved(&mut self.root_next);
    }

    fn trim(&mut self) {
        self.trim_to(MAX_STEPS, MAX_BYTES);
    }

    /// Branches go first, oldest first, then the oldest undo steps, then the farthest redo
    /// steps. The newest step stays however large it is.
    fn trim_to(&mut self, steps: usize, bytes: usize) {
        let mut total = self.bytes();
        if self.steps.len() <= 1 || (self.steps.len() <= steps && total <= bytes) {
            return;
        }
        // Both are kept up as steps go: removing one never takes another off the line.
        let mut kept = vec![false; self.steps.len()];
        let line = self
            .path(self.current)
            .into_iter()
            .chain(std::iter::successors(self.next_of(self.current), |&i| {
                self.steps[i].next
            }));
        for i in line {
            kept[i] = true;
        }
        let mut leaf = vec![true; self.steps.len()];
        for step in &self.steps {
            if let Some(parent) = step.parent {
                leaf[parent] = false;
            }
        }
        while self.steps.len() > 1 && (self.steps.len() > steps || total > bytes) {
            let gone = if let Some(i) = (0..self.steps.len()).find(|&i| leaf[i] && !kept[i]) {
                let parent = self.steps[i].parent;
                let other = (0..self.steps.len())
                    .rev()
                    .find(|&j| j != i && self.steps[j].parent == parent);
                if self.next_of(parent) == Some(i) {
                    self.set_next(parent, other);
                }
                if let Some(parent) = parent {
                    leaf[parent] = other.is_none();
                }
                i
            } else if let Some(&first) = self.path(self.current).first() {
                // Only one line is left: its first state becomes the oldest one.
                self.root_saved = self.steps[first].saved;
                let next = self.steps[first].next;
                for step in &mut self.steps {
                    if step.parent == Some(first) {
                        step.parent = None;
                        step.joined = false;
                    }
                }
                if self.current == Some(first) {
                    self.current = None;
                }
                self.root_next = next;
                total -= self.steps[first].change.bytes() + 64;
                self.remove(first);
                self.root_next = next.map(|n| if n > first { n - 1 } else { n });
                kept.remove(first);
                leaf.remove(first);
                continue;
            } else {
                // Everything is redo: drop the farthest.
                let last = self.steps.len() - 1;
                if let Some(parent) = self.steps[last].parent {
                    leaf[parent] = !self.steps[..last].iter().any(|s| s.parent == Some(parent));
                }
                last
            };
            total -= self.steps[gone].change.bytes() + 64;
            self.remove(gone);
            kept.remove(gone);
            leaf.remove(gone);
        }
    }
}

/// One step of Rune's history JSON: `hunks` replace parts of `before`.
fn rune_step(before: &str, after_len: usize, hunks: &[Hunk]) -> Option<Option<Value>> {
    let mut parts = Vec::new();
    let mut delta = 0isize;
    let (mut old_caret, mut new_caret) = (0, 0);
    for h in hunks {
        let removed = before.get(h.from..h.to)?;
        if removed != h.insert {
            parts.push(json!([h.from, removed, h.insert]));
            old_caret = h.to;
            new_caret = (h.from + h.insert.len()).checked_add_signed(delta)?;
        }
        delta += h.insert.len() as isize - (h.to - h.from) as isize;
    }
    if parts.is_empty() {
        return Some(None);
    }
    let meta = |caret: usize| json!({ "a": caret, "f": caret, "m": [], "k": [], "s": [] });
    let mut step = json!({
        "bl": before.len(), "al": after_len, "b": meta(old_caret), "a": meta(new_caret),
    });
    if parts.len() == 1 {
        let part = &parts[0];
        step["at"] = part[0].clone();
        step["r"] = part[1].clone();
        step["i"] = part[2].clone();
    } else {
        step["h"] = Value::Array(parts);
    }
    Some(Some(step))
}

#[cfg(test)]
#[path = "undo_tree_tests.rs"]
mod tests;

#[cfg(test)]
mod change_tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// The same choices every run.
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
            (self.0 >> 33) as usize % n.max(1)
        }
    }

    const PIECES: [&str; 10] = [
        "",
        "a",
        "b",
        "aa",
        " ",
        "\n",
        "é",
        "👍",
        "e\u{301}",
        "ab 🌱\r\n",
    ];

    /// A replacement in `text`, mostly at or next to `near`, as typing and Backspace are.
    fn random_change(random: &mut Random, text: &str, near: usize) -> Change {
        let at = match random.below(8) {
            0 => random.below(text.len() + 1),
            1 => near.saturating_sub(random.below(6)),
            _ => near,
        };
        let at = text.floor_char_boundary(at.min(text.len()));
        let mut end = text.floor_char_boundary((at + random.below(7)).min(text.len()));
        if random.below(3) == 0 {
            end = at;
        }
        let end = end.max(at);
        Change {
            at,
            removed: text[at..end].to_owned(),
            inserted: PIECES[random.below(PIECES.len())].to_owned(),
        }
    }

    #[test]
    fn joining_changes_matches_comparing_the_whole_texts() {
        let mut random = Random(11);
        let mut emptied = 0;
        for case in 0..100_000 {
            // Repetitive text lets the common start and end reach past the edits.
            let mut before = String::new();
            for _ in 0..random.below(12) {
                before.push_str(PIECES[random.below(PIECES.len())]);
            }
            let near = random.below(before.len() + 1);
            let first = random_change(&mut random, &before, near);
            let mut between = before.clone();
            assert!(first.apply(&mut between));
            let next = if random.below(5) == 0 {
                Change {
                    at: first.at,
                    removed: first.inserted.clone(),
                    inserted: first.removed.clone(),
                }
            } else {
                random_change(&mut random, &between, first.at + first.inserted.len())
            };
            let mut after = between.clone();
            assert!(next.apply(&mut after));
            let expected = Change::between(&before, &after);
            emptied += usize::from(expected.is_none());
            assert_eq!(
                Change::joined(&first, &next, &between),
                Some(expected),
                "case {case}: {before:?} {first:?} {next:?}"
            );
        }
        assert!(emptied > 1000);
    }

    /// Records as `record_change` did before it composed changes: by rebuilding the parent text.
    #[test]
    fn recorded_steps_match_comparing_whole_texts_through_branches() {
        let mut random = Random(5);
        let mut tree = Tree::new("note 🌱\n");
        let mut emptied = 0;
        let mut near = 0;
        for edit in 0..10_000u64 {
            let text = tree.text.to_string();
            if random.below(25) == 0 && !tree.steps.is_empty() {
                // Go back, so that the next edit branches.
                let to = random.below(tree.steps.len());
                tree.text = tree.text_of(Some(to)).unwrap().into();
                tree.current = Some(to);
                tree.open = false;
                continue;
            }
            // Now and then the whole current step is taken back.
            let change = match tree.current {
                Some(i) if random.below(10) == 0 => {
                    let step = &tree.steps[i].change;
                    Change {
                        at: step.at,
                        removed: step.inserted.clone(),
                        inserted: step.removed.clone(),
                    }
                }
                _ => random_change(&mut random, &text, near),
            };
            near = change.at + change.inserted.len();
            let mut after = text.clone();
            assert!(change.apply(&mut after));
            if after == text {
                continue;
            }
            let current = tree.current;
            let parent = current.map(|i| {
                let mut parent = text.clone();
                assert!(tree.steps[i].change.revert(&mut parent));
                parent
            });
            let steps = tree.steps.len();
            let new_step = random.below(20) == 0;
            // Trimming renumbers steps, so these stay within its limits.
            if steps >= MAX_STEPS - 1 {
                tree = Tree::new(&after);
                continue;
            }
            tree.record_change(&after, change, new_step, edit);
            assert_eq!(&*tree.text, after);
            if tree.emptied.is_some() {
                emptied += 1;
                assert_eq!(tree.steps.len(), steps - 1);
                assert_eq!(parent.as_deref(), Some(after.as_str()), "edit {edit}");
            } else if tree.steps.len() == steps {
                let i = current.unwrap();
                let step = &tree.steps[i];
                let mut applied = parent.clone().unwrap();
                assert!(step.change.apply(&mut applied), "edit {edit}");
                assert_eq!(applied, after, "edit {edit}");
            }
            if edit % 500 == 0 {
                assert!(tree.fits(), "edit {edit}");
            }
        }
        assert!(tree.fits());
        assert!(emptied > 200, "{emptied}");
    }

    #[test]
    fn typing_and_taking_it_back_leaves_no_step() {
        let mut tree = Tree::new("kept 🌱 text");
        for text in [
            "kept a🌱 text",
            "kept aé🌱 text",
            "kept a🌱 text",
            "kept 🌱 text",
        ] {
            tree.record(text, false, 0);
        }
        assert_eq!((tree.steps.len(), tree.current), (0, None));
        assert_eq!(&*tree.text, "kept 🌱 text");
        let mut edit = TextEdit::new(&*tree.text);
        tree.seen(&edit);
        let revision = tree.revision;
        // The same revision, or one that reads the same, records nothing.
        assert_eq!(tree.observe(&edit, 0), None);
        edit.set_selection(0, 4);
        edit.insert("kept");
        assert_eq!(tree.observe(&edit, 0), None);
        assert_eq!(tree.revision, revision);
    }

    #[test]
    fn a_state_several_steps_away_is_found_by_its_text() {
        let mut tree = Tree::new("");
        for text in ["a", "ab", "abc"] {
            tree.record(text, true, 0);
        }
        // Rune took all three as fewer steps than the tree did.
        assert!(tree.travel(true, 1, "a"));
        assert_eq!((tree.current, &*tree.text), (Some(0), "a"));
        assert!(tree.travel(false, 1, "abc"));
        assert_eq!((tree.current, &*tree.text), (Some(2), "abc"));
        assert!(tree.travel(true, 1, ""));
        assert_eq!(tree.current, None);
        // With only redo left, the farthest step goes first.
        tree.trim_to(2, MAX_BYTES);
        assert_eq!(tree.steps.len(), 2);
        assert_eq!(tree.text_of(Some(1)).unwrap(), "ab");
    }

    #[test]
    fn rune_groups_survive_history_trimming_and_branching() {
        let mut edit = TextEdit::new("");
        let mut tree = Tree::new("");
        tree.seen(&edit);
        edit.focused = true;
        for (now, c) in ["a", "b"].into_iter().enumerate() {
            edit.key(
                &rune::KeyEvent {
                    key: rune::Key::Text(c.into()),
                    mods: rune::Mods::NONE,
                },
                None,
            );
            tree.observe(&edit, now as u64);
        }
        assert_eq!(tree.steps.len(), 1, "typing coalesces");
        for i in 0..TextEdit::MAX_HISTORY_STEPS + 2 {
            edit.break_history_group();
            edit.insert("x");
            tree.observe(&edit, 2 + i as u64);
        }
        assert_eq!(edit.history_len().0, TextEdit::MAX_HISTORY_STEPS);
        let last = tree.current.unwrap();
        assert!(
            !tree.steps[last].joined,
            "a group after trimming is distinct"
        );
        edit.undo();
        tree.observe(&edit, 1000);
        let fork = tree.current;
        edit.insert("y");
        tree.observe(&edit, 1001);
        assert_ne!(tree.current, Some(last));
        assert_eq!(tree.steps[tree.current.unwrap()].parent, fork);
        assert!(tree.go(&mut edit, Some(last)));
        tree.seen(&edit);
        edit.break_history_group();
        edit.insert("z");
        tree.observe(&edit, 1002);
        assert_eq!(tree.steps[tree.current.unwrap()].parent, Some(last));
        assert!(!tree.steps[tree.current.unwrap()].joined);
    }

    #[test]
    fn rune_takes_the_projected_line_both_ways() {
        let mut edit = TextEdit::new("one\ntwo 🌱\n");
        let mut tree = Tree::new(&edit.text);
        tree.seen(&edit);
        let mut states = vec![edit.text.clone()];
        for i in 0..6 {
            edit.set_caret(edit.text.floor_char_boundary(i * 2));
            edit.break_history_group();
            edit.insert(["x", "é", "👍\n"][i % 3]);
            tree.observe(&edit, PAUSE * (i as u64 + 1));
            states.push(edit.text.clone());
        }
        assert!(tree.go(&mut edit, Some(2)));
        for state in &states[4..] {
            edit.redo();
            assert_eq!(&edit.text, state);
        }
        for state in states.iter().rev().skip(1) {
            edit.undo();
            assert_eq!(&edit.text, state);
        }
    }

    /// `cargo test --release -p hibi-native undo_latency -- --ignored --nocapture`
    #[test]
    #[ignore = "release latency probe"]
    fn undo_latency() {
        let source = "a line of note text\n".repeat((1 << 20) / 20);
        let mut edit = TextEdit::new(source.clone());
        let mut tree = Tree::new(&source);
        tree.seen(&edit);
        edit.set_caret(source.len() / 2 + 2);
        edit.insert("abcdefgh");
        tree.observe(&edit, 0);
        let mut times = Vec::new();
        for _ in 0..25 {
            for key in [None, None, Some("x"), Some("y")] {
                match key {
                    Some(key) => {
                        edit.insert(key);
                    }
                    None => {
                        edit.key(&rune::KeyEvent::from(rune::Key::Backspace), None);
                    }
                }
                let start = Instant::now();
                tree.observe(&edit, 0);
                if key.is_none() {
                    times.push(start.elapsed());
                }
            }
        }
        times.sort();
        println!(
            "bench undo 1MiB backspace observe {:.2?}",
            times[times.len() / 2]
        );

        // Twenty separate steps, then walk them all back and give Rune the line again.
        for i in 0..20 {
            edit.set_caret(1000 * (i + 1));
            edit.break_history_group();
            edit.insert("z");
            tree.observe(&edit, PAUSE * (i as u64 + 1));
        }
        let mut spent = Duration::ZERO;
        for _ in 0..10 {
            edit.undo();
            let start = Instant::now();
            tree.observe(&edit, 0);
            spent += start.elapsed();
        }
        println!("bench undo 1MiB undo observe {:.2?}", spent / 10);
        let mut probe = edit.clone();
        let start = Instant::now();
        for _ in 0..5 {
            tree.project(&mut probe);
        }
        println!("bench undo 1MiB project {:.2?}", start.elapsed() / 5);
    }
}
