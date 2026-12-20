//! Edits applied to every selection at once, as one step in the note's undo history.
use std::ops::Range as Bytes;

use rune::TextEdit;

use super::range::Selection;

pub struct Change {
    pub span: Bytes<usize>,
    pub text: String,
}

/// Applies `changes`, sorted and apart, and leaves the selection `after`.
pub fn apply(edit: &mut TextEdit, changes: &[Change], after: &Selection) {
    edit.undo_group(|edit| {
        for change in changes.iter().rev() {
            edit.set_selection(change.span.start, change.span.end);
            edit.insert(&change.text);
        }
        after.write(edit);
    });
}

/// Where each change's text starts once all of them are made.
pub fn starts(changes: &[Change]) -> Vec<usize> {
    let mut shift = 0isize;
    changes
        .iter()
        .map(|change| {
            let start = change.span.start.saturating_add_signed(shift);
            shift += change.text.len() as isize - change.span.len() as isize;
            start
        })
        .collect()
}

/// Where `at` ends up. Text inserted at `at` itself goes after it.
pub fn moved(at: usize, changes: &[Change]) -> usize {
    map(at, changes, false)
}

/// Where `at` ends up. Text inserted at `at` itself goes before it.
pub fn moved_past(at: usize, changes: &[Change]) -> usize {
    map(at, changes, true)
}

fn map(at: usize, changes: &[Change], past: bool) -> usize {
    let mut shift = 0isize;
    for change in changes {
        let inserting = past && change.span.is_empty();
        if at < change.span.start || (at == change.span.start && !inserting) {
            break;
        }
        if at < change.span.end {
            return (change.span.start + change.text.len().min(at - change.span.start))
                .saturating_add_signed(shift);
        }
        shift += change.text.len() as isize - change.span.len() as isize;
    }
    at.saturating_add_signed(shift)
}

/// The single splice that turns `before` into `after`.
pub fn difference(before: &str, after: &str) -> Change {
    let mut start = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = before.as_bytes()[start..]
        .iter()
        .rev()
        .zip(after.as_bytes()[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - end) || !after.is_char_boundary(after.len() - end)
    {
        end -= 1;
    }
    Change {
        span: start..before.len() - end,
        text: after[start..after.len() - end].to_owned(),
    }
}
