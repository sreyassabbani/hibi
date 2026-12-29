//! Block structure: lists, tasks, quotes and callouts, rules, and the margins between blocks.

use std::cell::RefCell;
use std::collections::HashMap;

use rune::{Color, LineFill, LineLayout, Span, TextStyle};

use super::{Ctx, EM, Gap, LEADING, LINE, heading_level, heading_size, task};
use crate::color;

/// How far each level of a quote sets its text in from the bar.
const QUOTE_INSET: f32 = 20.0;
/// The space a code block's surface leaves around its text.
pub const CODE_PADDING: f32 = 16.0;

impl Ctx<'_> {
    /// The number of the source line that holds byte `at`.
    pub fn line_number(&mut self, at: usize) -> usize {
        if self.starts.is_empty() {
            let after = self.src.match_indices('\n').map(|(i, _)| i + 1);
            self.starts = std::iter::once(0).chain(after).collect();
        }
        self.starts.partition_point(|start| *start <= at) - 1
    }

    /// Hangs a list item: its text starts and wraps 1.5em in for each level, with the marker in
    /// the space before it. The text stays in place when the caret reveals the Markdown marker,
    /// so the source's own indentation never shows (`.hibi-lp-list-mark`).
    fn hang(&mut self, i: usize, item: usize, shown: f32, extra: f32) {
        let inset = self.quote_depth(item) as f32 * QUOTE_INSET;
        let lead = |b: &u8| matches!(b, b' ' | b'\t') || (inset > 0.0 && *b == b'>');
        let mut depth = 1.0;
        let mut at = item;
        while let Some(outer) = self.ancestor(at, |k| k == "ListItem") {
            depth += 1.0;
            at = outer;
        }
        let text_x = inset + depth * 1.5 * EM + extra;
        let mark = self.range(i);
        let line = self.line_start(mark.start);
        // An item that starts on its parent's line has no line of its own to lay out.
        if self.src[line..mark.start].bytes().all(|b| lead(&b)) {
            self.conceal(line..mark.start);
            let number = self.line_number(line);
            let layout = LineLayout {
                first_line_x: (text_x - shown).max(0.0),
                wrap_x: text_x,
                nowrap: false,
            };
            self.out.indents.push((number, layout));
        }
        // Later lines of the item's own paragraphs line up with its text.
        let paragraphs: Vec<_> = self.kids[item]
            .iter()
            .filter(|&&k| matches!(self.kind(k), "Paragraph" | "Task"))
            .map(|&k| self.range(k))
            .collect();
        for range in paragraphs {
            let mut at = self.line_start(range.start);
            while at < range.end {
                if at > line {
                    let indent = self.src[at..].bytes().take_while(lead).count();
                    self.conceal(at..at + indent);
                    let number = self.line_number(at);
                    let layout = LineLayout {
                        first_line_x: text_x,
                        wrap_x: text_x,
                        nowrap: false,
                    };
                    self.out.indents.push((number, layout));
                }
                at = self.line_end(at) + 1;
            }
        }
    }

    pub fn list_mark(&mut self, i: usize) {
        let Some(item) = self.parent[i].filter(|&p| self.kind(p) == "ListItem") else {
            return;
        };
        let Some(list) = self.parent[item] else {
            return;
        };
        let range = self.range(i);
        let task = self.task_of(item).is_some();
        let ordered = self.kind(list) == "OrderedList";
        // A task's box stands for its bullet, so the caret doesn't bring the bullet back.
        let revealed = self.touched(&range) && (ordered || !task);
        let size = self.size(i);
        // What stands in the space before the item's text.
        // Ordered list numbers are visible at rest too, so keep them at EM when revealed.
        let mut shown = if revealed && ordered {
            width(&format!("{} ", self.text(i)), EM)
        } else if revealed {
            width(self.text(i), size * 0.8) + width(" ", EM)
        } else {
            0.0
        };
        if revealed {
            if ordered {
                if range.start < range.end {
                    self.out.styles.push(
                        Span::new(range.start, range.end)
                            .weight(400.0)
                            .size(EM)
                            .color(color(self.theme.muted)),
                    );
                }
            } else {
                self.marker(range, size);
            }
        } else if task && !ordered {
            // The checkbox stands where the bullet would.
            let hidden = self.with_space(range);
            self.conceal(hidden);
        } else if ordered {
            let (first, index) = self.numbering(list, item);
            let number = format!("{}.", first + index);
            shown = width(&format!("{number} "), EM);
            if self.text(i) != number {
                self.replace(range, number);
            }
        } else if matches!(self.text(i), "-" | "+" | "*") {
            // `disc`, `circle` and `square` by nesting depth.
            let mut depth = 1;
            let mut at = item;
            while let Some(outer) = self.ancestor(at, |k| k == "ListItem") {
                depth += 1;
                at = outer;
            }
            let bullet = ["•", "◦", "▪"][depth.min(3) - 1];
            shown = width(&format!("{bullet} "), EM);
            self.replace(range, bullet);
        }
        // A numbered task has both, so its text starts further in.
        let mut extra = 0.0;
        if task {
            shown += task::width();
            extra = if ordered { task::width() } else { 0.0 };
        }
        self.hang(i, item, shown, extra);
    }

    /// The number an ordered list starts at, and how many of its items come before `item`.
    /// Each list is read once, however many items ask.
    fn numbering(&mut self, list: usize, item: usize) -> (usize, usize) {
        if !self.lists.contains_key(&list) {
            let items: Vec<_> = self.kids[list]
                .iter()
                .copied()
                .filter(|&k| self.kind(k) == "ListItem")
                .collect();
            let first = items
                .first()
                .and_then(|&first| self.child(first, "ListMark"))
                .and_then(|mark| {
                    self.text(mark)
                        .trim_end_matches(['.', ')'])
                        .parse::<usize>()
                        .ok()
                })
                .unwrap_or(1);
            self.lists.insert(list, (first, items));
        }
        let (first, items) = &self.lists[&list];
        // Siblings are in the order of their nodes.
        (*first, items.binary_search(&item).unwrap_or(0))
    }

    /// The `>` marks of quote `quote` itself, in order. Those of a quote inside it are its own.
    fn quote_marks(&self, quote: usize) -> Vec<usize> {
        let mut marks = Vec::new();
        let mut open: Vec<usize> = self.kids[quote].iter().rev().copied().collect();
        while let Some(node) = open.pop() {
            match self.kind(node) {
                "Blockquote" => continue,
                "QuoteMark" => marks.push(node),
                _ => {}
            }
            open.extend(self.kids[node].iter().rev());
        }
        marks
    }

    pub fn rule(&mut self, i: usize) {
        let range = self.range(i);
        let revealed = self.touched(&range);
        self.syntax(range, EM, revealed);
    }

    /// GitHub alert and Obsidian callout types and their colors, as in `alerts.css`.
    fn alert_color(&self, kind: &str) -> Color {
        let theme = self.theme;
        color(match kind {
            "tip" => theme.status_success,
            "important" => theme.accent,
            "warning" => theme.status_warning,
            "caution" => theme.status_danger,
            _ => theme.status_info,
        })
    }

    /// How many quotes hold node `i`.
    fn quote_depth(&self, mut i: usize) -> usize {
        let mut depth = 0;
        while let Some(quote) = self.ancestor(i, |k| k == "Blockquote") {
            depth += 1;
            i = quote;
        }
        depth
    }

    pub fn blockquote(&mut self, i: usize) {
        let range = self.range(i);
        // Continuation lines keep their marks inside the paragraph.
        let marks = self.quote_marks(i);
        // `> [!type] Title` on the first line makes a callout.
        let callout = marks.first().and_then(|&mark| {
            let rest = &self.src[self.with_space(self.range(mark)).end..];
            let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
            let start = self.with_space(self.range(mark)).end;
            let tag = line.strip_prefix("[!")?;
            let name = tag.split(']').next()?;
            (!name.is_empty() && tag.contains(']')).then(|| (start, name.to_owned()))
        });
        for &mark in &marks {
            let mark = self.range(mark);
            if self.marks_shown && self.touched(&mark) {
                self.marker(mark, EM);
            } else {
                let hidden = self.with_space(mark);
                self.conceal(hidden);
            }
        }
        // Every line starts and wraps at the same place, and a marker that shows hangs in the
        // space before it, so nothing moves when the caret enters the quote.
        let depth = self.quote_depth(i) + 1;
        let text_x = depth as f32 * QUOTE_INSET;
        let mut at = self.line_start(range.start);
        while at < range.end {
            let end = self.line_end(at);
            let shown = if self.marks_shown && self.touched(&(at..end + 1)) {
                let marks = self.src[at..end]
                    .bytes()
                    .take_while(|b| matches!(b, b' ' | b'\t' | b'>'))
                    .filter(|b| *b == b'>')
                    .count();
                marks as f32 * (width(">", EM * 0.8) + width(" ", EM))
            } else {
                0.0
            };
            let number = self.line_number(at);
            let layout = LineLayout {
                first_line_x: (text_x - shown).max(0.0),
                wrap_x: text_x,
                nowrap: false,
            };
            self.out.indents.push((number, layout));
            at = end + 1;
        }
        match callout {
            Some((start, name)) => {
                let accent = self.alert_color(&name.to_lowercase());
                let mut tint = accent;
                tint.a = 0.06;
                self.out.fills.push(
                    LineFill::new(range.start, range.end)
                        .bg(tint)
                        .left_bar(3.0, accent)
                        .radius(0.0),
                );
                self.style(Span::new(range.start, range.end).color(color(self.theme.ink)));
                // The title: the type in its color and 600 weight, as a capitalized word.
                let title = start..start + name.len() + 3;
                self.style(
                    Span::new(title.start, title.end)
                        .weight(600.0)
                        .color(accent),
                );
                if !self.touched(&title) {
                    let lower = name.to_lowercase();
                    let mut chars = lower.chars();
                    let label: String = chars
                        .next()
                        .map(|first| first.to_uppercase().chain(chars).collect())
                        .unwrap_or_default();
                    self.replace(title, label);
                }
            }
            None => {
                // An inner quote is set in further; the outer one draws the bar.
                if depth == 1 {
                    let bar = color(self.theme.syntax_quote).alpha(0.4);
                    self.out
                        .fills
                        .push(LineFill::new(range.start, range.end).left_bar(3.0, bar));
                }
                self.style(Span::new(range.start, range.end).color(color(self.theme.syntax_quote)));
            }
        }
    }
}

