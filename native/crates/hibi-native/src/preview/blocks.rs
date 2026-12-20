//! Block structure: lists, tasks, quotes and callouts, rules, and the margins between blocks.

use rune::{Color, LineFill, LineLayout, Span, TextStyle};

use super::{Action, Ctx, EM, Gap, Hit, LEADING, LINE, heading_level, heading_size};
use crate::color;

/// The empty space a blockquote's 20px padding and 1px bar take before its text.
const QUOTE_INDENT: &str = "\u{2003}\u{2004}";
const ALERT_INDENT: &str = "\u{2003}";
/// Lines that hold a code block's padding are `--space-4` outside its text.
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
    fn hang(&mut self, i: usize, item: usize, shown: f32) {
        if self.ancestor(item, |k| k == "Blockquote").is_some() {
            return;
        }
        let mut depth = 1.0;
        let mut at = item;
        while let Some(outer) = self.ancestor(at, |k| k == "ListItem") {
            depth += 1.0;
            at = outer;
        }
        let text_x = depth * 1.5 * EM;
        let mark = self.range(i);
        let line = self.line_start(mark.start);
        // An item that starts on its parent's line has no line of its own to lay out.
        if self.src[line..mark.start].trim().is_empty() {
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
                    let indent = self.src[at..]
                        .bytes()
                        .take_while(|b| matches!(b, b' ' | b'\t'))
                        .count();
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
        let revealed = self.touched(&range);
        let size = self.size(i);
        let task = self.kids[item]
            .get(1)
            .is_some_and(|&k| self.kind(k) == "Task");
        // What stands in the space before the item's text.
        let mut shown = if revealed {
            width(self.text(i), size * 0.8) + width(" ", EM)
        } else {
            0.0
        };
        if revealed {
            self.marker(range, size);
        } else if task {
            // The checkbox stands where the bullet would.
            let hidden = self.with_space(range);
            self.conceal(hidden);
        } else if self.kind(list) == "OrderedList" {
            let first = self.kids[list]
                .iter()
                .copied()
                .find(|&k| self.kind(k) == "ListItem")
                .and_then(|first| self.child(first, "ListMark"))
                .and_then(|mark| {
                    self.text(mark)
                        .trim_end_matches(['.', ')'])
                        .parse::<usize>()
                        .ok()
                })
                .unwrap_or(1);
            let index = self.kids[list]
                .iter()
                .filter(|&&k| self.kind(k) == "ListItem")
                .position(|&k| k == item)
                .unwrap_or(0);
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
        self.hang(i, item, shown);
    }

    /// The checkbox that stands for `[ ]` and `[x]`, and the click that flips it.
    pub fn task(&mut self, i: usize) {
        let Some(task) = self.parent[i].filter(|&p| self.kind(p) == "Task") else {
            return;
        };
        let Some(item) = self.parent[task].filter(|&p| self.kind(p) == "ListItem") else {
            return;
        };
        // A marker after the item's first block is text, as on GitHub.
        if self.kids[item].get(1) != Some(&task) {
            return;
        }
        let range = self.range(i);
        let checked = self.text(i).contains(['x', 'X']);
        self.replace(range.clone(), if checked { "☑" } else { "☐" });
        self.style(Span::new(range.start, range.end).color(color(self.theme.accent)));
        self.out.hits.push(Hit {
            action: Action::Toggle(range.start),
            range,
        });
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

    pub fn blockquote(&mut self, i: usize) {
        let range = self.range(i);
        // Continuation lines keep their marks inside the paragraph.
        let marks: Vec<_> = (i + 1..self.nodes.len())
            .take_while(|&k| self.nodes[k].from < range.end)
            .filter(|&k| {
                self.kind(k) == "QuoteMark"
                    && self.ancestor(k, |kind| kind == "Blockquote") == Some(i)
            })
            .collect();
        // `> [!type] Title` on the first line makes a callout.
        let callout = marks.first().and_then(|&mark| {
            let rest = &self.src[self.with_space(self.range(mark)).end..];
            let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
            let start = self.with_space(self.range(mark)).end;
            let tag = line.strip_prefix("[!")?;
            let name = tag.split(']').next()?;
            (!name.is_empty() && tag.contains(']')).then(|| (start, name.to_owned()))
        });
        let indent = if callout.is_some() {
            ALERT_INDENT
        } else {
            QUOTE_INDENT
        };
        for &mark in &marks {
            let mark_range = self.range(mark);
            if self.touched(&mark_range) {
                self.marker(mark_range, EM);
            } else {
                let hidden = self.with_space(mark_range);
                self.replace(hidden, indent);
            }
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
                self.out.fills.push(
                    LineFill::new(range.start, range.end).left_bar(1.0, color(self.theme.border)),
                );
                self.style(Span::new(range.start, range.end).color(color(self.theme.syntax_quote)));
            }
        }
    }
}

/// How wide `text` is in the editor's font at `size` points.
fn width(text: &str, size: f32) -> f32 {
    let style = TextStyle::new(size, 400.0).family(crate::SANS);
    rune::text::measure(text, &[], style, None).0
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
                "HorizontalRule" => Margin(32.0, 32.0),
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
        let kids = self.blocks_of(i);
        let at = if top { kids.first() } else { kids.last() };
        let Some(&edge) = at else {
            return own;
        };
        let (prev, next) = (!top && kids.len() > 1, top && kids.len() > 1);
        own.max(self.collapsed(edge, prev, next, top))
    }

    fn top_blocks(&self) -> Vec<usize> {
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
    }

    pub fn count_blocks(&mut self) {
        let top = self.top_blocks();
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
                let at = self.range(block).start;
                self.out.gaps.push(Gap {
                    at,
                    height: 1.0,
                    rule: Some(0.0),
                });
            }
            if self.is_container(block) {
                let inner = self.blocks_of(block);
                self.sequence(&inner);
            }
        }
    }

    /// A byte on the last source line of `block`.
    fn block_end(&self, block: usize) -> usize {
        let end = self.range(block).end.min(self.src.len());
        if end > 0 && self.src.as_bytes()[end - 1] == b'\n' {
            end - 1
        } else {
            end
        }
    }

    /// Where the last line `block` shows is, as a byte a gap can hang below. A code block's
    /// concealed closing fence doesn't count.
    fn last_line(&self, block: usize) -> usize {
        if matches!(self.kind(block), "FencedCode" | "CodeBlock") {
            self.code_end(block)
        } else {
            self.block_end(block)
        }
    }

    /// The space between two sibling blocks: the larger of the margins, made of a gap below the
    /// first block, with its first blank line concealed when nobody is typing there.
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
            if matches!(kind, "FencedCode" | "CodeBlock") {
                height += self.code_pad(block);
            }
        }
        let at = self.last_line(prev);
        let after = self.line_end(self.block_end(prev)) + 1;
        let next_line = self.line_start(self.range(next).start);
        // `---` takes its own line as the space above it, and a rule goes under it.
        if self.kind(next) == "HorizontalRule" {
            height -= LINE;
        }
        let rule = (self.kind(prev) == "HorizontalRule").then_some(0.0);
        if after < next_line {
            // Lines between the blocks. The first becomes the gap unless it holds the caret.
            let blank_end = self.line_end(after);
            let blank = after..blank_end;
            let blank_line = self.src[blank.clone()].trim().is_empty();
            if blank_line && blank_end < self.src.len() {
                let active = self.sel.start <= blank_end && self.sel.end >= after;
                if !active {
                    self.conceal(after..blank_end + 1);
                    self.push_gap(at, height, rule);
                    return;
                }
            }
            self.push_gap(at, 0.0, rule);
            return;
        }
        self.push_gap(at, height, rule);
    }

    fn push_gap(&mut self, at: usize, height: f32, rule: Option<f32>) {
        let height = height.max(0.0) + rule.map_or(0.0, |_| 1.0);
        if height > 0.0 {
            self.out.gaps.push(Gap { at, height, rule });
        }
    }
}
