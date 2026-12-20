//! The block cursor: the character each selection's cursor is on, painted over the text.
use hibi_theme::Colors;
use rune::{TextEdit, TextHighlight};

use super::{next_grapheme, prev_grapheme};
use crate::color;

/// The width of the block where there is no character to cover: a line's end.
const EMPTY: f32 = 8.0;

/// Where each selection's cursor sits. A forward selection ends just past it.
pub fn positions(edit: &TextEdit) -> Vec<usize> {
    edit.carets()
        .into_iter()
        .map(|caret| {
            if caret.focus > caret.anchor {
                prev_grapheme(&edit.text, caret.focus)
            } else {
                caret.focus
            }
        })
        .collect()
}

pub fn highlights(edit: &TextEdit, theme: &Colors) -> Vec<TextHighlight> {
    let block = color(theme.caret);
    positions(edit)
        .into_iter()
        .map(|at| {
            let rest = &edit.text[at..];
            if rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n") {
                TextHighlight::caret(at, block.alpha(0.7)).caret_width(EMPTY)
            } else {
                TextHighlight::new(at..next_grapheme(&edit.text, at), block)
                    .color(color(theme.background))
                    .pad(0.0)
                    .vpad(0.0)
                    .radius(1.0)
            }
        })
        .collect()
}
