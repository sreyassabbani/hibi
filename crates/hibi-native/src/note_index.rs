//! The headings and links in a note, read from its parsed Markdown.

use std::collections::HashMap;
use std::ops::Range;

use hibi_lezer_md::Span;
use hibi_semantics::{OutlinePart, outline_label};
use hibi_workspace::daily::Date;

use crate::links::unescape;

pub struct Heading {
    pub offset: usize,
    pub level: u8,
    pub label: String,
}

pub fn headings(source: &str, nodes: &[Span]) -> Vec<Heading> {
    nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| {
            let level = node
                .kind
                .strip_prefix("ATXHeading")
                .or_else(|| node.kind.strip_prefix("SetextHeading"))?
                .parse()
                .ok()?;
            let mut label = String::new();
            visible_text(source, node, descendants(nodes, index), &mut label);
            Some(Heading {
                offset: node.from,
                level,
                label: outline_label(&[OutlinePart::Text(label)]).label,
            })
        })
        .collect()
}

pub(crate) fn descendants(nodes: &[Span], index: usize) -> &[Span] {
    let node = &nodes[index];
    let tail = &nodes[index + 1..];
    &tail[..tail.partition_point(|child| child.from < node.to)]
}

pub(crate) fn children(nodes: &[Span]) -> impl Iterator<Item = (&Span, &[Span])> {
    let mut index = 0;
    std::iter::from_fn(move || {
        let node = nodes.get(index)?;
        let children = descendants(nodes, index);
        index += children.len() + 1;
        Some((node, children))
    })
}

fn visible_text(source: &str, node: &Span, nodes: &[Span], label: &mut String) {
    let mut from = node.from;
    for (child, nested) in children(nodes) {
        label.push_str(&source[from..child.from]);
        match child.kind {
            "HeaderMark" | "EmphasisMark" | "StrikethroughMark" | "CodeMark" | "QuoteMark"
            | "HTMLTag" | "Comment" => {}
            "Escape" => label.push_str(&source[child.from + 1..child.to]),
            "WikiLink" | "WikiEmbed" => {
                let value = find(nested, "WikiAlias").or_else(|| find(nested, "WikiTarget"));
                if let Some(value) = value {
                    label.push_str(&source[value.from..value.to]);
                }
            }
            "Link" | "Image" => {
                let mut marks = children(nested).filter(|(node, _)| node.kind == "LinkMark");
                if let (Some((open, _)), Some((close, _))) = (marks.next(), marks.next()) {
                    // Render the first pair of brackets' contents, including nested formatting.
                    let content = Span {
                        kind: "",
                        from: open.to,
                        to: close.from,
                    };
                    let start = nested.partition_point(|node| node.from < content.from);
                    let end = nested.partition_point(|node| node.from < content.to);
                    visible_text(source, &content, &nested[start..end], label);
                }
            }
            _ => visible_text(source, child, nested, label),
        }
        from = child.to;
    }
    label.push_str(&source[from..node.to]);
}

pub(crate) fn find<'a>(nodes: &'a [Span], kind: &str) -> Option<&'a Span> {
    children(nodes)
        .map(|(node, _)| node)
        .find(|node| node.kind == kind)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reference {
    Local(String),
    Wiki(String),
    /// `@2026.12.20`, a link where daily notes are on.
    Day(Date),
}

pub fn references(source: &str, nodes: &[Span]) -> Vec<Reference> {
    references_at(source, nodes)
        .into_iter()
        .map(|(_, reference)| reference)
        .collect()
}