/// How wide `text` is in the editor's font at `size` points. List markers and quote marks ask
/// on every build, and the font never changes, so each answer is kept.
fn width(text: &str, size: f32) -> f32 {
    thread_local! {
        static KEPT: RefCell<HashMap<u32, HashMap<String, f32>>> = RefCell::default();
    }
    KEPT.with_borrow_mut(|kept| {
        let kept = kept.entry(size.to_bits()).or_default();
        if let Some(&width) = kept.get(text) {
            return width;
        }
        // A list numbered in the billions must not keep them all.
        if kept.len() >= 20_000 {
            kept.clear();
        }
        let style = TextStyle::new(size, 400.0).family(crate::SANS);
        let width = rune::text::measure(text, &[], style, None).0;
        kept.insert(text.to_owned(), width);
        width
    })
}

fn is_block(kind: &str) -> bool {
    heading_level(kind).is_some()
        || matches!(
            kind,
            "Paragraph"
                | "Task"
                | "FencedCode"
                | "CodeBlock"
                | "Blockquote"
                | "BulletList"
                | "OrderedList"
                | "ListItem"
                | "HorizontalRule"
                | "Table"
                | "HTMLBlock"
                | "CommentBlock"
                | "ProcessingInstructionBlock"
                | "LinkReference"
                | "BlockMath"
        )
}

