use std::ops::Range;

use hibi_lezer_md::Span as Node;
use hibi_theme::Colors;
use rune::Span;

use crate::color;

#[derive(Default)]
pub struct Preview {
    pub concealed: Vec<Range<usize>>,
    pub replacements: Vec<(Range<usize>, &'static str)>,
    pub styles: Vec<Span>,
}

impl Preview {
    pub fn new(source: &str, nodes: &[Node], selection: Range<usize>, theme: &Colors) -> Self {
        let mut preview = Self::default();
        for (index, node) in nodes.iter().enumerate() {
            let range = node.from..node.to;
            let style = || Span::new(node.from, node.to);
            let visible = selection.start < range.end && selection.end >= range.start;
            match node.kind.as_str() {
                "ATXHeading1" | "SetextHeading1" => preview.styles.push(style().bold().size(30.0)),
                "ATXHeading2" | "SetextHeading2" => preview.styles.push(style().bold().size(24.0)),
                "ATXHeading3" => preview.styles.push(style().bold().size(20.0)),
                "ATXHeading4" | "ATXHeading5" | "ATXHeading6" => {
                    preview.styles.push(style().bold().size(17.0));
                }
                "StrongEmphasis" => preview.styles.push(style().bold()),
                "Emphasis" => preview.styles.push(style().italic()),
                "InlineCode" | "FencedCode" | "CodeBlock" => {
                    preview
                        .styles
                        .push(style().mono().color(color(theme.code_ink)));
                }
                "HeaderMark" if !visible => {
                    let after = source.as_bytes().get(range.end);
                    let padding = usize::from(matches!(after, Some(b' ' | b'\t')));
                    preview.concealed.push(range.start..range.end + padding);
                }
                "EmphasisMark" if !visible => preview.concealed.push(range.clone()),
                "ListMark" if !visible && matches!(&source[range.clone()], "-" | "+" | "*") => {
                    preview.replacements.push((range.clone(), "•"));
                }
                "Blockquote" => preview
                    .styles
                    .push(style().italic().color(color(theme.muted))),
                _ => {}
            }

            if node.kind == "InlineCode" && !visible {
                let raw = &source[range.clone()];
                let opening = raw.bytes().take_while(|b| *b == b'`').count();
                let closing = raw.bytes().rev().take_while(|b| *b == b'`').count();
                preview.concealed.push(range.start..range.start + opening);
                preview.concealed.push(range.end - closing..range.end);
            }
            if node.kind == "Link" {
                preview.styles.push(Span {
                    underline: Some(color(theme.accent)),
                    ..style().color(color(theme.accent))
                });
                let raw = &source[range.clone()];
                if !visible
                    && raw.starts_with('[')
                    && raw.ends_with(')')
                    && let Some(close) = nodes[index + 1..]
                        .iter()
                        .take_while(|child| child.from < range.end && child.to <= range.end)
                        .find(|child| {
                            child.kind == "LinkMark" && source[child.from..].starts_with("](")
                        })
                {
                    preview.concealed.push(range.start..range.start + 1);
                    preview.concealed.push(close.from..range.end);
                }
            }
            if node.kind == "WikiLink" {
                preview.styles.push(Span {
                    underline: Some(color(theme.accent)),
                    ..style().color(color(theme.accent))
                });
                if !visible {
                    let label = nodes[index + 1..]
                        .iter()
                        .take_while(|child| child.from < range.end && child.to <= range.end)
                        .filter(|child| matches!(child.kind.as_str(), "WikiTarget" | "WikiAlias"))
                        .last();
                    if let Some(label) = label {
                        preview.concealed.push(range.start..label.from);
                        preview.concealed.push(label.to..range.end);
                    }
                }
            }
        }
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_syntax_off_the_active_line_and_keeps_raw_offsets() {
        let source = "# 🪴 Garden\n\nRead **slowly**, try `x`, or [visit](https://example.org).";
        let nodes = hibi_lezer_md::parse(source).unwrap();
        let colors = &hibi_theme::colorscheme(hibi_theme::DEFAULT_LIGHT)
            .unwrap()
            .colors;
        let preview = Preview::new(source, &nodes, 0..11, colors);
        let hidden: Vec<_> = preview
            .concealed
            .iter()
            .map(|r| &source[r.clone()])
            .collect();
        assert_eq!(
            hidden,
            ["**", "**", "`", "`", "[", "](https://example.org)"]
        );
        let preview = Preview::new(source, &nodes, 15..source.len(), colors);
        assert_eq!(preview.concealed, [0..2]);
    }
}
