//! Moving a Markdown block among its siblings as one edit, ported from Electron's
//! `src/addons/block-drag/formatted.ts`. A block takes its separators with it, numbered items
//! keep the number of each place, and a move that would change what any block is doesn't happen.

use std::ops::Range;

use hibi_lezer_md::Span as Node;

/// Parent and child indices into one parsed note.
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct BlockTree {
    pub parent: Vec<Option<usize>>,
    pub children: Children,
    /// Frontmatter stays first.
    frontmatter: usize,
}

/// All sibling lists share one allocation. Leaf nodes need only an offset.
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct Children {
    offsets: Vec<usize>,
    indices: Vec<usize>,
}

impl std::ops::Index<usize> for Children {
    type Output = [usize];
    fn index(&self, i: usize) -> &[usize] {
        &self.indices[self.offsets[i]..self.offsets[i + 1]]
    }
}

pub struct Blocks<'a> {
    src: &'a str,
    nodes: &'a [Node],
    tree: &'a BlockTree,
}

/// A whole-text edit that moves a block, and where it puts the selection.
#[derive(Debug, PartialEq)]
pub struct Move {
    pub text: String,
    pub anchor: usize,
    pub focus: usize,
}

struct Change {
    range: Range<usize>,
    insert: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

fn is_list(kind: &str) -> bool {
    matches!(kind, "BulletList" | "OrderedList")
}

/// Whether a kind holds other blocks.
fn is_container(kind: &str) -> bool {
    is_list(kind) || matches!(kind, "Document" | "Blockquote" | "ListItem")
}

pub fn is_block(kind: &str) -> bool {
    is_container(kind)
        || crate::preview::heading_level(kind).is_some()
        || matches!(
            kind,
            "Paragraph"
                | "Task"
                | "FencedCode"
                | "CodeBlock"
                | "HorizontalRule"
                | "HTMLBlock"
                | "CommentBlock"
                | "ProcessingInstructionBlock"
                | "LinkReference"
                | "Table"
                | "BlockMath"
        )
}

/// Text between sibling blocks: line breaks, indentation and quote markers.
fn is_separator(text: &str) -> bool {
    text.chars().all(|c| c.is_whitespace() || c == '>')
}

fn is_blank(text: &str) -> bool {
    text.bytes().all(|b| matches!(b, b' ' | b'\t'))
}

fn spaces(text: &str) -> usize {
    text.bytes().take_while(|b| *b == b' ').count()
}

/// Whether spaces and then a tab open the text.
fn tabbed(text: &str) -> bool {
    text.as_bytes().get(spaces(text)) == Some(&b'\t')
}

/// The length of up to `count` quote markers, each with the space after it.
fn quote_prefix(line: &str, count: usize) -> usize {
    let bytes = line.as_bytes();
    let mut offset = 0;
    for _ in 0..count {
        let mut at = offset;
        while matches!(bytes.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        if bytes.get(at) != Some(&b'>') {
            break;
        }
        at += 1;
        if matches!(bytes.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        offset = at;
    }
    offset
}

fn quote_marks(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'>').count()
}

fn advance(column: usize, c: char) -> usize {
    if c == '\t' {
        column + 4 - column % 4
    } else {
        column + 1
    }
}

fn column(text: &str) -> usize {
    text.chars().fold(0, advance)
}

/// The byte where `text` reaches a column, if it does.
fn find_column(text: &str, wanted: usize) -> Option<usize> {
    let mut at = 0;
    for (i, c) in text.char_indices() {
        if at >= wanted {
            return Some(i);
        }
        at = advance(at, c);
    }
    (at >= wanted).then_some(text.len())
}

/// A separator with a blank line, so the blocks on either side stay apart.
fn apart(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let blank = lines.len() > 2
        && lines[1..lines.len() - 1].iter().any(|line| {
            line.bytes()
                .all(|b| matches!(b, b' ' | b'\t' | b'>' | b'\r'))
        });
    if blank {
        return text.to_owned();
    }
    let prefix = lines[lines.len() - 1].trim_end();
    let newline = if text.starts_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    format!("{newline}{prefix}{text}")
}

impl BlockTree {
    pub fn new(nodes: &[Node]) -> Self {
        let mut parent = vec![None; nodes.len()];
        let mut offsets = vec![0; nodes.len() + 1];
        let mut open: Vec<usize> = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            while let Some(&top) = open.last() {
                if nodes[top].from <= node.from && node.to <= nodes[top].to {
                    break;
                }
                open.pop();
            }
            if let Some(&top) = open.last() {
                parent[i] = Some(top);
                offsets[top] += 1;
            }
            open.push(i);
        }
        // Count up to each list's end, then fill backwards to leave its start.
        for i in 1..offsets.len() {
            offsets[i] += offsets[i - 1];
        }
        let mut indices = vec![0; offsets[nodes.len()]];
        for (i, &owner) in parent.iter().enumerate().rev() {
            if let Some(owner) = owner {
                offsets[owner] -= 1;
                indices[offsets[owner]] = i;
            }
        }
        Self {
            parent,
            children: Children { offsets, indices },
            frontmatter: crate::frontmatter::end(nodes),
        }
    }

    pub fn blocks<'a>(&'a self, src: &'a str, nodes: &'a [Node]) -> Blocks<'a> {
        Blocks {
            src,
            nodes,
            tree: self,
        }
    }
}

