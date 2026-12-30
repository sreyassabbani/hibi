//! The Markdown source: every character shown and where it was typed, colored by what it means.
//! Code and math are monospace, as in the formatted view when the caret is in them.

use hibi_lezer_md::Span as Node;
use rune::Span;

use super::{Ctx, EM, Preview, Window, heading_level};
use crate::blocks::BlockTree as Tree;
use crate::color;
use crate::session::State;

/// The size of monospace beside body text, as in `.tex` and `.typ` source.
const MONO: f32 = EM * 0.9;

impl Preview {
    /// The source of an open note. Token colors are found only in `window`.
    pub fn source(s: &State, index: usize, window: Window, theme: &hibi_theme::Colors) -> Self {
        let note = &s.notes[index];
        let typst = s.typst_display_math(index);
        Self::source_nodes(
            &note.edit.text,
            note.nodes(),
            note.tree_index(),
            typst,
            window,
            theme,
        )
    }

    /// The source of another text of note `index`, such as an earlier version.
    pub fn source_of(
        s: &State,
        index: usize,
        text: &str,
        nodes: &[Node],
        theme: &hibi_theme::Colors,
    ) -> Self {
        let typst = s.typst_display_math(index);
        let tree = Tree::new(nodes);
        Self::source_nodes(text, nodes, &tree, typst, Window::everything(), theme)
    }

    fn source_nodes(
        text: &str,
        nodes: &[Node],
        tree: &Tree,
        typst: bool,
        window: Window,
        theme: &hibi_theme::Colors,
    ) -> Self {
        let nowhere = usize::MAX..usize::MAX;
        let mut cx = Ctx::new(text, nodes, tree, nowhere, theme);
        cx.out.window = window;
        for i in 0..cx.nodes.len() {
            cx.source_node(i, if typst { "typst" } else { "latex" });
        }
        cx.out.drop_paint_outside_window();
        cx.out
    }
}

impl Ctx<'_> {
    fn source_node(&mut self, i: usize, display: &str) {
        let theme = self.theme;
        let range = self.range(i);
        let span = Span::new(range.start, range.end);
        let mono = span.clone().mono().size(MONO);
        match self.kind(i) {
            kind if heading_level(kind).is_some() => {
                self.style(span.weight(600.0).color(color(theme.syntax_heading)));
            }
            "StrongEmphasis" => self.style(span.weight(700.0).color(color(theme.syntax_strong))),
            "Emphasis" => self.style(span.italic().color(color(theme.syntax_emphasis))),
            "Strikethrough" => self.out.strikes.push((range.start, range.end, None)),
            "Blockquote" => self.style(span.color(color(theme.syntax_quote))),
            "Link" | "Image" | "Autolink" | "URL" | "WikiLink" => {
                self.style(span.color(color(theme.syntax_link)));
            }
            "Hashtag" => self.style(span.color(color(theme.accent))),
            "InlineCode" => self.style(mono.color(color(theme.syntax_code))),
            "FencedCode" | "CodeBlock" => {
                self.style(mono.color(color(theme.code_ink)));
                self.code_tokens(i);
            }
            "Frontmatter" => {
                self.style(mono.color(color(theme.code_ink)));
                self.highlight_code("yaml", range);
            }
            "InlineMath" | "InlineMathLines" => {
                self.style(mono.color(color(theme.code_ink)));
                self.highlight_code("latex", range);
            }
            "BlockMath" => {
                self.style(mono.color(color(theme.code_ink)));
                let kids = self.kids;
                for &k in &kids[i] {
                    if self.kind(k) == "MathText" {
                        self.highlight_code(display, self.range(k));
                    }
                }
            }
            "HorizontalRule" | "TableDelimiter" | "TaskMarker" | "CodeInfo" => {
                self.style(span.color(color(theme.syntax_meta)));
            }
            // `**`, `#`, `>`, `-`, `$`, fences and brackets.
            kind if kind.ends_with("Mark") => {
                self.style(span.color(color(theme.syntax_meta)));
            }
            _ => {}
        }
    }
}
