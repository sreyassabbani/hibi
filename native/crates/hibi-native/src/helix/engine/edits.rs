//! Yank, paste and the other commands that change the selected text or its lines.
use super::*;
use crate::helix::change::{moved, moved_past};
use crate::modes::next_grapheme;

impl Engine<'_> {
    /// Each selection's text. Lines that `x` took from the unterminated end get their ending.
    fn fragments(&self) -> Vec<String> {
        let selection = self.selection();
        let text = &self.edit.text;
        let tail = self.buf.tail == selection.ranges;
        selection
            .ranges
            .iter()
            .map(|r| {
                let mut value = text[r.from()..r.to()].to_owned();
                if tail && r.to() == text.len() && !value.is_empty() && !value.ends_with('\n') {
                    value.push_str(self.eol());
                }
                value
            })
            .collect()
    }

    pub(super) fn yank(&mut self, name: char) {
        let values = self.fragments();
        if matches!(name, '+' | '*') {
            self.actions.push(Action::Copy(values.join(self.eol())));
        }
        let count = values.len();
        let lines = values.iter().any(|v| v.ends_with('\n'));
        self.registers.set(name, values, lines);
        if name != '_' {
            let s = if count == 1 { "" } else { "s" };
            self.actions
                .push(Action::Message(format!("Yanked {count} selection{s}.")));
        }
    }

    pub(super) fn paste(&mut self, place: Place, count: usize, register: Option<char>) {
        let name = register.unwrap_or(UNNAMED);
        if matches!(name, '+' | '*') {
            self.actions.push(Action::Paste(place, count));
        } else if let Some(values) = self.registers.get(name).map(|r| r.values.clone()) {
            self.paste_values(&values, place, count);
        }
    }

    /// Puts each value by, or over, its selection. The last repeats, and whole lines go on
    /// lines of their own.
    pub fn paste_values(&mut self, values: &[String], place: Place, count: usize) {
        if values.is_empty() {
            return;
        }
        let selection = self.selection();
        let eol = self.eol();
        let text = &self.edit.text;
        let linewise = place != Place::Replace && values.iter().any(|v| v.ends_with('\n'));
        // Lead is how much of each change comes before the text to select.
        let mut leads = Vec::new();
        let mut lengths = Vec::new();
        let changes: Vec<Change> = selection
            .ranges
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let value = &values[i.min(values.len() - 1)];
                let value = value.replace("\r\n", "\n").replace('\n', eol);
                let size = value.len().max(1);
                let mut value = value.repeat(count.min((16 << 20) / size).max(1));
                let span = match (place, linewise) {
                    (Place::Replace, _) => r.from()..r.to(),
                    (Place::Before, true) => {
                        let at = line_offset(text, line_of(text, r.from()));
                        at..at
                    }
                    (Place::After, true) => {
                        let at = line_offset(text, Self::lines(text, *r).1 + 1);
                        at..at
                    }
                    (Place::Before, false) => r.from()..r.from(),
                    (Place::After, false) => r.to()..r.to(),
                };
                let mut lead = 0;
                // Past an unterminated last line, the ending goes in front.
                if linewise
                    && span.start == text.len()
                    && !text.is_empty()
                    && !text.ends_with('\n')
                {
                    value.truncate(value.strip_suffix(eol).map_or(value.len(), str::len));
                    value.insert_str(0, eol);
                    lead = eol.len();
                }
                leads.push(lead);
                lengths.push(value.len() - lead);
                Change { span, text: value }
            })
            .collect();
        let after = if self.mode() == Mode::Select && place != Place::Replace {
            let ranges = selection
                .ranges
                .iter()
                .map(|r| {
                    Range::new(moved_past(r.from(), &changes), moved(r.to(), &changes))
                        .directed(r.forward())
                })
                .collect();
            Selection::new(ranges, selection.primary)
        } else {
            let ranges = change::starts(&changes)
                .into_iter()
                .zip(leads.iter().zip(&lengths))
                .zip(&selection.ranges)
                .map(|((start, (lead, length)), r)| {
                    Range::new(start + lead, start + lead + length).directed(r.forward())
                })
                .collect();
            Selection::new(ranges, selection.primary)
        };
        change::apply(self.edit, &changes, &after);
        let selection = self.selection();
        self.set(selection);
    }

    /// Replaces each selection with `change` of its text, and keeps it selected.
    fn rewrite(&mut self, to: impl Fn(&str) -> Option<String>) {
        let selection = self.selection();
        let text = &self.edit.text;
        let mut lengths = Vec::new();
        let changes: Vec<Change> = selection
            .ranges
            .iter()
            .map(|r| {
                let old = &text[r.from()..r.to()];
                let new = to(old).unwrap_or_else(|| old.to_owned());
                lengths.push(new.len());
                Change {
                    span: r.from()..r.to(),
                    text: new,
                }
            })
            .collect();
        let ranges = change::starts(&changes)
            .into_iter()
            .zip(&lengths)
            .zip(&selection.ranges)
            .map(|((start, &length), r)| Range::new(start, start + length).directed(r.forward()))
            .collect();
        let after = Selection::new(ranges, selection.primary);
        change::apply(self.edit, &changes, &after);
        let selection = self.selection();
        self.set(selection);
    }

    pub(super) fn transform(&mut self, to: impl Fn(&str) -> String) {
        self.rewrite(|text| Some(to(text)));
        self.exit_select();
    }

    /// `r`: every selected character, line endings too, becomes `ch`.
    pub(super) fn replace(&mut self, ch: char) {
        let with = if ch == '\n' {
            self.eol().to_owned()
        } else {
            ch.to_string()
        };
        self.rewrite(|text| {
            let count = rune::text::segmenter::grapheme_indices(text).count();
            Some(with.repeat(count))
        });
        self.exit_select();
    }

    /// Every line any selection touches, once each.
    fn selected_lines(&self) -> Vec<usize> {
        let text = &self.edit.text;
        let mut lines: Vec<usize> = self
            .selection()
            .ranges
            .iter()
            .flat_map(|&r| {
                let (first, last) = Self::lines(text, r);
                first..=last
            })
            .collect();
        lines.dedup();
        lines
    }

    /// Makes line edits, moving the selections along with their text.
    fn edit_lines(&mut self, changes: Vec<Change>) {
        if changes.is_empty() {
            return;
        }
        let selection = self.selection();
        let ranges = selection
            .ranges
            .iter()
            .map(|r| {
                let from = moved_past(r.from(), &changes);
                let to = moved(r.to(), &changes).max(from);
                Range::new(from, to).directed(r.forward())
            })
            .collect();
        let after = Selection::new(ranges, selection.primary);
        change::apply(self.edit, &changes, &after);
        let selection = self.selection();
        self.set(selection);
    }

    /// `>` and `<`.
    pub(super) fn shift(&mut self, right: bool, count: usize) {
        let text = &self.edit.text;
        let unit = editing::unit(text, self.indent);
        let width = if unit == "\t" { 4 } else { unit.len() };
        let changes = self
            .selected_lines()
            .into_iter()
            .filter_map(|n| {
                let start = line_offset(text, n);
                let row = &text[start..line_end(text, start)];
                if right {
                    if row.trim().is_empty() {
                        return None;
                    }
                    let had = row.len() - row.trim_start_matches(' ').len();
                    let mut added = unit.repeat(count.min(64));
                    if unit != "\t" {
                        added.truncate(added.len() - had % width);
                    }
                    Some(Change {
                        span: start..start,
                        text: added,
                    })
                } else {
                    let mut columns = 0;
                    let mut bytes = 0;
                    for c in row.chars() {
                        match c {
                            ' ' => columns += 1,
                            '\t' => columns = (columns / 4 + 1) * 4,
                            _ => break,
                        }
                        bytes += 1;
                        if columns >= count.saturating_mul(width) {
                            break;
                        }
                    }
                    (bytes > 0).then(|| Change {
                        span: start..start + bytes,
                        text: String::new(),
                    })
                }
            })
            .collect();
        self.edit_lines(changes);
        self.exit_select();
    }

    /// `J`: joins the selected lines, or the line with the one below.
    pub(super) fn join(&mut self) {
        let text = &self.edit.text;
        let last = motion::last_line(text);
        let mut joins: Vec<usize> = self
            .selection()
            .ranges
            .iter()
            .flat_map(|&r| {
                let (first, end) = Self::lines(text, r);
                first..end.max(first + 1).min(last)
            })
            .collect();
        joins.sort_unstable();
        joins.dedup();
        let changes = joins
            .into_iter()
            .map(|n| {
                let from = line_end(text, line_offset(text, n));
                let next = line_offset(text, n + 1);
                let rest = &text[next..line_end(text, next)];
                let body = rest.trim_start_matches([' ', '\t']);
                let to = next + rest.len() - body.len();
                let space = if body.is_empty() { "" } else { " " };
                Change {
                    span: from..to,
                    text: space.to_owned(),
                }
            })
            .collect();
        self.edit_lines(changes);
        self.exit_select();
    }

    /// `]Space` and `[Space`: empty lines below or above, leaving the cursor where it is.
    pub(super) fn add_lines(&mut self, below: bool, count: usize) {
        let eol = self.eol();
        let text = &self.edit.text;
        let mut spots: Vec<usize> = self
            .selection()
            .ranges
            .iter()
            .map(|&r| {
                let (first, last) = Self::lines(text, r);
                if below {
                    line_end(text, line_offset(text, last))
                } else {
                    line_offset(text, first)
                }
            })
            .collect();
        spots.dedup();
        let changes = spots
            .into_iter()
            .map(|at| Change {
                span: at..at,
                text: eol.repeat(count.min(1000)),
            })
            .collect();
        self.edit_lines(changes);
    }

    /// `Ctrl-a` and `Ctrl-x` on the number under a one-character selection, or on the selected
    /// text.
    pub(super) fn increment(&mut self, amount: i64) {
        let selection = self.selection();
        let text = &self.edit.text;
        let ranges = selection
            .ranges
            .iter()
            .map(|&r| {
                let single = next_grapheme(text, r.from()) == r.to();
                let digit = |b: &u8| b.is_ascii_hexdigit() || matches!(b, b'x' | b'o' | b'_');
                if !single || !text[r.from()..r.to()].bytes().all(|b| b.is_ascii_digit()) {
                    return r;
                }
                let bytes = text.as_bytes();
                let mut from = r.from();
                while from > 0 && digit(&bytes[from - 1]) {
                    from -= 1;
                }
                let mut to = r.to();
                while to < bytes.len() && digit(&bytes[to]) {
                    to += 1;
                }
                // Letters belong to the number only after a prefix such as `0x`.
                let found = &text[from..to];
                if !["0x", "0o", "0b"].iter().any(|p| found.starts_with(p)) {
                    from = r.from();
                    while from > 0 && bytes[from - 1].is_ascii_digit() {
                        from -= 1;
                    }
                    to = r.to();
                    while to < bytes.len() && bytes[to].is_ascii_digit() {
                        to += 1;
                    }
                }
                if from > 0 && bytes[from - 1] == b'-' {
                    from -= 1;
                }
                Range::new(from, to).directed(r.forward())
            })
            .collect();
        let widened = Selection::new(ranges, selection.primary);
        if widened
            .ranges
            .iter()
            .all(|r| increment(&text[r.from()..r.to()], amount).is_none())
        {
            return;
        }
        self.set(widened);
        self.rewrite(|text| increment(text, amount));
        self.exit_select();
    }

    /// `ms`: puts a pair around each selection.
    pub(super) fn surround_add(&mut self, ch: char) {
        let (open, close) = if ch == '\n' {
            let eol = self.eol().to_owned();
            (eol.clone(), eol)
        } else {
            let (open, close) = object::pair(ch);
            (open.to_string(), close.to_string())
        };
        let selection = self.selection();
        let mut changes = Vec::new();
        let mut ranges = Vec::new();
        let mut shift = 0;
        for r in &selection.ranges {
            changes.push(Change {
                span: r.from()..r.from(),
                text: open.clone(),
            });
            changes.push(Change {
                span: r.to()..r.to(),
                text: close.clone(),
            });
            let added = open.len() + close.len();
            ranges.push(
                Range::new(r.from() + shift, r.to() + shift + added).directed(r.forward()),
            );
            shift += added;
        }
        let after = Selection::new(ranges, selection.primary);
        change::apply(self.edit, &changes, &after);
        self.exit_select();
    }

    /// `md` and `mr`: removes, or swaps for another, the pair around each selection.
    pub(super) fn surround_change(&mut self, from: char, to: Option<char>, count: usize) {
        let selection = self.selection();
        let text = &self.edit.text;
        let mut pairs = Vec::new();
        for &r in &selection.ranges {
            let found = if from == 'm' {
                object::closest(text, r, count)
            } else {
                object::surrounding(text, r, from, count)
            };
            let Some((open, close)) = found else {
                self.actions
                    .push(Action::Message("No pair around every selection.".into()));
                return;
            };
            pairs.push((open, close));
        }
        let pair = to.map(object::pair);
        let mut changes: Vec<Change> = pairs
            .into_iter()
            .flat_map(|(open, close)| {
                [(open, pair.map(|p| p.0)), (close, pair.map(|p| p.1))]
            })
            .map(|(at, with)| Change {
                span: at..next_grapheme(text, at),
                text: with.map(String::from).unwrap_or_default(),
            })
            .collect();
        changes.sort_by_key(|c| c.span.start);
        changes.dedup_by_key(|c| c.span.start);
        self.edit_lines(changes);
        self.exit_select();
    }

    /// `mi` and `ma`.
    pub(super) fn object(&mut self, object: char, around: bool, count: usize) {
        let selection = self.selection();
        let text = &self.edit.text;
        let selection = selection.map(text, |r| {
            let at = r.cursor(text);
            match object {
                'w' | 'W' => object::word(text, at, object == 'W', around),
                'p' => object::paragraph(text, at, around, count),
                'm' => object::closest(text, r, count)
                    .map(|(open, close)| object::inside(text, open, close, around)),
                '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '"' | '\'' | '`' => {
                    object::surrounding(text, r, object, count)
                        .map(|(open, close)| object::inside(text, open, close, around))
                }
                _ => None,
            }
            .unwrap_or(r)
        });
        self.set(selection);
    }
}

