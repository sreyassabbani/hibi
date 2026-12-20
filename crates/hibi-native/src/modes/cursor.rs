//! Modal selection and block cursor highlights, fitted to the glyphs they cover.
use hibi_theme::Colors;
use rune::{Caret, Color, TextEdit, TextHighlight};
use std::ops::Range;

use super::{next_grapheme, prev_grapheme};
use crate::color;

/// The width of the block where there is no character to cover: a line's end.
const EMPTY: f32 = 8.0;

/// Where each selection's cursor sits. A forward selection ends just past it.
pub fn positions(edit: &TextEdit) -> Vec<usize> {
    edit.carets()
        .into_iter()
        .map(|caret| position(&edit.text, caret))
        .collect()
}

fn position(text: &str, caret: Caret) -> usize {
    if caret.focus > caret.anchor {
        prev_grapheme(text, caret.focus)
    } else {
        caret.focus
    }
}

fn highlight(range: Range<usize>, fill: Color) -> TextHighlight {
    TextHighlight::new(range, fill)
        .pad(0.0)
        .vpad(0.0)
        .radius(1.0)
}

pub fn highlights(edit: &TextEdit, theme: &Colors) -> Vec<TextHighlight> {
    let block = color(theme.caret);
    let selection = color(theme.selection);
    let carets = edit.carets();
    let mut highlights = Vec::with_capacity(2 * carets.len());
    for caret in carets {
        let (start, end) = caret.range();
        if start < end {
            highlights.push(highlight(start..end, selection));
        }
        let at = position(&edit.text, caret);
        let rest = &edit.text[at..];
        let cursor = if rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n") {
            TextHighlight::caret(at, block.alpha(0.7)).caret_width(EMPTY)
        } else {
            highlight(at..next_grapheme(&edit.text, at), block).color(color(theme.background))
        };
        highlights.push(cursor);
    }
    highlights
}
