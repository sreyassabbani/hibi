//! The headings and links in a note, read from its parsed Markdown.

use std::collections::HashMap;

use hibi_lezer_md::Span;
use hibi_semantics::{OutlinePart, outline_label};

pub struct Heading {
    pub offset: usize,
    pub level: u8,
    pub label: String,
}

pub fn headings(source: &str, nodes: &[Span]) -> Vec<Heading> {
    let body = body_start(source);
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
            if node.from < body {
                return None;
            }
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

fn descendants(nodes: &[Span], index: usize) -> &[Span] {
    let node = &nodes[index];
    let tail = &nodes[index + 1..];
    &tail[..tail.partition_point(|child| child.from < node.to)]
}

fn children(nodes: &[Span]) -> impl Iterator<Item = (&Span, &[Span])> {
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
        match child.kind.as_str() {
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
                        kind: String::new(),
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

fn find<'a>(nodes: &'a [Span], kind: &str) -> Option<&'a Span> {
    children(nodes)
        .map(|(node, _)| node)
        .find(|node| node.kind == kind)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reference {
    Local(String),
    Wiki(String),
}

pub fn references(source: &str, nodes: &[Span]) -> Vec<Reference> {
    let body = body_start(source);
    let mut definitions = HashMap::new();
    for (index, span) in nodes.iter().enumerate() {
        if span.kind == "LinkReference" && span.from >= body {
            let nodes = descendants(nodes, index);
            if let (Some(label), Some(url)) = (find(nodes, "LinkLabel"), find(nodes, "URL")) {
                definitions
                    .entry(label_key(&source[label.from..label.to]))
                    .or_insert_with(|| destination(&source[url.from..url.to]));
            }
        }
    }
    nodes
        .iter()
        .enumerate()
        .filter(|(_, span)| span.from >= body)
        .filter_map(|(index, span)| match span.kind.as_str() {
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
        })
        .collect()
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
    let mut chars = raw.chars().peekable();
    let mut result = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            result.push(chars.next().unwrap());
        } else {
            result.push(ch);
        }
    }
    result
}

// The native parser uses Markdown for the whole buffer. A leading, closed YAML
// block belongs to the note's metadata and contributes neither headings nor links.
fn body_start(source: &str) -> usize {
    let mut lines = source.split_inclusive('\n');
    let Some(first) = lines.next() else { return 0 };
    if first.trim_start_matches('\u{feff}').trim_end() != "---" {
        return 0;
    }
    let mut end = first.len();
    let mut has_mapping = false;
    for line in lines {
        end += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return if has_mapping { end } else { 0 };
        }
        // A divider followed by Markdown is common. Only skip delimited
        // content that starts like a block mapping.
        if !has_mapping {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            has_mapping = line.split_once(':').is_some_and(|(key, value)| {
                !key.is_empty() && (value.is_empty() || value.starts_with([' ', '\t']))
            });
            if !has_mapping {
                return 0;
            }
        }
    }
    0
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
