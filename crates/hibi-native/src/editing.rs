//! Enter and Tab in the editor: continuing lists and quotes, and indenting. Each is one edit in
//! the note's undo history.

use std::ops::Range;

use rune::{Key, KeyEvent, Mods, TextEdit, Tx};

use crate::panes::Pane;
use crate::prefs::Keybindings;
use crate::session::{Note, State};

/// What a line starts with before its own text.
#[derive(Debug, PartialEq)]
pub struct Prefix {
    indent: Range<usize>,
    /// `- `, `1. `, `- [x] ` or `> `, with its trailing space.
    pub marker: Range<usize>,
    /// How far a child of this list item is indented. Zero for a quote.
    step: usize,
    /// The marker for a new item after this one.
    next: String,
}

/// Reads the list or quote marker that starts `line`.
pub fn prefix(line: &str) -> Option<Prefix> {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent..];
    if let Some(after) = rest.strip_prefix('>') {
        let len = if after.starts_with(' ') { 2 } else { 1 };
        return Some(Prefix {
            indent: 0..indent,
            marker: indent..indent + len,
            step: 0,
            next: "> ".into(),
        });
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (mark, next) = match rest[digits..].chars().next()? {
        c @ ('-' | '*' | '+') if digits == 0 => (1, format!("{c} ")),
        c @ ('.' | ')') if (1..=9).contains(&digits) => {
            let number: u32 = rest[..digits].parse().ok()?;
            (digits + 1, format!("{}{c} ", number + 1))
        }
        _ => return None,
    };
    if !rest[mark..].starts_with([' ', '\t']) {
        return None;
    }
    let mut end = mark + 1;
    let mut next = next;
    let task = ["[ ]", "[x]", "[X]"]
        .iter()
        .any(|box_| rest[end..].starts_with(box_));
    if task && (rest.len() == end + 3 || rest[end + 3..].starts_with(' ')) {
        end = (end + 4).min(rest.len());
        next.push_str("[ ] ");
    }
    Some(Prefix {
        indent: 0..indent,
        marker: indent..indent + end,
        step: mark + 1,
        next,
    })
}

pub fn selection(edit: &TextEdit) -> Range<usize> {
    edit.anchor.min(edit.focus)..edit.anchor.max(edit.focus)
}

