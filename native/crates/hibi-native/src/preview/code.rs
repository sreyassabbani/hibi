//! Code blocks: monospace lines on the code background, fences hidden, tokens colored.

use std::ops::Range;
use std::rc::Rc;

use hibi_theme::{Colors, Rgba8};
use rune::{ColorSpan, LineFill, Span};
use rune_kit::Kit;
use rune_kit::syntax::{Highlighter, Paint, Syntax, SyntaxTheme};

use super::{Ctx, EM};
use crate::color;
use hibi_theme::metrics::RADIUS_CONTROL;

use super::blocks::CODE_PADDING;

/// Where a code block's pieces are in the source.
struct Shape {
    /// The code lines, without the line break that ends the last one.
    body: Option<Range<usize>>,
    /// The opening and closing fence lines, without their line breaks.
    open: Option<Range<usize>>,
    close: Option<Range<usize>>,
}

/// `.hibi-token-*`: the theme color of a kind of token, as `src/ui/syntax.css` assigns them.
fn token(theme: &Colors, kind: Syntax) -> Option<Rgba8> {
    Some(match kind {
        Syntax::Keyword => theme.syntax_keyword,
        Syntax::String | Syntax::Regex => theme.syntax_string,
        Syntax::Number => theme.syntax_number,
        Syntax::Comment => theme.syntax_comment,
        Syntax::Type => theme.syntax_type,
        Syntax::Function => theme.syntax_function,
        Syntax::Property | Syntax::Variable | Syntax::Attribute | Syntax::Parameter => {
            theme.syntax_variable
        }
        Syntax::Operator | Syntax::Punctuation => theme.syntax_operator,
        _ => return None,
    })
}

/// Cached syntax-highlighting spans for a standalone source file in `lang`.
pub fn source_spans(lang: &str, src: &str, theme: &Colors, kit: &Kit) -> Option<Rc<[ColorSpan]>> {
    let mut syntax = SyntaxTheme::from_kit(kit);
    for kind in [
        Syntax::Keyword,
        Syntax::String,
        Syntax::Regex,
        Syntax::Number,
        Syntax::Comment,
        Syntax::Type,
        Syntax::Function,
        Syntax::Property,
        Syntax::Variable,
        Syntax::Attribute,
        Syntax::Parameter,
        Syntax::Operator,
        Syntax::Punctuation,
    ] {
        if let Some(rgba) = token(theme, kind) {
            syntax = syntax.with(kind, color(rgba));
        }
    }
    Highlighter::builtin().shared_color_spans(Some(lang), src, &syntax, 0)
}

impl Ctx<'_> {
    fn shape(&self, i: usize) -> Shape {
        let range = self.range(i);
        if self.kind(i) == "CodeBlock" {
            return Shape {
                body: (range.start < range.end).then_some(range),
                open: None,
                close: None,
            };
        }
        let open_end = self.line_end(range.start);
        let open = Some(range.start..open_end);
        let closing = self.kids[i]
            .iter()
            .copied()
            .filter(|&k| self.kind(k) == "CodeMark")
            .map(|k| self.range(k))
            .rfind(|mark| mark.start > open_end);
        let start = (open_end + 1).min(self.src.len());
        match closing {
            Some(mark) => {
                let line = self.line_start(mark.start);
                Shape {
                    body: (line > start).then(|| start..line - 1),
                    open,
                    close: Some(line..self.line_end(mark.start)),
                }
            }
            None => Shape {
                body: (start < range.end).then_some(start..range.end),
                open,
                close: None,
            },
        }
    }

    pub fn code_block(&mut self, i: usize) {
        let shape = self.shape(i);
        let revealed = self.touched(&self.range(i));
        let size = EM * 0.85;
        let fences = [
            shape.open.clone().map(|f| (f.clone(), f.start..f.end + 1)),
            shape.close.clone().map(|f| (f.clone(), f.start - 1..f.end)),
        ];
        for (fence, hide) in fences.into_iter().flatten() {
            if revealed {
                self.style(
                    Span::new(fence.start, fence.end)
                        .mono()
                        .size(size * 0.8)
                        .weight(400.0)
                        .color(color(self.theme.muted)),
                );
            } else {
                self.conceal(hide);
            }
        }
        let Some(body) = shape.body else {
            return;
        };
        self.style(
            Span::new(body.start, body.end)
                .mono()
                .size(size)
                .color(color(self.theme.code_ink)),
        );
        let lang = self
            .child(i, "CodeInfo")
            .map(|info| self.text(info).split_whitespace().next().unwrap_or(""))
            .filter(|lang| !lang.is_empty());
        // Token colors move nothing, so only the window pays to find them.
        if let Some(lang) = lang.filter(|_| self.out.window.touches(body.clone())) {
            let lang = lang.trim_matches(|c| c == '{' || c == '}').to_lowercase();
            let highlights = Highlighter::builtin().highlight(Some(&lang), &self.src[body.clone()]);
            for (range, paint) in highlights.iter() {
                let Paint::Kind(kind) = paint else { continue };
                if let Some(rgba) = token(self.theme, *kind) {
                    self.style(
                        Span::new(body.start + range.start, body.start + range.end)
                            .color(color(rgba)),
                    );
                }
            }
        }
        // `padding: var(--space-4)`, drawn outside the text: a text input can't inset a line.
        let pad = if revealed { 0.0 } else { CODE_PADDING };
        self.out.fills.push(
            LineFill::new(body.start, body.end)
                .bg(color(self.theme.code_background))
                .radius(RADIUS_CONTROL)
                .outset(CODE_PADDING, pad),
        );
    }

    /// The byte that ends the last line a code block shows.
    pub fn code_end(&self, i: usize) -> usize {
        let shape = self.shape(i);
        let shown = !self.touched(&self.range(i));
        match (shape.close, shape.body) {
            (Some(_), Some(body)) if shown => body.end,
            _ => self.range(i).end,
        }
    }

    /// Space the block's padding takes beside its margins, where no fence line holds it.
    pub fn code_pad(&self, i: usize) -> f32 {
        if self.touched(&self.range(i)) {
            0.0
        } else {
            CODE_PADDING
        }
    }
}
