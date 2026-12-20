//! Entering and leaving insert mode, and the changes that lead there. Everything typed in one
//! visit, with the change that started it, undoes in one step.
use super::*;
use crate::helix::range::Selection;

/// Which text stays selected on the way out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `i`: the selection, after what was typed.
    Before,
    /// `a`: the selection and what was typed.
    After,
    /// The other ways in: just the cursor.
    Point,
}

/// The document as insert mode found it.
pub struct Entry {
    text: String,
    selection: Selection,
    history: usize,
}

pub struct Session {
    entry: Entry,
    kind: Kind,
    key: K,
    count: usize,
    /// The selected text each caret stands next to.
    kept: Vec<String>,
    /// The length of the text, and where the primary caret was, when typing began.
    length: usize,
    start: usize,
}

impl Engine<'_> {
    fn entry(&mut self) -> Entry {
        self.edit.break_history_group();
        Entry {
            selection: self.selection(),
            text: self.edit.text.clone(),
            history: self.edit.history_len().0,
        }
    }

    /// Starts typing at `carets`, each standing next to the text in `kept`.
    fn start(
        &mut self,
        entry: Entry,
        kind: Kind,
        key: K,
        count: usize,
        carets: Selection,
        kept: Vec<String>,
    ) {
        carets.write(self.edit);
        self.buf.mode = Some(Mode::Insert);
        self.buf.session = Some(Session {
            entry,
            kind,
            key,
            count,
            kept,
            length: self.edit.text.len(),
            start: self.edit.focus,
        });
    }

    /// `i`, `a`, `I`, `A`, `o` and `O`.
    pub(super) fn insert(&mut self, command: char, count: usize) {
        let entry = self.entry();
        let selection = self.selection();
        let key = K::Char(command);
        if matches!(command, 'o' | 'O') {
            let carets = self.open(&selection, command == 'o', count);
            self.start(entry, Kind::Point, key, count, carets, Vec::new());
            return;
        }
        let text = &self.edit.text;
        let points: Vec<Range> = selection
            .ranges
            .iter()
            .map(|r| {
                let at = r.cursor(text);
                Range::point(match command {
                    'i' => r.from(),
                    'a' => r.to(),
                    'I' => {
                        let row = line(text, at);
                        line_start(text, row.clone()).min(line_tail(text, &row))
                    }
                    _ => line_end(text, at),
                })
            })
            .collect();
        let kept = selection
            .ranges
            .iter()
            .map(|r| text[r.from()..r.to()].to_owned())
            .collect();
        let kind = match command {
            'i' => Kind::Before,
            'a' => Kind::After,
            _ => Kind::Point,
        };
        let carets = Selection::new(points, selection.primary);
        self.start(entry, kind, key, count, carets, kept);
    }

    /// Adds `count` empty lines below or above each selection, indented like it, and returns a
    /// caret for each.
    fn open(&mut self, selection: &Selection, below: bool, count: usize) -> Selection {
        let eol = self.eol();
        let text = &self.edit.text;
        let mut changes: Vec<Change> = Vec::new();
        // Where each caret sits within its change's text.
        let mut carets = Vec::new();
        for (i, r) in selection.ranges.iter().enumerate() {
            let at = if below {
                prev_grapheme(text, r.to()).max(r.from())
            } else {
                r.from()
            };
            let row = line(text, at);
            let indent = indentation(text, at);
            let (to, added) = if below {
                (line_tail(text, &row), format!("{eol}{indent}"))
            } else {
                (row.start, format!("{indent}{eol}"))
            };
            if changes.last().is_some_and(|c| c.span.start == to) {
                continue;
            }
            let lead = if below { eol.len() } else { 0 };
            for n in 0..count {
                carets.push((
                    changes.len(),
                    n * added.len() + lead + indent.len(),
                    i == selection.primary && n == 0,
                ));
            }
            changes.push(Change {
                span: to..to,
                text: added.repeat(count),
            });
        }
        let starts = change::starts(&changes);
        let primary = carets.iter().position(|c| c.2).unwrap_or(0);
        let points = carets
            .iter()
            .map(|&(change, within, _)| Range::point(starts[change] + within))
            .collect();
        let after = Selection::new(points, primary);
        change::apply(self.edit, &changes, &after);
        after
    }

    /// `d` and `c`, and their forms that don't yank.
    pub(super) fn delete(
        &mut self,
        then_insert: bool,
        yank: bool,
        count: usize,
        register: Option<char>,
    ) {
        let entry = then_insert.then(|| self.entry());
        let selection = self.selection();
        let tail = self.buf.tail == selection.ranges;
        if yank {
            self.yank(register.unwrap_or(UNNAMED));
        }
        let eol = self.eol();
        let text = &self.edit.text;
        let line_start_at = |at: usize| at == 0 || text.as_bytes()[at - 1] == b'\n';
        let whole_lines = selection.ranges.iter().all(|r| {
            r.from() < r.to()
                && line_start_at(r.from())
                && (line_start_at(r.to()) || (tail && r.to() == text.len()))
        });
        let mut within = Vec::new();
        let changes: Vec<Change> = selection
            .ranges
            .iter()
            .map(|r| {
                // Changing whole lines leaves an empty one to type on.
                let (inserted, caret) = if then_insert && whole_lines {
                    let indent = indentation(text, r.from());
                    let ending = if line_start_at(r.to()) { eol } else { "" };
                    (format!("{indent}{ending}"), indent.len())
                } else {
                    (String::new(), 0)
                };
                within.push(caret);
                Change {
                    span: r.from()..r.to(),
                    text: inserted,
                }
            })
            .collect();
        let points = change::starts(&changes)
            .into_iter()
            .zip(within)
            .map(|(start, caret)| Range::point(start + caret))
            .collect();
        let after = Selection::new(points, selection.primary);
        change::apply(self.edit, &changes, &after);
        self.exit_select();
        let Some(entry) = entry else {
            let selection = self.selection();
            self.set(selection);
            return;
        };
        let key = if yank { K::Char('c') } else { K::Alt('c') };
        self.start(entry, Kind::Point, key, count, after, Vec::new());
    }

    /// Back to normal mode, with the selection Helix would have.
    pub(super) fn leave_insert(&mut self) {
        self.buf.mode = Some(Mode::Normal);
        self.reset();
        let carets = self.edit.carets();
        let primary = carets[0].focus;
        let mut at: Vec<usize> = carets.iter().map(|c| c.focus).collect();
        at.sort_unstable();
        let index = at.iter().position(|&c| c == primary).unwrap_or(0);
        let Some(session) = self.buf.session.take() else {
            // Insert mode was where the note started, so nothing was selected on the way in.
            let points = at.into_iter().map(Range::point).collect();
            let text = &self.edit.text;
            let after = Selection::new(points, index).map(text, |r| r);
            self.set(after);
            if self.memory.replaying.is_empty()
                && let Some((_, steps)) = &mut self.memory.recording
            {
                steps.push(Step::Key(K::Esc));
            }
            return;
        };
        let text = &self.edit.text;
        // Typing adds the same text at every caret.
        let grown = text.len().checked_sub(session.length);
        let each = grown.filter(|g| g % at.len() == 0).map(|g| g / at.len());
        let ranges: Vec<Range> = at
            .iter()
            .enumerate()
            .map(|(i, &caret)| {
                let kept = session.kept.get(i).filter(|k| !k.is_empty());
                let same = |from: usize, kept: &str| {
                    text.get(from..from + kept.len()) == Some(kept)
                };
                match (session.kind, kept, each) {
                    (Kind::Before, Some(kept), _) if same(caret, kept) => {
                        Range::new(caret + kept.len(), caret)
                    }
                    (Kind::After, Some(kept), Some(each)) => caret
                        .checked_sub(each + kept.len())
                        .filter(|&from| same(from, kept))
                        .map_or(Range::point(caret), |from| Range::new(from, caret)),
                    _ => Range::point(caret),
                }
            })
            .collect();
        let after = Selection::new(ranges, index).map(text, |r| r);
        let typed = each
            .and_then(|each| {
                let start = session.start + index * each;
                text.get(start..primary)
            })
            .unwrap_or_default()
            .to_owned();
        if self.memory.replaying.is_empty()
            && let Some((_, steps)) = &mut self.memory.recording
        {
            if !typed.is_empty() {
                steps.push(Step::Insert(typed.clone()));
            }
            steps.push(Step::Key(K::Esc));
        }
        if self.memory.replaying.is_empty() {
            self.memory.repeat = Some(Repeat {
                count: session.count,
                key: session.key,
                text: typed,
            });
        }
        self.as_one_step(session.entry);
        self.set(after);
    }

    /// Makes everything since `entry` one undo step, which gives back the selection too.
    fn as_one_step(&mut self, entry: Entry) {
        let edit = &mut *self.edit;
        edit.break_history_group();
        if edit.text == entry.text {
            return;
        }
        let typed = edit.text.clone();
        let mut undone = 0;
        while edit.history_len().0 > 0
            && (edit.history_len().0 > entry.history || edit.text != entry.text)
        {
            edit.undo();
            undone += 1;
        }
        if edit.text != entry.text {
            // The history no longer reaches back that far.
            (0..undone).for_each(|_| edit.redo());
            return;
        }
        entry.selection.write(edit);
        let change = change::difference(&entry.text, &typed);
        let after = Selection::single(Range::point(change.span.start + change.text.len()));
        change::apply(edit, &[change], &after);
    }

    /// Types `text` at every caret, for `.` and macros.
    fn type_text(&mut self, text: &str) {
        if self.mode() == Mode::Insert && !text.is_empty() {
            self.edit.insert(text);
        }
    }

    pub(super) fn repeat(&mut self) {
        let Some(repeat) = &self.memory.repeat else {
            return;
        };
        let (count, key, text) = (repeat.count, repeat.key, repeat.text.clone());
        self.memory.replaying.push('.');
        self.buf.count = if count > 1 { count } else { 0 };
        self.press(key);
        self.type_text(&text);
        self.press(K::Esc);
        self.memory.replaying.pop();
    }

    pub(super) fn record(&mut self, register: Option<char>) {
        match self.memory.recording.take() {
            Some((name, steps)) => {
                self.memory.macros.insert(name, steps);
            }
            None => self.memory.recording = Some((register.unwrap_or('@'), Vec::new())),
        }
    }

    pub(super) fn replay(&mut self, register: Option<char>, count: usize) {
        let name = register.unwrap_or('@');
        let Some(steps) = self.memory.macros.get(&name).cloned() else {
            self.actions
                .push(Action::Message(format!("Register {name} has no macro.")));
            return;
        };
        if self.memory.replaying.contains(&name) {
            return;
        }
        self.memory.replaying.push(name);
        // A bound, so that a counted macro can't hang the window.
        for step in (0..count).flat_map(|_| &steps).take(100_000) {
            match step {
                Step::Key(key) => {
                    self.press(*key);
                }
                Step::Insert(text) => self.type_text(text),
                Step::Answer(ask, text) => self.answer(*ask, text),
            }
        }
        self.memory.replaying.pop();
        // A replayed search or `:` already has its answer.
        self.actions
            .retain(|a| !matches!(a, Action::Prompt(_) | Action::CommandLine));
    }
}