pub fn line_at(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

/// Whether `at` is inside code, where markers are ordinary characters.
pub fn in_code(note: &Note, at: usize) -> bool {
    note.nodes()
        .iter()
        .any(|n| matches!(n.kind, "FencedCode" | "CodeBlock") && n.from <= at && at <= n.to)
}

pub fn replace(edit: &mut TextEdit, range: Range<usize>, with: &str) {
    edit.set_selection(range.start, range.end);
    edit.insert(with);
}

/// Enter continues a list or quote. In an empty item it steps out one level, then ends the list.
fn enter(note: &mut Note) -> bool {
    let at = selection(&note.edit);
    if at.start != at.end || in_code(note, at.start) {
        return false;
    }
    let line = line_at(&note.edit.text, at.start);
    let text = note.edit.text[line.clone()].to_owned();
    let Some(prefix) = prefix(&text) else {
        return false;
    };
    if at.start - line.start < prefix.marker.end.min(text.len()) {
        return false;
    }
    if !text[prefix.marker.end..].trim().is_empty() {
        let continued = format!("\n{}{}", &text[prefix.indent], prefix.next);
        note.edit.insert(&continued);
        return true;
    }
    if !outdent_line(&mut note.edit, &line, prefix.step) {
        replace(&mut note.edit, line, "");
    }
    true
}

/// Takes up to `step` columns of indentation off a line. Returns whether there was any.
fn outdent_line(edit: &mut TextEdit, line: &Range<usize>, step: usize) -> bool {
    let text = &edit.text[line.clone()];
    let cut = if text.starts_with('\t') {
        1
    } else {
        text.bytes().take(step).take_while(|b| *b == b' ').count()
    };
    if cut == 0 {
        return false;
    }
    let focus = edit.focus.saturating_sub(cut).max(line.start);
    replace(edit, line.start..line.start + cut, "");
    edit.set_caret(focus);
    true
}

/// The indentation a note already uses, or `fallback`.
pub fn unit(text: &str, fallback: &'static str) -> &'static str {
    text.lines()
        .find_map(|line| match line.as_bytes() {
            [b'\t', ..] => Some("\t"),
            [b' ', b' ', b' ', b' ', ..] => Some("    "),
            [b' ', b' ', c, ..] if *c != b' ' => Some("  "),
            _ => None,
        })
        .unwrap_or(fallback)
}

/// Tab and Shift+Tab nest list items, indent the selected lines, or insert an indent.
fn tab(note: &mut Note, back: bool, fallback: &'static str) {
    let selected = selection(&note.edit);
    let text = &note.edit.text;
    let unit = unit(text, fallback);
    let lines = line_at(text, selected.start).start..line_at(text, selected.end).end;
    let block = text[lines.clone()].to_owned();
    let code = in_code(note, selected.start);
    let several = block.contains('\n');
    let listed = !code && prefix(&block).is_some_and(|p| p.step > 0);
    if !several && !listed && !back {
        note.edit.insert(unit);
        return;
    }
    // Every line moves by what the first one needs, so nested items keep their shape.
    let step = match prefix(&block) {
        Some(p) if listed => p.step,
        _ => unit.len(),
    };
    let added = if listed {
        " ".repeat(step)
    } else {
        unit.to_owned()
    };
    let shifted: Vec<String> = block
        .split('\n')
        .map(|line| {
            if !back {
                return if line.is_empty() {
                    String::new()
                } else {
                    format!("{added}{line}")
                };
            }
            let cut = if line.starts_with('\t') {
                1
            } else {
                line.bytes().take(step).take_while(|b| *b == b' ').count()
            };
            line[cut..].to_owned()
        })
        .collect();
    let shifted = shifted.join("\n");
    if shifted == block {
        return;
    }
    let (anchor, focus) = (note.edit.anchor, note.edit.focus);
    let end_before = lines.end;
    let start = lines.start;
    let first = shifted.split('\n').next().unwrap_or("").len() as isize
        - block.split('\n').next().unwrap_or("").len() as isize;
    let grown = shifted.len() as isize - block.len() as isize;
    replace(&mut note.edit, lines, &shifted);
    // Ends keep their distance: the first from its line's start, the last from the end.
    let moved = |at: usize| -> usize {
        let from_end = end_before - at;
        let at = if at == selected.start {
            at.saturating_add_signed(first)
        } else {
            end_before.saturating_add_signed(grown) - from_end
        };
        at.max(start)
    };
    note.edit.set_selection(moved(anchor), moved(focus));
}

/// Where the text starts on the line at `at`, after its quote marks, if it is in a quote.
fn quote_text(note: &Note, at: usize) -> Option<usize> {
    let text = &note.edit.text;
    let line = line_at(text, at);
    let lead = &text[line.clone()];
    let marks = lead.trim_start_matches([' ', '\t', '>']);
    let last = lead[..lead.len() - marks.len()].rfind('>')?;
    let space = usize::from(lead[last + 1..].starts_with([' ', '\t']));
    let start = line.start + last + 1 + space;
    note.nodes()
        .iter()
        .any(|n| n.kind == "Blockquote" && n.from < start && line.start <= n.to)
        .then_some(start)
}

/// Whether quote marks are out of sight in `pane`, so the caret has no business among them.
fn hides_quote_marks(s: &State, pane: Pane, index: usize) -> bool {
    s.editing_keys() == Keybindings::Standard && s.formatted_pane(pane, index)
}

/// Puts a caret that landed among a line's hidden quote marks at the start of its text.
pub fn leave_quote_mark(s: &mut State, pane: Pane, index: usize) {
    let edit = &s.notes[index].edit;
    let at = edit.focus;
    if edit.anchor == at
        && !edit.is_composing()
        && hides_quote_marks(s, pane, index)
        && let Some(start) = quote_text(&s.notes[index], at).filter(|&start| at < start)
    {
        s.notes[index].edit.set_caret(start);
    }
}

/// At the start of a quoted line, Backspace takes the line out of the quote one level at a time
/// and Left goes to the line before. Returns whether it did either, and whether text changed.
fn quote_key(note: &mut Note, left: bool) -> Option<bool> {
    let at = note.edit.focus;
    if note.edit.anchor != at || quote_text(note, at) != Some(at) {
        return None;
    }
    let line = line_at(&note.edit.text, at);
    if left {
        note.edit
            .set_caret(if line.start > 0 { line.start - 1 } else { at });
        return Some(false);
    }
    let mark = line.start + note.edit.text[line.start..at].rfind('>')?;
    replace(&mut note.edit, mark..at, "");
    Some(true)
}

/// Handles Enter and Tab while the note has the keyboard, and the keys that step out of a
/// quote or let go of a selected block.
pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape && event.mods == Mods::NONE && s.block_drag.deselect() {
        return true;
    }
    if matches!(event.key, Key::Backspace | Key::Left)
        && event.mods == Mods::NONE
        && !s.modal()
        && !s.ui.open
        && tx.focus_within(s.editor())
        && let Some(index) = s.active_note()
        && hides_quote_marks(s, s.pane(), index)
        && !s.notes[index].edit.is_composing()
    {
        return match quote_key(&mut s.notes[index], event.key == Key::Left) {
            Some(changed) => {
                if changed {
                    s.edited(index, tx);
                }
                true
            }
            None => false,
        };
    }
    let back = event.mods == Mods::SHIFT;
    let plain = event.mods == Mods::NONE;
    let wanted = match event.key {
        Key::Enter => plain,
        Key::Tab => (plain || back) && s.ui.prefs.editor.tab_indents,
        _ => false,
    };
    if !wanted || s.modal() || s.ui.open || !tx.focus_within(s.editor()) {
        return false;
    }
    let Some(index) = s.active_note() else {
        return false;
    };
    let fallback = s.ui.prefs.editor.indent.text();
    let note = &mut s.notes[index];
    if note.edit.is_composing() {
        return false;
    }
    if event.key == Key::Tab {
        tab(note, back, fallback);
    } else if !enter(note) {
        return false;
    }
    s.edited(index, tx);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Origin;

    /// Runs `f` on a note whose `|` marks the caret, or two mark the selection.
    fn run(marked: &str, f: impl FnOnce(&mut Note)) -> String {
        let mut s = State::load(None).unwrap();
        let marks: Vec<_> = marked.match_indices('|').map(|(i, _)| i).collect();
        let text = marked.replace('|', "");
        s.add("a.md".into(), Origin::Draft, text);
        let note = &mut s.notes[0];
        let end = marks.get(1).map_or(marks[0], |i| i - 1);
        note.edit.set_selection(marks[0], end);
        f(note);
        let (a, b) = (selection(&note.edit).start, selection(&note.edit).end);
        let mut out = note.edit.text.clone();
        out.insert(b, '|');
        if a != b {
            out.insert(a, '|');
        }
        out
    }

    #[test]
    fn enter_continues_lists_and_quotes_and_leaves_empty_items() {
        for (before, after) in [
            ("- one|", "- one\n- |"),
            ("- one| two", "- one\n- | two"),
            ("  * one|", "  * one\n  * |"),
            ("9. nine|", "9. nine\n10. |"),
            ("- [x] done|", "- [x] done\n- [ ] |"),
            ("> said|", "> said\n> |"),
            ("- one\n- |", "- one\n|"),
            ("- one\n  - |", "- one\n- |"),
            ("> said\n> |", "> said\n|"),
        ] {
            let got = run(before, |note| assert!(enter(note), "{before:?}"));
            assert_eq!(got, after, "{before:?}");
        }
        for plain in [
            "text|",
            "|- one",
            "-no|",
            "```\n- one|\n```",
            "1234567890. x|",
        ] {
            run(plain, |note| assert!(!enter(note), "{plain:?}"));
        }
    }

    #[test]
    fn tab_nests_items_and_indents_lines() {
        for (before, back, after) in [
            ("- a\n- b|", false, "- a\n  - b|"),
            ("1. a\n2. b|", false, "1. a\n   2. b|"),
            ("- a\n  - b|", true, "- a\n- b|"),
            ("- a|", true, "- a|"),
            ("- a\n|- b\n- c|", false, "- a\n  |- b\n  - c|"),
            ("a|b", false, "a\t|b"),
            ("|one\ntwo|", false, "\t|one\n\ttwo|"),
            ("\t|one\n\ttwo|", true, "|one\ntwo|"),
            ("  x\na|", false, "  x\na  |"),
        ] {
            let got = run(before, |note| tab(note, back, "\t"));
            assert_eq!(got, after, "{before:?}");
        }
    }
}
