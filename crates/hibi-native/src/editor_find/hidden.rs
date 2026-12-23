//! The source ranges the formatted view hides or replaces when no line is revealed.
//!
//! Search needs only these, not the preview's styles, fills, widgets or code highlighting.
//! This mirrors what `Preview::new` puts in `concealed` and `replacements` with no selection;
//! `tests::hidden_ranges_match_the_preview` holds the two together.

use std::collections::HashMap;
use std::ops::Range;

use hibi_lezer_md::Span as Node;

use crate::blocks::BlockTree;
use crate::preview::heading_level;

struct Walk<'a> {
    src: &'a str,
    nodes: &'a [Node],
    tree: &'a BlockTree,
    out: Vec<Range<usize>>,
    /// Each list item's place among its list's items, filled a list at a time.
    places: HashMap<usize, usize>,
}

/// The ranges, in no particular order. They may overlap.
pub fn ranges(src: &str, nodes: &[Node], tree: &BlockTree) -> Vec<Range<usize>> {
    let mut walk = Walk {
        src,
        nodes,
        tree,
        out: Vec::new(),
        places: HashMap::new(),
    };
    for i in 0..nodes.len() {
        walk.node(i);
    }
    walk.out
}

impl Walk<'_> {
    fn kind(&self, i: usize) -> &str {
        self.nodes[i].kind
    }

    fn range(&self, i: usize) -> Range<usize> {
        self.nodes[i].from..self.nodes[i].to
    }

    fn text(&self, i: usize) -> &str {
        &self.src[self.range(i)]
    }

    fn kids(&self, i: usize) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.tree.children[i].iter().copied()
    }

    fn child(&self, i: usize, kind: &str) -> Option<usize> {
        self.kids(i).find(|&k| self.kind(k) == kind)
    }

    fn parent(&self, i: usize, kind: &str) -> Option<usize> {
        self.tree.parent[i].filter(|&p| self.kind(p) == kind)
    }

    fn ancestor(&self, mut i: usize, kind: &str) -> Option<usize> {
        while let Some(p) = self.tree.parent[i] {
            if self.kind(p) == kind {
                return Some(p);
            }
            i = p;
        }
        None
    }

    fn hide(&mut self, range: Range<usize>) {
        if range.start < range.end {
            self.out.push(range);
        }
    }

    fn with_space(&self, range: Range<usize>) -> Range<usize> {
        let spaces = self.src.as_bytes()[range.end..]
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        range.start..range.end + spaces
    }

    fn line_start(&self, at: usize) -> usize {
        self.src[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.src[at..].find('\n').map_or(self.src.len(), |i| at + i)
    }

    fn task_of(&self, item: usize) -> Option<usize> {
        let &first = self.tree.children[item].get(1)?;
        (self.kind(first) == "Task").then_some(first)
    }

    fn node(&mut self, i: usize) {
        match self.kind(i) {
            "HeaderMark" => self.header_mark(i),
            "Emphasis" => self.marks(i, "EmphasisMark"),
            "StrongEmphasis" => self.marks(i, "EmphasisMark"),
            "Strikethrough" => self.marks(i, "StrikethroughMark"),
            "Highlight" => self.marks(i, "HighlightMark"),
            "InlineCode" => self.inline_code(i),
            "Link" => self.link(i),
            "Autolink" => {
                if let Some(url) = self.child(i, "URL") {
                    self.around(self.range(i), self.range(url));
                }
            }
            "WikiLink" => {
                if let Some(target) = self.child(i, "WikiTarget") {
                    let label = self.child(i, "WikiAlias").unwrap_or(target);
                    self.around(self.range(i), self.range(label));
                }
            }
            "Escape" => {
                let from = self.nodes[i].from;
                self.hide(from..from + 1);
            }
            "ListMark" => self.list_mark(i),
            "TaskMarker" => self.task(i),
            "Blockquote" => self.callout(i),
            "QuoteMark" => {
                if self.ancestor(i, "Blockquote").is_some() {
                    self.hide(self.with_space(self.range(i)));
                }
            }
            "FencedCode" => self.fence(i),
            "HorizontalRule" => self.hide(self.range(i)),
            _ => {}
        }
    }

    /// Hides what is in `outer` before and after `inner`.
    fn around(&mut self, outer: Range<usize>, inner: Range<usize>) {
        self.hide(outer.start..inner.start);
        self.hide(inner.end..outer.end);
    }

    fn header_mark(&mut self, i: usize) {
        let Some(heading) = self.tree.parent[i].filter(|&p| heading_level(self.kind(p)).is_some())
        else {
            return;
        };
        let range = self.range(i);
        if self.kind(heading).starts_with("Setext") {
            let from = self.line_start(range.start).saturating_sub(1);
            self.hide(from..range.end);
        } else if self.child(heading, "HeaderMark") == Some(i) {
            self.hide(self.with_space(range));
        } else {
            let before = self.src[..range.start].trim_end_matches([' ', '\t']).len();
            self.hide(before..range.end);
        }
    }

    fn marks(&mut self, i: usize, kind: &str) {
        let marks: Vec<_> = self.kids(i).filter(|&k| self.kind(k) == kind).collect();
        let (Some(&open), Some(&close)) = (marks.first(), marks.last()) else {
            return;
        };
        if self.nodes[open].to >= self.nodes[close].from {
            return;
        }
        for k in marks {
            self.hide(self.range(k));
        }
    }

    fn inline_code(&mut self, i: usize) {
        let marks: Vec<_> = self
            .kids(i)
            .filter(|&k| self.kind(k) == "CodeMark")
            .collect();
        if let [open, .., close] = *marks {
            self.hide(self.range(open));
            self.hide(self.range(close));
        }
    }

    fn link(&mut self, i: usize) {
        let marks = || self.kids(i).filter(|&k| self.kind(k) == "LinkMark");
        let (Some(open), Some(close)) = (marks().next(), marks().find(|&m| self.text(m) == "]"))
        else {
            return;
        };
        let end = self.nodes[i].to;
        // Only inline links hide their syntax.
        if self.text(open) != "["
            || !self.src[self.nodes[close].to..].starts_with('(')
            || !self.src[..end].ends_with(')')
        {
            return;
        }
        let close = self.nodes[close].from;
        self.hide(self.range(open));
        self.hide(close..end);
    }

    /// A numbered item's place counts only the items before it.
    fn place(&mut self, list: usize, item: usize) -> usize {
        if let Some(&place) = self.places.get(&item) {
            return place;
        }
        let items = self.tree.children[list]
            .iter()
            .filter(|&&k| self.nodes[k].kind == "ListItem");
        for (place, &k) in items.enumerate() {
            self.places.insert(k, place);
        }
        self.places.get(&item).copied().unwrap_or(0)
    }

    fn list_mark(&mut self, i: usize) {
        let Some(item) = self.parent(i, "ListItem") else {
            return;
        };
        let Some(list) = self.tree.parent[item] else {
            return;
        };
        let range = self.range(i);
        let task = self.task_of(item).is_some();
        let ordered = self.kind(list) == "OrderedList";
        if task && !ordered {
            self.hide(self.with_space(range));
        } else if ordered {
            let first = self
                .child(list, "ListItem")
                .and_then(|first| self.child(first, "ListMark"))
                .and_then(|mark| {
                    self.text(mark)
                        .trim_end_matches(['.', ')'])
                        .parse::<usize>()
                        .ok()
                })
                .unwrap_or(1);
            let number = format!("{}.", first + self.place(list, item));
            if self.text(i) != number {
                self.hide(range);
            }
        } else if matches!(self.text(i), "-" | "+" | "*") {
            self.hide(range);
        }
        self.indentation(i, item);
    }

    /// The source's own indentation of a list item and of its paragraphs' later lines.
    fn indentation(&mut self, i: usize, item: usize) {
        let quoted = self.ancestor(item, "Blockquote").is_some();
        let lead = |b: &u8| matches!(b, b' ' | b'\t') || (quoted && *b == b'>');
        let mark = self.nodes[i].from;
        let line = self.line_start(mark);
        if self.src[line..mark].bytes().all(|b| lead(&b)) {
            self.hide(line..mark);
        }
        let tree = self.tree;
        for &k in &tree.children[item] {
            if !matches!(self.kind(k), "Paragraph" | "Task") {
                continue;
            }
            let range = self.range(k);
            let mut at = self.line_start(range.start);
            while at < range.end {
                if at > line {
                    let indent = self.src[at..].bytes().take_while(lead).count();
                    self.hide(at..at + indent);
                }
                at = self.line_end(at) + 1;
            }
        }
    }

    fn task(&mut self, i: usize) {
        let Some(task) = self.parent(i, "Task") else {
            return;
        };
        if let Some(item) = self.parent(task, "ListItem")
            && self.task_of(item) == Some(task)
        {
            self.hide(self.range(i));
        }
    }

    /// The `[!type]` of a callout, which the preview replaces with a label.
    fn callout(&mut self, i: usize) {
        let end = self.nodes[i].to;
        let first = (i + 1..self.nodes.len())
            .take_while(|&k| self.nodes[k].from < end)
            .find(|&k| self.kind(k) == "QuoteMark" && self.ancestor(k, "Blockquote") == Some(i));
        let Some(first) = first else { return };
        let start = self.with_space(self.range(first)).end;
        let rest = &self.src[start..];
        let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
        let Some(tag) = line.strip_prefix("[!") else {
            return;
        };
        let name = tag.split(']').next().unwrap_or("");
        if !name.is_empty() && tag.contains(']') {
            self.hide(start..start + name.len() + 3);
        }
    }

    /// The marks of an opening fence that names its language.
    fn fence(&mut self, i: usize) {
        if self.child(i, "CodeInfo").is_none() {
            return;
        }
        let start = self.nodes[i].from;
        let marks = self.src[start..self.line_end(start)]
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t' | b'`' | b'~'))
            .count();
        self.hide(start..start + marks);
    }
}
