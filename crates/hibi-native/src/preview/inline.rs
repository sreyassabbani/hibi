//! Headings and inline syntax: emphasis, code, links, wikilinks and escapes.

use rune::{Span, SpanStyle};

use super::{Action, Ctx, EM, Hit, heading_level, heading_size, mark_bg, mark_ink};
use crate::color;

impl Ctx<'_> {
    /// `.hibi-lp-heading`: 600 weight, the heading color, -0.02em tracking, per-level size.
    pub fn heading(&mut self, i: usize) {
        let level = heading_level(self.kind(i)).unwrap();
        let size = heading_size(level);
        let range = self.range(i);
        self.style(
            Span::new(range.start, range.end)
                .weight(600.0)
                .size(size)
                .color(color(self.theme.syntax_heading)),
        );
        // Rune reads every span style for every paragraph, so a long note's headings far from
        // view go without tracking where that can't change how they wrap. A top-level one has
        // the whole width.
        let top = self.parent[i].is_none_or(|p| self.kind(p) == "Document");
        let window = &self.out.window;
        if window.touches(range.clone()) || !top || !window.one_line(&self.src[range.clone()], size)
        {
            self.out
                .spacing
                .push(SpanStyle::new(range.start, range.end).letter_spacing(-0.02 * size));
        }
    }

    pub fn header_mark(&mut self, i: usize) {
        let Some(heading) = self.parent[i].filter(|&p| heading_level(self.kind(p)).is_some())
        else {
            return;
        };
        let size = heading_size(heading_level(self.kind(heading)).unwrap());
        let range = self.range(i);
        if self.kind(heading).starts_with("Setext") {
            // The underline line, with the line break before it, is syntax of the whole heading.
            let from = self.line_start(range.start).saturating_sub(1);
            let revealed = self.touched(&self.range(heading));
            self.syntax(from..range.end, size, revealed);
            return;
        }
        let revealed = self.touched(&range);
        let first = self.child(heading, "HeaderMark") == Some(i);
        if revealed {
            self.marker(range, size);
        } else if first {
            let hidden = self.with_space(range);
            self.conceal(hidden);
        } else {
            // A closing sequence takes the spaces before it.
            let before = self.src[..range.start].trim_end_matches([' ', '\t']).len();
            self.conceal(before..range.end);
        }
    }

    /// Emphasis, strong, strikethrough and `==highlight==`, with their delimiters.
    pub fn emphasis(&mut self, i: usize) {
        let range = self.range(i);
        let size = self.size(i);
        let mark_kind = match self.kind(i) {
            "Strikethrough" => "StrikethroughMark",
            "Highlight" => "HighlightMark",
            _ => "EmphasisMark",
        };
        let nodes = self.nodes;
        let marks = self.kids[i]
            .iter()
            .copied()
            .filter(|&k| nodes[k].kind == mark_kind);
        let (Some(open), Some(close)) = (marks.clone().next(), marks.clone().next_back()) else {
            return;
        };
        let inner = self.nodes[open].to..self.nodes[close].from;
        if inner.start >= inner.end {
            return;
        }
        let span = Span::new(inner.start, inner.end);
        match self.kind(i) {
            "Emphasis" => self.style(span.italic()),
            // `font-weight: bolder` is 700 in text and 900 in a 600 heading.
            "StrongEmphasis" => {
                let weight = if size > EM { 900.0 } else { 700.0 };
                self.style(span.weight(weight));
            }
            "Strikethrough" => self.out.strikes.push((inner.start, inner.end, None)),
            _ => self.style(span.bg(mark_bg(), 1.0).color(mark_ink())),
        }
        let revealed = self.touched(&range);
        for k in marks {
            self.syntax(self.range(k), size, revealed);
        }
    }

    /// `.hibi-lp-code`: 0.85em mono on the code background in the code ink.
    pub fn inline_code(&mut self, i: usize) {
        let nodes = self.nodes;
        let marks = self.kids[i]
            .iter()
            .copied()
            .filter(|&k| nodes[k].kind == "CodeMark");
        let (Some(open), Some(close)) = (marks.clone().next(), marks.clone().next_back()) else {
            return;
        };
        if open == close {
            return;
        }
        let size = self.size(i);
        let inner = self.nodes[open].to..self.nodes[close].from;
        if inner.start < inner.end {
            self.style(
                Span::new(inner.start, inner.end)
                    .mono()
                    .size(size * 0.85)
                    .color(color(self.theme.code_ink))
                    .bg(color(self.theme.code_background), 2.0),
            );
        }
        let revealed = self.touched(&self.range(i));
        for k in [open, close] {
            self.syntax(self.range(k), size, revealed);
        }
    }

    /// `.hibi-lp-link`: the link color with a 1px underline.
    pub fn link_text(&mut self, range: std::ops::Range<usize>) {
        let link = color(self.theme.syntax_link);
        if range.start < range.end && self.out.window.touches(range.clone()) {
            let mut span = Span::new(range.start, range.end).color(link);
            span.underline = Some(link);
            self.style(span);
        }
    }

    fn url_of(&self, i: usize) -> Option<String> {
        let url = self.child(i, "URL")?;
        let text = self.text(url);
        let text = text
            .strip_prefix('<')
            .and_then(|t| t.strip_suffix('>'))
            .unwrap_or(text);
        (!text.is_empty()).then(|| text.to_owned())
    }

    pub fn link(&mut self, i: usize) {
        let range = self.range(i);
        let nodes = self.nodes;
        let marks = self.kids[i]
            .iter()
            .copied()
            .filter(|&k| nodes[k].kind == "LinkMark");
        let size = self.size(i);
        let open = marks.clone().next();
        let close = marks.into_iter().find(|&m| self.text(m) == "]");
        let (Some(open), Some(close)) = (open, close) else {
            return;
        };
        if self.text(open) != "[" {
            return;
        }
        let label = self.nodes[open].to..self.nodes[close].from;
        // Only inline links render: a reference needs its definition, which isn't resolved yet,
        // and `[!note]` is a callout's title.
        let inline = self.src[self.nodes[close].to..].starts_with('(')
            && self.src[..range.end].ends_with(')');
        if !inline {
            return;
        }
        self.link_text(label.clone());
        let revealed = self.touched(&range);
        self.syntax(self.range(open), size, revealed);
        self.syntax(self.nodes[close].from..range.end, size, revealed);
        if let Some(url) = self.url_of(i) {
            self.out.hits.push(Hit {
                range: label,
                action: Action::Url(url),
            });
        }
    }

    pub fn autolink(&mut self, i: usize) {
        let Some(url) = self.child(i, "URL") else {
            return;
        };
        let range = self.range(i);
        let size = self.size(i);
        let revealed = self.touched(&range);
        let inner = self.range(url);
        self.link_text(inner.clone());
        self.syntax(range.start..inner.start, size, revealed);
        self.syntax(inner.end..range.end, size, revealed);
        if let Some(text) = self.url_of(i) {
            self.out.hits.push(Hit {
                range: inner,
                action: Action::Url(text),
            });
        }
    }

    /// A URL written in the text without markup.
    pub fn bare_url(&mut self, i: usize) {
        let parent = self.parent[i].map(|p| self.kind(p));
        if matches!(
            parent,
            Some("Link" | "Image" | "LinkReference" | "Autolink")
        ) {
            return;
        }
        let range = self.range(i);
        self.link_text(range.clone());
        self.out.hits.push(Hit {
            action: Action::Url(self.text(i).to_owned()),
            range,
        });
    }

    /// `[[target]]` and `[[target|alias]]`: the label reads as a link, the rest is syntax.
    pub fn wiki_link(&mut self, i: usize) {
        let range = self.range(i);
        let Some(target) = self.child(i, "WikiTarget") else {
            return;
        };
        let alias = self.child(i, "WikiAlias");
        let label = self.range(alias.unwrap_or(target));
        let size = self.size(i);
        let revealed = self.touched(&range);
        self.link_text(label.clone());
        self.syntax(range.start..label.start, size, revealed);
        self.syntax(label.end..range.end, size, revealed);
        self.out.hits.push(Hit {
            range: label,
            action: Action::Wiki(self.text(target).to_owned()),
        });
    }

    pub fn escape(&mut self, i: usize) {
        let range = self.range(i);
        let revealed = self.touched(&range);
        let size = self.size(i);
        self.syntax(range.start..range.start + 1, size, revealed);
    }
}