impl Blocks<'_> {
    pub fn kind(&self, node: usize) -> &'static str {
        self.nodes[node].kind
    }

    pub fn range(&self, node: usize) -> Range<usize> {
        self.nodes[node].from..self.nodes[node].to
    }

    fn line(&self, at: usize) -> Range<usize> {
        // Some callers look at the byte before the end of a block, inside a UTF-8 character.
        let at = self.src.floor_char_boundary(at);
        let from = self.src[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.src[at..].find('\n').map_or(self.src.len(), |i| at + i);
        let crlf =
            end < self.src.len() && self.src.as_bytes().get(end.wrapping_sub(1)) == Some(&b'\r');
        from..end - usize::from(crlf)
    }

    fn ancestors(&self, node: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(self.tree.parent[node], |&i| self.tree.parent[i])
    }

    fn quotes(&self, node: usize) -> usize {
        self.ancestors(node)
            .filter(|&i| self.kind(i) == "Blockquote")
            .count()
    }

    fn mark(&self, item: usize) -> Option<Range<usize>> {
        let mark = self.tree.children[item]
            .iter()
            .find(|&&i| self.kind(i) == "ListMark")?;
        Some(self.range(*mark))
    }

    /// How wide an item's marker is with the space after it, from the item's own indentation, or
    /// `None` if tabs or a marker on its parent's line would need reindenting.
    fn item_width(&self, mark: &Range<usize>, quotes: usize) -> Option<usize> {
        let line = self.line(mark.start);
        let prefix = &self.src[line.start..mark.start];
        if !prefix.bytes().all(|b| matches!(b, b' ' | b'>')) {
            return None;
        }
        let after = &self.src[mark.end..line.end];
        if tabbed(after) {
            return None;
        }
        let spaces = spaces(after);
        let gap = if spaces == after.len() || spaces > 4 {
            1
        } else {
            spaces
        };
        Some(mark.end - line.start - quote_prefix(&self.src[line.clone()], quotes) + gap)
    }

    /// Where a block's source starts. Its indentation belongs to it, not to the separator.
    pub fn from(&self, node: usize) -> Option<usize> {
        let at = self.nodes[node].from;
        let line = self.line(at).start;
        let prefix = &self.src[line..at];
        let quotes = self.quotes(node);
        let mut offset = quote_prefix(prefix, quotes);
        if quotes > 0 && quote_marks(&prefix[..offset]) != quotes {
            return None;
        }
        let container = self
            .ancestors(node)
            .find(|&i| matches!(self.kind(i), "Blockquote" | "ListItem"));
        if let Some(item) = container.filter(|&i| self.kind(i) == "ListItem") {
            let width = self.item_width(&self.mark(item)?, quotes)?;
            let wanted = column(&prefix[..offset]) + width;
            offset = find_column(prefix, wanted)?;
            // A tab that crosses the content column can't belong to the separator.
            if column(&prefix[..offset]) != wanted {
                return None;
            }
        }
        is_blank(prefix.get(offset..)?).then_some(line + offset)
    }

    /// Where a block's source ends. Blank lines of its container separate blocks.
    fn to(&self, node: usize) -> usize {
        let Range { start, end } = self.range(node);
        let quotes = self.quotes(node);
        let mut line = self.line(start.max(end.saturating_sub(1)));
        while line.start > start {
            let text = &self.src[line.clone()];
            let prefix = quote_prefix(text, quotes);
            if !is_blank(&text[prefix..]) {
                break;
            }
            let own = text[..prefix].rfind('>').is_some_and(|marker| {
                let at = line.start + marker;
                !(node + 1..self.nodes.len())
                    .take_while(|&i| self.nodes[i].from < end)
                    .any(|i| self.kind(i) == "QuoteMark" && self.nodes[i].from == at)
            });
            if own {
                break;
            }
            line = self.line(line.start - 1);
        }
        end.min(line.end)
    }

    fn blocks(&self, node: usize) -> impl DoubleEndedIterator<Item = usize> {
        self.tree.children[node]
            .iter()
            .copied()
            .filter(|&i| is_block(self.kind(i)))
    }

    /// The block next to `node` among its siblings.
    pub fn sibling(&self, node: usize, direction: Direction) -> Option<usize> {
        let parent = self.tree.parent[node]?;
        let from = self.from(node)?;
        let found = match direction {
            Direction::Up => self.blocks(parent).rev().find(|&i| i < node)?,
            Direction::Down => self.blocks(parent).find(|&i| i > node)?,
        };
        let found_from = self.from(found)?;
        let gap = match direction {
            Direction::Up => self.src.get(self.to(found)..from)?,
            Direction::Down => self.src.get(self.to(node)..found_from)?,
        };
        is_separator(gap).then_some(found)
    }

    /// Footnotes are several blocks to the parser; leave their source together.
    fn footnote(&self, node: usize) -> bool {
        match self.kind(node) {
            "LinkReference" => self.src[self.nodes[node].from..].starts_with("[^"),
            "CodeBlock" => self.tree.parent[node]
                .and_then(|parent| self.blocks(parent).rev().find(|&i| i < node))
                .is_some_and(|previous| self.footnote(previous)),
            _ => false,
        }
    }

    /// Open raw blocks absorb anything placed after them.
    fn closed(&self, node: usize) -> bool {
        let range = self.range(node);
        match self.kind(node) {
            "FencedCode" => self.tree.children[node].last().is_some_and(|&last| {
                self.kind(last) == "CodeMark" && self.nodes[last].from > range.start
            }),
            "HTMLBlock" | "CommentBlock" | "ProcessingInstructionBlock" => {
                let first = &self.src[range.start..self.line(range.start).end];
                let last = &self.src[self.line(range.start.max(range.end.saturating_sub(1)))];
                let ends = |start: &str, end: &str| first.starts_with(start) && last.contains(end);
                if ["<!--", "<?", "<![CDATA["]
                    .iter()
                    .any(|s| first.starts_with(s))
                {
                    return ends("<!--", "-->") || ends("<?", "?>") || ends("<![CDATA[", "]]>");
                }
                if first.starts_with("<!") {
                    return last.contains('>');
                }
                let first = first.to_ascii_lowercase();
                ["script", "style", "pre", "textarea"]
                    .iter()
                    .find(|tag| {
                        first
                            .strip_prefix('<')
                            .and_then(|rest| rest.strip_prefix(**tag))
                            .is_some_and(|rest| {
                                rest.is_empty()
                                    || rest.starts_with('>')
                                    || rest.starts_with(char::is_whitespace)
                            })
                    })
                    .is_none_or(|tag| last.to_ascii_lowercase().contains(&format!("</{tag}")))
            }
            _ => true,
        }
    }

    /// Frontmatter stays first, and an item's opening moves with the item.
    fn fixed(&self, node: usize) -> bool {
        let Some(parent) = self.tree.parent[node] else {
            return true;
        };
        self.nodes[node].from < self.tree.frontmatter
            || (self.kind(parent) == "ListItem" && self.blocks(parent).next() == Some(node))
    }

    /// Whether a drag can start from this block.
    pub fn movable(&self, node: usize) -> bool {
        !self.fixed(node) && self.from(node).is_some() && !self.footnote(node) && self.closed(node)
    }

    /// The innermost block at `at`, including one that starts or ends there.
    fn at(&self, at: usize) -> Option<usize> {
        let within = |node: &Node, after: bool| {
            if after {
                node.from <= at && at < node.to
            } else {
                node.from < at && at <= node.to
            }
        };
        // Nodes come parents first and in order, so whatever holds `at` also holds, or is, the
        // last node that starts before it.
        let deepest = |after| {
            let started = self.nodes.partition_point(|node| {
                if after {
                    node.from <= at
                } else {
                    node.from < at
                }
            });
            let last = started.checked_sub(1)?;
            std::iter::once(last)
                .chain(self.ancestors(last))
                .find(|&i| {
                    self.kind(i) != "Document"
                        && is_block(self.kind(i))
                        && within(&self.nodes[i], after)
                })
        };
        let size = |i: usize| self.nodes[i].to - self.nodes[i].from;
        match (deepest(true), deepest(false)) {
            (Some(a), Some(b)) => Some(if size(b) < size(a) { b } else { a }),
            (a, b) => a.or(b),
        }
    }

    /// The block a handle beside the line at `at` moves: an item rather than its first block,
    /// never a whole list, and a quote rather than its only paragraph.
    pub fn target(&self, at: usize) -> Option<usize> {
        let node = std::iter::successors(self.at(at), |&i| self.tree.parent[i])
            .take_while(|&i| self.kind(i) != "Document")
            .find(|&i| !is_list(self.kind(i)) && !self.fixed(i))?;
        let quote = self.tree.parent[node].filter(|&parent| {
            self.kind(node) == "Paragraph"
                && self.kind(parent) == "Blockquote"
                && self.blocks(parent).count() == 1
                && !self.fixed(parent)
        });
        Some(quote.unwrap_or(node))
    }

    /// The sibling of `block` that a drop at `at` lands beside.
    pub fn drop_sibling(&self, block: usize, at: usize) -> Option<usize> {
        let parent = self.tree.parent[block]?;
        let over = std::iter::successors(self.at(at), |&i| self.tree.parent[i])
            .find(|&i| self.tree.parent[i] == Some(parent) && is_block(self.kind(i)));
        over.or_else(|| self.blocks(parent).rev().find(|&i| self.nodes[i].from < at))
            .or_else(|| self.blocks(parent).next())
    }

    /// A drop beside a fixed block can only go after it.
    pub fn only_after(&self, node: usize) -> bool {
        self.nodes[node].from < self.tree.frontmatter
    }

    /// A numbered item's changes to take another marker, its later lines following the marker's
    /// change of width. The ranges count from the item's start.
    fn remarked(&self, item: usize, marker: &str) -> Option<Vec<Change>> {
        let mark = self.mark(item)?;
        let (from, to) = (self.from(item)?, self.to(item));
        let mut changes = vec![Change {
            range: mark.start - from..mark.end - from,
            insert: marker.into(),
        }];
        if marker.len() == mark.len() {
            return Some(changes);
        }
        let quotes = self.quotes(item);
        let width = self.item_width(&mark, quotes)?;
        let mut line = self.line(mark.start);
        while line.end < to {
            let next = self.src[line.end..].find('\n')? + line.end + 1;
            line = self.line(next);
            let text = &self.src[line.clone()];
            let offset = quote_prefix(text, quotes);
            let content = &text[offset..];
            if quote_marks(&text[..offset]) != quotes || is_blank(content) {
                continue;
            }
            if tabbed(content) {
                return None;
            }
            if spaces(content) < width {
                continue;
            }
            let start = line.start + offset - from;
            changes.push(Change {
                range: start..start + mark.len().saturating_sub(marker.len()),
                insert: " ".repeat(marker.len().saturating_sub(mark.len())),
            });
        }
        Some(changes)
    }

    /// The sibling the block will pass last, if this is a possible move.
    pub fn landing(&self, block: usize, target: usize, after: bool) -> Option<usize> {
        use Direction::{Down, Up};
        if target == block
            || !self.movable(block)
            || self.footnote(target)
            || self.tree.parent[block] != self.tree.parent[target]
        {
            return None;
        }
        let down = target > block;
        // The sibling the block goes in next to: after it going down, before it going up.
        let at = match (down, after) {
            (true, false) => self.sibling(target, Up)?,
            (false, true) => self.sibling(target, Down)?,
            _ => target,
        };
        if at == block || (!down && self.fixed(at)) || self.footnote(at) {
            return None;
        }
        if (down && !self.closed(at)) || self.from(at).is_none() {
            return None;
        }
        self.sibling(block, if down { Down } else { Up })?;
        Some(at)
    }

    /// Moves `block` beside its sibling `target`, after it or before it. `parse` reads the
    /// result, which must hold the same blocks in their new order.
    pub fn move_beside(
        &self,
        block: usize,
        target: usize,
        after: bool,
        selection: (usize, usize),
        parse: impl FnOnce(&str) -> Option<Vec<Node>>,
    ) -> Option<Move> {
        use Direction::{Down, Up};
        let at = self.landing(block, target, after)?;
        let down = at > block;
        let (block_from, block_to) = (self.from(block)?, self.to(block));
        let items = self.kind(block) == "ListItem";
        let join = |text: &str| {
            if items { text.to_owned() } else { apart(text) }
        };
        let (previous, next) = (self.sibling(block, Up), self.sibling(block, Down));
        let before = previous.map_or("", |i| &self.src[self.to(i)..block_from]);
        let following = match next {
            Some(i) => &self.src[block_to..self.from(i)?],
            None => "",
        };
        let mut text = self.src[block_from..block_to].to_owned();
        let mut own_changes = Vec::new();
        let mut changes = Vec::new();
        // The block's own place: its neighbors keep the separator on the far side of the move.
        match (previous, next) {
            (Some(previous), Some(next)) => changes.push(Change {
                range: self.to(previous)..self.from(next)?,
                insert: join(if down { before } else { following }),
            }),
            (Some(previous), None) => changes.push(Change {
                range: self.to(previous)..block_to,
                insert: String::new(),
            }),
            (None, Some(next)) => changes.push(Change {
                range: block_from..self.from(next)?,
                insert: String::new(),
            }),
            (None, None) => {}
        }
        // Numbered items keep each place's number: the block takes the number of its new place
        // and the items it passes move up or down one.
        if self.tree.parent[block].is_some_and(|i| self.kind(i) == "OrderedList") {
            let marker = |item| Some(&self.src[self.mark(item)?]);
            let mut passed = marker(block)?;
            let mut item = if down { next } else { previous }?;
            loop {
                let own = marker(item)?;
                if own != passed {
                    let start = self.from(item)?;
                    changes.push(Change {
                        range: start..self.to(item),
                        insert: apply(
                            &self.src[start..self.to(item)],
                            &self.remarked(item, passed)?,
                        ),
                    });
                }
                passed = own;
                if item == at {
                    break;
                }
                item = self.sibling(item, if down { Down } else { Up })?;
            }
            own_changes = self.remarked(block, passed)?;
            text = apply(&text, &own_changes);
        }
        // The new place: the separator the block had on that side and, for blocks other than
        // items, the one already there on the other.
        let far = self
            .sibling(at, if down { Down } else { Up })
            .filter(|_| !items);
        let (range, lead, tail) = if down {
            let end = self.to(at);
            match far {
                Some(far) => {
                    let far = self.from(far)?;
                    (end..far, join(following), join(&self.src[end..far]))
                }
                None => (end..end, join(following), String::new()),
            }
        } else {
            let start = self.from(at)?;
            match far {
                Some(far) => {
                    let end = self.to(far);
                    (end..start, join(&self.src[end..start]), join(before))
                }
                None => (start..start, String::new(), join(before)),
            }
        };
        let lead_len = lead.len();
        let moved = text.len();
        changes.push(Change {
            range,
            insert: lead + &text + &tail,
        });
        // An insertion goes before a replacement that starts at the same place. The block's own
        // insertion is the last pushed, so a stable sort would put it after.
        let inserted = changes.len() - 1;
        let mut order: Vec<usize> = (0..changes.len()).collect();
        order.sort_by_key(|&i| (changes[i].range.start, changes[i].range.end));
        let mut result = String::with_capacity(self.src.len() + 8);
        let (mut read, mut from) = (0, 0);
        for i in order {
            let change = &changes[i];
            result.push_str(self.src.get(read..change.range.start)?);
            if i == inserted {
                from = result.len() + lead_len;
            }
            result.push_str(&change.insert);
            read = change.range.end;
        }
        result.push_str(self.src.get(read..)?);
        debug_assert_eq!(result.get(from..from + moved), Some(text.as_str()));

        let nodes = parse(&result)?;
        let tree = BlockTree::new(&nodes);
        let after = tree.blocks(&result, &nodes);
        if result == self.src || self.outline(Some((block, at, down))) != after.outline(None) {
            return None;
        }
        // A selection inside the block moves with it. Otherwise the caret goes to its start.
        let place = |at: usize| from + map(&own_changes, at - block_from);
        let inside = |at: usize| (block_from..=block_to).contains(&at);
        let (anchor, focus) = selection;
        let (anchor, focus) = if inside(anchor) && inside(focus) {
            (place(anchor), place(focus))
        } else {
            let start = place(self.nodes[block].from);
            (start, start)
        };
        Some(Move {
            text: result,
            anchor,
            focus,
        })
    }

    #[cfg(test)]
    /// Moves the innermost block at the selection that can move one place up or down.
    pub fn step(
        &self,
        direction: Direction,
        selection: (usize, usize),
        parse: impl Fn(&str) -> Option<Vec<Node>>,
    ) -> Option<Move> {
        let (from, to) = (selection.0.min(selection.1), selection.0.max(selection.1));
        let innermost = self.at(from);
        let selected = std::iter::successors(innermost, |&i| self.tree.parent[i])
            .filter(|&i| self.kind(i) != "Document" && self.range(i) == (from..to))
            .last();
        std::iter::successors(selected.or(innermost), |&i| self.tree.parent[i])
            .take_while(|&i| self.kind(i) != "Document")
            .find_map(|node| {
                let target = self.sibling(node, direction)?;
                self.move_beside(
                    node,
                    target,
                    direction == Direction::Down,
                    selection,
                    &parse,
                )
            })
    }

    /// The structure of the note: what its blocks are, how they nest and what they say. With
    /// `moved`, as if the first block were beside the second.
    fn outline(&self, moved: Option<(usize, usize, bool)>) -> String {
        let mut out = String::new();
        if let Some(root) = (0..self.nodes.len()).find(|&i| self.tree.parent[i].is_none()) {
            self.describe(root, moved, &mut out);
        }
        out
    }

    fn describe(&self, node: usize, moved: Option<(usize, usize, bool)>, out: &mut String) {
        out.push('[');
        out.push_str(self.kind(node));
        if is_container(self.kind(node)) {
            let mut blocks: Vec<usize> = self.blocks(node).collect();
            if let Some((block, at, down)) = moved
                && self.tree.parent[block] == Some(node)
            {
                blocks.retain(|&i| i != block);
                let place = blocks.iter().position(|&i| i == at).unwrap_or(0);
                blocks.insert(place + usize::from(down), block);
            }
            for block in blocks {
                self.describe(block, moved, out);
            }
        } else {
            for line in self.src[self.range(node)].lines() {
                let line = line.trim_start_matches(|c: char| c.is_whitespace() || c == '>');
                if !line.trim_end().is_empty() {
                    out.push('\u{1}');
                    out.push_str(line.trim_end());
                }
            }
        }
        out.push(']');
    }
}

fn apply(text: &str, changes: &[Change]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut read = 0;
    for change in changes {
        out.push_str(&text[read..change.range.start]);
        out.push_str(&change.insert);
        read = change.range.end;
    }
    out.push_str(&text[read..]);
    out
}

/// Where an offset is after `changes`, staying before text inserted at it.
fn map(changes: &[Change], at: usize) -> usize {
    let mut moved = at as isize;
    for change in changes {
        if change.range.end <= at && !change.range.is_empty() || change.range.end < at {
            moved += change.insert.len() as isize - change.range.len() as isize;
        } else if change.range.start < at {
            moved -= (at - change.range.start) as isize;
        }
    }
    moved.max(0) as usize
}

#[cfg(test)]
#[path = "blocks_tests.rs"]
mod tests;
