//! Commands that reshape the selections, and search.
use regex::{Regex, RegexBuilder};

use super::*;

impl Engine<'_> {
    /// The lines a range touches, counted from zero.
    pub(super) fn lines(text: &str, r: Range) -> (usize, usize) {
        let last = prev_grapheme(text, r.to()).max(r.from());
        let last = if r.from() == r.to() { r.to() } else { last };
        (line_of(text, r.from()), line_of(text, last))
    }

    /// `x`: the cursor's line, or one more once whole lines are selected.
    pub(super) fn extend_lines(&mut self, count: usize) {
        let selection = self.selection();
        let text = &self.edit.text;
        let selection = selection.map(text, |r| {
            let (first, last) = Self::lines(text, r);
            let start = line_offset(text, first);
            let whole = r.from() == start && r.to() == line_offset(text, last + 1);
            let end = line_offset(text, last + count + usize::from(whole));
            Range::new(start, end)
        });
        self.set(selection);
        self.note_tail();
    }

    pub(super) fn extend_to_line_bounds(&mut self) {
        let selection = self.selection();
        let text = &self.edit.text;
        let selection = selection.map(text, |r| {
            let (first, last) = Self::lines(text, r);
            Range::new(line_offset(text, first), line_offset(text, last + 1)).directed(r.forward())
        });
        self.set(selection);
        self.note_tail();
    }

    pub(super) fn shrink_to_line_bounds(&mut self) {
        let selection = self.selection();
        let text = &self.edit.text;
        let selection = selection.map(text, |r| {
            let (first, last) = Self::lines(text, r);
            if first == last {
                return r;
            }
            let mut start = line_offset(text, first);
            let mut end = line_offset(text, last + 1);
            if start != r.from() {
                start = line_offset(text, first + 1);
            }
            if end != r.to() {
                end = line_offset(text, last);
            }
            Range::new(start, end).directed(r.forward())
        });
        self.set(selection);
    }

    /// Remembers selections that end in an unterminated last line, which yank as whole lines.
    fn note_tail(&mut self) {
        let selection = self.selection();
        let text = &self.edit.text;
        let at_end = !text.ends_with('\n')
            && selection.ranges.iter().any(|r| {
                r.to() == text.len() && (r.from() == 0 || text.as_bytes()[r.from() - 1] == b'\n')
            });
        self.buf.tail = if at_end { selection.ranges } else { Vec::new() };
    }

    pub(super) fn remove_primary(&mut self) {
        let mut selection = self.selection();
        if selection.ranges.len() > 1 {
            selection.ranges.remove(selection.primary);
            selection.primary = selection.primary.min(selection.ranges.len() - 1);
            self.set(selection);
        }
    }

    pub(super) fn rotate(&mut self, by: isize) {
        let mut selection = self.selection();
        let len = selection.ranges.len() as isize;
        selection.primary = (selection.primary as isize + by).rem_euclid(len) as usize;
        self.set(selection);
    }

    /// `C` and `Alt-C`: the same columns on the next or previous lines that are long enough.
    pub(super) fn copy_on_lines(&mut self, below: bool, count: usize) {
        let selection = self.selection();
        let text = &self.edit.text;
        let last = line_of(text, text.len());
        let count = count.min(last + 1);
        let mut ranges = Vec::new();
        let mut primary = 0;
        for (i, &r) in selection.ranges.iter().enumerate() {
            let (head, anchor) = if r.anchor < r.head {
                (prev_grapheme(text, r.head), r.anchor)
            } else {
                (r.head, prev_grapheme(text, r.anchor))
            };
            let at = |at: usize| (line_of(text, at), motion::column(text, at));
            let ((head_row, head_column), (anchor_row, anchor_column)) = (at(head), at(anchor));
            let height = head_row.abs_diff(anchor_row) + 1;
            let is_primary = i == selection.primary;
            if is_primary {
                primary = ranges.len();
            }
            ranges.push(r);
            let mut made = 0;
            for offset in (1..).map(|n| n * height) {
                if made == count {
                    break;
                }
                let shift = |row: usize| {
                    if below {
                        Some(row + offset).filter(|&row| row <= last)
                    } else {
                        row.checked_sub(offset)
                    }
                };
                let (Some(anchor_row), Some(head_row)) = (shift(anchor_row), shift(head_row))
                else {
                    break;
                };
                let anchor = motion::at_column(text, anchor_row, anchor_column);
                let head = motion::at_column(text, head_row, head_column);
                // Lines too short for the columns are passed over.
                if motion::column(text, anchor) == anchor_column
                    && motion::column(text, head) == head_column
                {
                    if is_primary {
                        primary = ranges.len();
                    }
                    ranges.push(Range::point(anchor).put_cursor(text, head, true));
                    made += 1;
                }
            }
        }
        let selection = Selection::new(ranges, primary).map(text, |r| r);
        self.set(selection);
    }

    fn replace_ranges(&mut self, ranges: Vec<Range>) {
        if ranges.is_empty() {
            return;
        }
        let text = &self.edit.text;
        let selection = Selection::new(ranges, 0).map(text, |r| r);
        self.set(selection);
    }

    /// `Alt-s`: each line of each selection, without its line ending.
    pub(super) fn split_lines(&mut self) {
        let selection = self.selection();
        let text = &self.edit.text;
        let mut ranges = Vec::new();
        for r in selection.ranges {
            let mut start = r.from();
            for piece in text[r.from()..r.to()].split_inclusive('\n') {
                let body = piece.strip_suffix('\n').unwrap_or(piece);
                let body = body.strip_suffix('\r').unwrap_or(body);
                ranges.push(Range::new(start, start + body.len()).directed(r.forward()));
                start += piece.len();
            }
        }
        self.replace_ranges(ranges);
    }

    /// `_`: drops the whitespace at either end of each selection.
    pub(super) fn trim(&mut self) {
        let selection = self.selection();
        let text = &self.edit.text;
        let ranges: Vec<Range> = selection
            .ranges
            .iter()
            .filter_map(|r| {
                let inner = &text[r.from()..r.to()];
                let start = r.from() + inner.len() - inner.trim_start().len();
                let body = inner.trim();
                (!body.is_empty())
                    .then(|| Range::new(start, start + body.len()).directed(r.forward()))
            })
            .collect();
        self.replace_ranges(ranges);
    }

    /// `&`: pads single-line selections so that their cursors line up in columns.
    pub(super) fn align(&mut self) {
        let selection = self.selection();
        let text = &self.edit.text;
        let mut places = Vec::new();
        let (mut previous, mut index) = (usize::MAX, 0);
        for r in &selection.ranges {
            let row = line_of(text, r.head);
            if row != line_of(text, r.anchor) {
                self.actions.push(Action::Message(
                    "Align works on selections within a line.".into(),
                ));
                return;
            }
            index = if row == previous { index + 1 } else { 0 };
            previous = row;
            places.push((index, motion::column(text, r.head)));
        }
        // Columns are placed left to right, each pushing the ones after it along its line.
        let columns = places.iter().map(|&(i, _)| i).max().map_or(0, |i| i + 1);
        let mut pads = vec![0; places.len()];
        let mut shift = vec![0; places.len()];
        for column in 0..columns {
            let here = |i: &usize| places[*i].0 == column;
            let at = |i: usize, shift: &[usize]| places[i].1 + shift[i];
            let target = (0..places.len())
                .filter(here)
                .map(|i| at(i, &shift))
                .max()
                .unwrap_or(0);
            for i in (0..places.len()).filter(here) {
                pads[i] = target - at(i, &shift);
                // Later selections on the same line move by as much.
                let rest = places[i + 1..]
                    .iter()
                    .take_while(|&&(index, _)| index > column)
                    .count();
                for later in &mut shift[i..=i + rest] {
                    *later += pads[i];
                }
            }
        }
        let changes: Vec<Change> = selection
            .ranges
            .iter()
            .zip(&pads)
            .map(|(r, &pad)| Change {
                span: r.from()..r.from(),
                text: " ".repeat(pad),
            })
            .collect();
        let ranges = selection
            .ranges
            .iter()
            .map(|r| {
                let from = change::moved_past(r.from(), &changes);
                let to = change::moved(r.to(), &changes).max(from);
                Range::new(from, to).directed(r.forward())
            })
            .collect();
        let after = Selection::new(ranges, selection.primary);
        change::apply(self.edit, &changes, &after);
        self.exit_select();
    }

    pub(super) fn merge(&mut self) {
        let ranges = self.selection().ranges;
        let all = Range::new(ranges[0].from(), ranges[ranges.len() - 1].to());
        self.set(Selection::single(all));
    }

    pub(super) fn merge_consecutive(&mut self) {
        let selection = self.selection();
        let mut ranges: Vec<Range> = Vec::new();
        for r in selection.ranges {
            match ranges.last_mut() {
                Some(last) if last.to() == r.from() => *last = Range::new(last.from(), r.to()),
                _ => ranges.push(r),
            }
        }
        self.replace_ranges(ranges);
    }

    // Search.

    pub(super) fn ask_search(&mut self, back: bool, register: Option<char>) {
        // The answer lands in the named register.
        self.buf.register = register;
        self.actions.push(Action::Prompt(Ask::Search { back }));
    }

    /// Smart case: capitals in the pattern make it case sensitive.
    fn regex(&mut self, pattern: &str) -> Option<Regex> {
        let built = RegexBuilder::new(pattern)
            .case_insensitive(!pattern.chars().any(char::is_uppercase))
            .multi_line(true)
            .crlf(self.edit.text.contains("\r\n"))
            .size_limit(1 << 20)
            .build();
        match built {
            Ok(regex) => Some(regex),
            Err(_) => {
                self.actions
                    .push(Action::Message(format!("Invalid pattern: {pattern}")));
                None
            }
        }
    }

    /// Selects the next or previous match of the search register. In select mode it is added.
    pub(super) fn search(&mut self, back: bool, register: Option<char>) {
        let name = register.unwrap_or('/');
        let Some(pattern) = self.registers.get(name).map(|r| r.values[0].clone()) else {
            return;
        };
        let Some(regex) = self.regex(&pattern) else {
            return;
        };
        let mut selection = self.selection();
        let primary = selection.primary();
        let text = &self.edit.text;
        let found = if back {
            let start = primary.from();
            regex
                .find_iter(&text[..start])
                .last()
                .map(|m| (m.range(), false))
                .or_else(|| {
                    regex
                        .find_iter(&text[start..])
                        .last()
                        .map(|m| (start + m.start()..start + m.end(), true))
                })
        } else {
            regex
                .find_at(text, primary.to())
                .map(|m| (m.range(), false))
                .or_else(|| regex.find(text).map(|m| (m.range(), true)))
        };
        let Some((found, wrapped)) = found.filter(|(found, _)| found.end > 0) else {
            self.actions
                .push(Action::Message("No more matches.".into()));
            return;
        };
        if wrapped {
            self.actions
                .push(Action::Message("Wrapped around the note.".into()));
        }
        let range = Range::new(found.start, found.end)
            .directed(primary.forward())
            .widen(text);
        if self.extending() {
            selection.ranges.push(range);
            selection.primary = selection.ranges.len() - 1;
        } else {
            selection.ranges[selection.primary] = range;
        }
        let selection = Selection::new(selection.ranges, selection.primary);
        self.set(selection);
    }

    /// `*`: the selected text becomes the search pattern.
    pub(super) fn search_selection(&mut self, words: bool, register: Option<char>) {
        let text = &self.edit.text;
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let edge =
            |at: usize| word(text[..at].chars().next_back()) != word(text[at..].chars().next());
        let mut patterns: Vec<String> = Vec::new();
        for r in self.selection().ranges {
            let (from, to) = (r.from(), r.to());
            let mut pattern = regex::escape(&text[from..to]);
            if words && edge(from) && word(text[from..].chars().next()) {
                pattern.insert_str(0, "\\b");
            }
            if words && edge(to) && word(text[..to].chars().next_back()) {
                pattern.push_str("\\b");
            }
            if !patterns.contains(&pattern) {
                patterns.push(pattern);
            }
        }
        let pattern = patterns.join("|");
        let name = register.unwrap_or('/');
        self.actions
            .push(Action::Message(format!("Search set to {pattern}")));
        self.registers.set(name, vec![pattern], false);
    }

    /// The answer to a prompt.
    pub fn answer(&mut self, ask: Ask, entered: &str) {
        if self.memory.replaying.is_empty()
            && let Some((_, steps)) = &mut self.memory.recording
        {
            steps.push(Step::Answer(ask, entered.to_owned()));
        }
        let register = self.buf.register.take();
        if entered.is_empty() && !matches!(ask, Ask::Search { .. }) {
            return;
        }
        if let Ask::Search { back } = ask {
            let name = register.unwrap_or('/');
            if !entered.is_empty() {
                self.registers.set(name, vec![entered.to_owned()], false);
            }
            self.search(back, register);
            return;
        }
        let Some(regex) = self.regex(entered) else {
            return;
        };
        let selection = self.selection();
        let text = &self.edit.text;
        let mut ranges = Vec::new();
        let mut primary = 0;
        for (i, &r) in selection.ranges.iter().enumerate() {
            let inner = &text[r.from()..r.to()];
            let part = |from: usize, to: usize| {
                Range::new(r.from() + from, r.from() + to).directed(r.forward())
            };
            match ask {
                Ask::Select => ranges.extend(
                    regex
                        .find_iter(inner)
                        .filter(|m| m.start() < inner.len())
                        .map(|m| Range::new(r.from() + m.start(), r.from() + m.end())),
                ),
                Ask::Split => {
                    let mut start = 0;
                    for m in regex.find_iter(inner) {
                        ranges.push(part(start, m.start()));
                        start = m.end();
                    }
                    if start < inner.len() {
                        ranges.push(part(start, inner.len()));
                    }
                }
                Ask::Keep | Ask::Remove => {
                    if regex.is_match(inner) == (ask == Ask::Keep) {
                        if i == selection.primary {
                            primary = ranges.len();
                        }
                        ranges.push(r);
                    }
                }
                Ask::Search { .. } => {}
            }
        }
        if ranges.is_empty() {
            self.actions
                .push(Action::Message("Nothing was selected.".into()));
            return;
        }
        let selection = Selection::new(ranges, primary).map(text, |r| r);
        self.set(selection);
    }
}