/// Collapsed block margins in points, `(top, bottom)`.
#[derive(Clone, Copy)]
struct Margin(f32, f32);

impl Ctx<'_> {
    fn blocks_of(&self, parent: usize) -> Vec<usize> {
        self.kids[parent]
            .iter()
            .copied()
            .filter(|&k| is_block(self.kind(k)))
            .collect()
    }

    fn is_container(&self, i: usize) -> bool {
        matches!(
            self.kind(i),
            "Blockquote" | "BulletList" | "OrderedList" | "ListItem"
        )
    }

    /// `margins()` of live-preview.ts: a block's own margins in its container.
    fn margin(&self, i: usize, has_prev: bool, has_next: bool) -> Margin {
        let kind = self.kind(i);
        let parent = self.parent[i].map(|p| self.kind(p));
        let is_list = matches!(kind, "BulletList" | "OrderedList");
        match parent {
            Some("ListItem") => {
                return if is_list {
                    Margin(4.8, 0.0)
                } else {
                    Margin(if has_prev { 16.0 } else { 0.0 }, 0.0)
                };
            }
            Some("BulletList" | "OrderedList") => {
                return Margin(if has_prev { 4.8 } else { 0.0 }, 0.0);
            }
            _ => {}
        }
        let space = if let Some(level) = heading_level(kind) {
            let size = heading_size(level);
            Margin(size * 1.4, size * 0.6)
        } else {
            match kind {
                "HorizontalRule" => Margin(16.0, 16.0),
                "Table" => Margin(20.0, 20.0),
                "Blockquote" | "FencedCode" | "CodeBlock" => Margin(16.0, 16.0),
                _ => Margin(0.0, 16.0),
            }
        };
        // A quote's last block has no bottom margin.
        if parent == Some("Blockquote") && !has_next {
            Margin(space.0, 0.0)
        } else {
            space
        }
    }

    /// The margin on one side of a block, collapsed with its first or last child.
    fn collapsed(&self, i: usize, has_prev: bool, has_next: bool, top: bool) -> f32 {
        let own = self.margin(i, has_prev, has_next);
        let own = if top { own.0 } else { own.1 };
        if !self.is_container(i) {
            return own;
        }
        let mut blocks = self.kids[i]
            .iter()
            .copied()
            .filter(|&k| is_block(self.kind(k)));
        let edge = if top {
            blocks.next()
        } else {
            blocks.next_back()
        };
        let Some(edge) = edge else {
            return own;
        };
        // Whether there is another block on the edge's inner side.
        let more = if top {
            blocks.next().is_some()
        } else {
            blocks.next_back().is_some()
        };
        let (prev, next) = (!top && more, top && more);
        own.max(self.collapsed(edge, prev, next, top))
    }

    fn top_blocks(&self) -> Vec<usize> {
        if self
            .nodes
            .first()
            .is_some_and(|root| root.kind == "Document" && root.to == self.src.len())
        {
            return self.blocks_of(0);
        }
        let roots: Vec<_> = (0..self.nodes.len())
            .filter(|&i| self.parent[i].is_none())
            .collect();
        match roots.as_slice() {
            [root] if self.kind(*root) == "Document" => self.blocks_of(*root),
            _ => roots
                .into_iter()
                .filter(|&i| is_block(self.kind(i)))
                .collect(),
        }
    }

    pub fn gaps(&mut self) {
        let top = self.top_blocks();
        self.sequence(&top);
        let full = top
            .iter()
            .filter(|&&i| self.out.window.touches(self.range(i)))
            .count();
        self.out.blocks = (full, top.len());
    }

    fn sequence(&mut self, siblings: &[usize]) {
        for (n, &block) in siblings.iter().enumerate() {
            if let Some(&next) = siblings.get(n + 1) {
                self.gap(block, next, n > 0, siblings.len() > n + 2);
            } else if self.kind(block) == "HorizontalRule" {
                self.push_gap(self.range(block).start, 0.0, true);
            }
            if self.is_container(block) {
                let inner = self.blocks_of(block);
                self.sequence(&inner);
            }
        }
    }

    /// A byte on the last line of `block` with any text.
    fn block_end(&self, block: usize) -> usize {
        let range = self.range(block);
        let text = self.src[range.clone()].trim_end_matches([' ', '\t', '\n', '>']);
        range.start + text.len()
    }

    /// The space between two sibling blocks: the larger of their margins, less the lines between
    /// them. Those lines are text like any other, so the caret can always reach them and nothing
    /// moves when it does.
    fn gap(&mut self, prev: usize, next: usize, has_prev: bool, next_has_next: bool) {
        let mut height = self
            .collapsed(prev, has_prev, true, false)
            .max(self.collapsed(next, true, next_has_next, true));
        for block in [prev, next] {
            let kind = self.kind(block);
            // A text line is 1.75 tall, Electron's headings 1.3: the extra leading is
            // half above the text and half below it.
            if let Some(level) = heading_level(kind) {
                height -= heading_size(level) * (LEADING - 1.3) / 2.0;
            }
            if kind == "CodeBlock" {
                height += CODE_PADDING;
            }
        }
        let at = self.block_end(prev);
        let after = self.line_end(at) + 1;
        let next_line = self.line_start(self.range(next).start);
        if after < next_line {
            height -= self.src[after..next_line].matches('\n').count() as f32 * LINE;
        }
        self.push_gap(at, height, self.kind(prev) == "HorizontalRule");
    }

    /// Adds space below the line that holds byte `at`, and the line of a `---` through it.
    fn push_gap(&mut self, at: usize, height: f32, rule: bool) {
        // The rule is a widget, which needs some height to be drawn.
        let height = height.max(if rule { 1.0 } else { 0.0 });
        if height > 0.0 {
            let rule = (rule && !self.touched(&self.line(at))).then_some(-LINE / 2.0);
            self.out.gaps.push(Gap { at, height, rule });
        }
    }

    fn line(&self, at: usize) -> std::ops::Range<usize> {
        self.line_start(at)..self.line_end(at)
    }
}