/// An integer in base 2, 8, 10 or 16, `amount` larger, keeping its width and separators
/// (`helix-core/src/increment/integer.rs`).
fn increment(text: &str, amount: i64) -> Option<String> {
    if text.starts_with('_') || text.ends_with('_') {
        return None;
    }
    let (prefix, radix) = match text.get(..2) {
        Some("0x") => ("0x", 16),
        Some("0o") => ("0o", 8),
        Some("0b") => ("0b", 2),
        _ => ("", 10),
    };
    let digits: String = text[prefix.len()..].chars().filter(|&c| c != '_').collect();
    let value = i128::from_str_radix(&digits, radix).ok()?;
    let new = value.saturating_add(amount.into());
    let new = if radix == 10 { new } else { new.max(0) };
    let width = digits.len();
    let mut out = match radix {
        2 => format!("{new:0width$b}"),
        8 => format!("{new:0width$o}"),
        16 if digits.bytes().any(|b| b.is_ascii_uppercase()) => format!("{new:0width$X}"),
        16 => format!("{new:0width$x}"),
        _ if digits.trim_start_matches('-').starts_with('0') => {
            let width = width - usize::from(value < 0) + usize::from(new < 0);
            format!("{new:0width$}")
        }
        _ => new.to_string(),
    };
    // Separators keep their places, counted from the right.
    for (from_right, _) in text.bytes().rev().enumerate().filter(|&(_, b)| b == b'_') {
        if from_right < out.len() {
            out.insert(out.len() - from_right, '_');
        }
    }
    Some(format!("{prefix}{out}"))
}