/// [`references`] with the bytes each one takes up.
pub fn references_at(source: &str, nodes: &[Span]) -> Vec<(Range<usize>, Reference)> {
    let mut definitions = HashMap::new();
    for (index, span) in nodes.iter().enumerate() {
        if span.kind == "LinkReference" {
            let nodes = descendants(nodes, index);
            if let (Some(label), Some(url)) = (find(nodes, "LinkLabel"), find(nodes, "URL")) {
                definitions
                    .entry(label_key(&source[label.from..label.to]))
                    .or_insert_with(|| destination(&source[url.from..url.to]));
            }
        }
    }
    let target = |index: usize, span: &Span| -> Option<Reference> {
        match span.kind {
            "WikiLink" | "WikiEmbed" => {
                let target = find(descendants(nodes, index), "WikiTarget")?;
                Some(Reference::Wiki(source[target.from..target.to].to_owned()))
            }
            "Link" => {
                let nested = descendants(nodes, index);
                if let Some(url) = find(nested, "URL") {
                    return Some(Reference::Local(destination(&source[url.from..url.to])));
                }
                // Lezer also emits Link nodes for unresolved reference labels.
                let label = find(nested, "LinkLabel")
                    .map(|label| &source[label.from..label.to])
                    .filter(|label| *label != "[]");
                let label = label.or_else(|| {
                    let (end, _) = children(nested)
                        .filter(|(mark, _)| mark.kind == "LinkMark")
                        .nth(1)?;
                    Some(&source[span.from..end.to])
                })?;
                definitions
                    .get(&label_key(label))
                    .cloned()
                    .map(Reference::Local)
            }
            _ => None,
        }
    };
    nodes
        .iter()
        .enumerate()
        .filter_map(|(index, span)| Some((span.from..span.to, target(index, span)?)))
        .chain(
            crate::daily::mentions(source, nodes).map(|(range, day)| (range, Reference::Day(day))),
        )
        .collect()
}

/// How `line` reads without its Markdown, for a list of lines, and where in that the link at
/// `link` starts. `hidden` are bytes the note doesn't show, in order: the `@` of its days.
pub fn line_label(
    source: &str,
    nodes: &[Span],
    line: Range<usize>,
    link: Range<usize>,
    hidden: &[usize],
) -> (String, usize) {
    let link = link.start..link.end.min(line.end);
    // A bullet, number or checkbox says nothing about the line.
    let start = nodes
        .iter()
        .filter(|n| matches!(n.kind, "ListMark" | "TaskMarker"))
        .filter(|n| line.start <= n.from && n.to <= link.start)
        .map(|n| n.to)
        .max()
        .unwrap_or(line.start);
    let plain = |range: Range<usize>, label: &mut String| {
        let whole = Span {
            kind: "",
            from: range.start,
            to: range.end,
        };
        // Nodes that go on past the range, such as the paragraph, only hold others.
        let inside: Vec<Span> = nodes
            .iter()
            .filter(|n| n.kind != "Document" && range.start <= n.from && n.to <= range.end)
            .cloned()
            .collect();
        visible_text(source, &whole, &inside, label);
    };
    let read = |range: Range<usize>, label: &mut String| {
        let mut from = range.start;
        for &at in hidden.iter().filter(|at| range.contains(at)) {
            plain(from..at, label);
            from = at + 1;
        }
        plain(from..range.end, label);
    };
    let mut label = String::new();
    read(start..link.start, &mut label);
    label.drain(..label.len() - label.trim_start().len());
    let at = label.len();
    read(link.clone(), &mut label);
    read(link.end..line.end, &mut label);
    label.truncate(label.trim_end().len());
    (label, at)
}

fn label_key(label: &str) -> String {
    label[1..label.len() - 1]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn destination(raw: &str) -> String {
    let raw = raw
        .strip_prefix('<')
        .and_then(|raw| raw.strip_suffix('>'))
        .unwrap_or(raw);
    unescape(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_heading_labels_and_keeps_source_offsets() {
        let source = "---\ntitle: \"[[Metadata]]\"\n---\n\n> # 🌿 [**Garden**][ref]\n\n- ## [[Plan|Design]]\n\nSetext `label`\n---\n\n######\n\n[ref]: /Garden.md";
        let nodes = hibi_lezer_md::parse(source).unwrap();
        let headings = headings(source, &nodes);
        assert_eq!(
            headings
                .into_iter()
                .map(|h| (h.offset, h.level, h.label))
                .collect::<Vec<_>>(),
            [
                (source.find("# 🌿").unwrap(), 1, "🌿 Garden".to_owned()),
                (source.find("## [[").unwrap(), 2, "Design".to_owned()),
                (source.find("Setext").unwrap(), 2, "Setext label".to_owned()),
                (
                    source.find("######").unwrap(),
                    6,
                    "Untitled heading".to_owned()
                ),
            ],
        );
        assert_eq!(
            references(source, &nodes),
            [
                Reference::Local("/Garden.md".into()),
                Reference::Wiki("Plan".into())
            ],
        );
    }
}
