//! `$$` blocks. They close at the first `$$` of the same length, even where Markdown would end a
//! quote or list item first, as long as the text reads that way to Marked too.

use super::block::Context;
use super::inline::FORMULA_LIMIT;
use super::{Kind, Node, byte, run, skip_space};

#[derive(Default)]
pub struct Math {
    /// Where lines inside list items and quotes start their content.
    pub line_starts: Vec<usize>,
    /// A block has been looked at, so lines can be kept in the item around them.
    seen: bool,
    /// The line after a formula that ended with its item.
    item_end: Option<usize>,
    last: Option<(usize, usize, Option<Opening>)>,
}

#[derive(Clone, Copy)]
struct Opening {
    size: usize,
    /// Too long to set, so it stays text.
    over: bool,
}

/// A quote or list item around a formula.
enum Level {
    Quote,
    /// The item's content column.
    Item(usize),
}

impl<'a> Context<'a> {
    /// A line that opens a formula stays in the list item it would otherwise end.
    pub(super) fn keep_formula_in_item(&mut self) {
        if self.math.seen
            && self.line.next() == b'$'
            && self.line.depth < self.stack.len()
            && self.math.item_end != Some(self.line_start)
            && opening_run(self.line.text, self.line.pos) > 0
        {
            let depth = self.kept_depth();
            if self.stack[self.line.depth..depth]
                .iter()
                .any(|block| block.kind == Kind::ListItem)
            {
                self.line.depth = depth;
            }
        }
    }

    pub(super) fn block_math(&mut self) -> bool {
        self.math.seen = true;
        if self.line.next() != b'$' {
            return false;
        }
        let Some(opening) = self.formula(self.stack.len()) else {
            return false;
        };
        self.read_formula(opening);
        true
    }

    pub(super) fn formula_ends_leaf(&mut self) -> bool {
        if self.line.base_indent > 0 {
            self.math.line_starts.push(self.line_start + self.line.base);
        }
        if self.line.next() != b'$' {
            return false;
        }
        let depth = self.kept_depth();
        if self.formula(depth).is_none() {
            return false;
        }
        self.line.depth = depth;
        true
    }

    /// The blocks a line that doesn't repeat their indentation can still be in: all up to the
    /// next quote.
    fn kept_depth(&self) -> usize {
        let from = self.line.depth.min(self.stack.len());
        self.stack[from..]
            .iter()
            .position(|block| block.kind == Kind::Blockquote)
            .map_or(self.stack.len(), |i| from + i)
    }

    /// The formula that opens on this line inside the first `depth` blocks, if one does.
    fn formula(&mut self, depth: usize) -> Option<Opening> {
        let at = self.line_start + self.line.pos;
        if let Some((last, last_depth, found)) = self.math.last
            && (last, last_depth) == (at, depth)
        {
            return found;
        }
        let found = self.find_formula(depth);
        self.math.last = Some((at, depth, found));
        found
    }

    fn find_formula(&self, depth: usize) -> Option<Opening> {
        let (opening, pos) = (self.line.text, self.line.pos);
        let indent = opening.get(self.line.base..pos).unwrap_or_default();
        if indent.len() > 3 || indent.bytes().any(|b| b != b' ') {
            return None;
        }
        let size = opening_run(opening, pos);
        if size == 0 {
            return None;
        }
        let levels: Vec<Level> = self.stack[..depth]
            .iter()
            .filter_map(|block| match block.kind {
                Kind::Blockquote => Some(Level::Quote),
                Kind::ListItem => Some(Level::Item(block.value)),
                _ => None,
            })
            .collect();
        let in_item = matches!(levels.last(), Some(Level::Item(_)));
        let units = |text: &str| text.encode_utf16().count();
        let body = pos + size + run(opening, pos + size, b' ');
        let mut length = units(&opening[body..]);
        let (mut follows, mut blanks, mut blank) = (false, false, false);
        let mut next = self.line_start + opening.len() + 1;
        while next <= self.src.len() {
            let rest = &self.src[next..];
            let raw = rest.find('\n').map_or(rest, |end| &rest[..end]);
            let mut base = content_start(&levels, raw);
            if base.is_none() && !blank {
                base = lazy_start(&levels, raw);
            }
            let Some(base) = base else {
                follows |= blanks && in_item && self.next_item(depth, &levels, raw);
                break;
            };
            blank = is_blank(raw, base);
            blanks |= blank;
            follows |= !in_item || !blank;
            let close = closing_run(raw, base, size);
            length += 1 + units(&raw[base..close.unwrap_or(raw.len())]);
            if close.is_some() || (follows && length > FORMULA_LIMIT) {
                break;
            }
            next += raw.len() + 1;
        }
        follows.then_some(Opening {
            size,
            over: length > FORMULA_LIMIT,
        })
    }

    /// Whether `text` starts the next item of the list around the formula.
    fn next_item(&self, depth: usize, levels: &[Level], text: &str) -> bool {
        if content_start(&levels[..levels.len() - 1], text).is_none() {
            return false;
        }
        let from = self.stack[depth - 1].from;
        let line = self.src[..from].rfind('\n').map_or(0, |i| i + 1);
        let at = from - line;
        if at > 255 {
            return false;
        }
        let window = &self.src.as_bytes()[from..self.src.len().min(from + 11)];
        let text = text.as_bytes();
        let (lead, rest) = text.split_at(at.min(text.len()));
        lead.iter().all(|b| matches!(b, b' ' | b'\t' | b'>'))
            && marker(window).is_some_and(|mine| Some(mine) == marker(rest))
    }

    fn read_formula(&mut self, opening: Opening) {
        let from = self.line_start + self.line.pos;
        let mut nodes = vec![Node::new(Kind::MathMark, from, from + opening.size)];
        let mut texts: Vec<Node> = Vec::new();
        let add = |texts: &mut Vec<Node>, start: usize, end: usize| {
            if opening.over {
                return;
            }
            match texts.last_mut() {
                Some(last) if last.to == start => last.to = end,
                _ if end > start => texts.push(Node::new(Kind::MathText, start, end)),
                _ => {}
            }
        };
        let body = skip_space(self.line.text, self.line.pos + opening.size);
        add(
            &mut texts,
            self.line_start + body,
            self.line_start + self.line.text.len(),
        );
        let mut blank = false;
        while self.next_line()
            && (self.line.depth >= self.stack.len()
                || (!blank
                    && self.kept_depth() == self.stack.len()
                    && !ends_lazy_item(&self.line.text[self.line.base..])))
        {
            let (start, text, base) = (self.line_start, self.line.text, self.line.base);
            blank = is_blank(text, base);
            if !texts.is_empty() {
                add(&mut texts, start - 1, start);
            }
            nodes.extend(self.line.markers.iter().cloned());
            let Some(close) = closing_run(text, base, opening.size) else {
                add(&mut texts, start + base, start + text.len());
                continue;
            };
            add(&mut texts, start + base, start + close);
            let end = close + run(text, close, b'$');
            nodes.push(Node::new(Kind::MathMark, start + close, start + end));
            self.next_line();
            break;
        }
        nodes.extend(texts);
        nodes.sort_by_key(|node| node.from);
        let to = self.previous_line_end();
        self.add(Node::with(Kind::BlockMath, from, to, nodes));
        if blank && self.line.depth < self.stack.len() {
            self.math.item_end = Some(self.line_start);
        }
    }
}

/// How many `$` open a formula at `at`, or 0.
fn opening_run(text: &str, at: usize) -> usize {
    let size = run(text, at, b'$');
    if size >= 2 && !text[at + size..].contains('$') {
        size
    } else {
        0
    }
}

/// Where a run of at least `size` `$` ends a line, if those are the line's only ones.
fn closing_run(text: &str, from: usize, size: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > from && matches!(bytes[end - 1], b' ' | b'\r') {
        end -= 1;
    }
    let mut at = end;
    while at > from && bytes[at - 1] == b'$' {
        at -= 1;
    }
    (end - at >= size && !bytes[from..at].contains(&b'$')).then_some(at)
}

fn is_blank(text: &str, from: usize) -> bool {
    let rest = text.as_bytes().get(from..).unwrap_or_default();
    rest.iter().all(|b| matches!(b, b' ' | b'\t' | b'\r'))
}

/// Where a line's content starts inside `levels`, if it continues them.
fn content_start(levels: &[Level], text: &str) -> Option<usize> {
    let tab = |b: u8| matches!(b, b' ' | b'\t');
    let (mut pos, mut column, mut base) = (0, 0, 0);
    let step = |pos: &mut usize, column: &mut usize| {
        *column += if byte(text, *pos) == b'\t' {
            4 - *column % 4
        } else {
            1
        };
        *pos += 1;
    };
    for level in levels {
        match level {
            Level::Quote => {
                while tab(byte(text, pos)) {
                    step(&mut pos, &mut column);
                }
                if byte(text, pos) != b'>' {
                    return None;
                }
                step(&mut pos, &mut column);
                if tab(byte(text, pos)) {
                    step(&mut pos, &mut column);
                }
                base = column;
            }
            Level::Item(value) => {
                if text.as_bytes()[pos..].iter().all(|b| tab(*b)) {
                    pos = text.len();
                    continue;
                }
                base += value;
                while column < base && tab(byte(text, pos)) {
                    step(&mut pos, &mut column);
                }
                if column < base {
                    return None;
                }
            }
        }
    }
    Some(pos)
}

/// The same for a line that leaves out the indentation of the innermost items.
fn lazy_start(levels: &[Level], text: &str) -> Option<usize> {
    for keep in (0..levels.len()).rev() {
        if matches!(levels[keep], Level::Quote) {
            return None;
        }
        if let Some(base) = content_start(&levels[..keep], text) {
            return (!ends_lazy_item(&text[base..])).then_some(base);
        }
    }
    None
}

/// Whether a line without its item's indentation starts a block of its own.
fn ends_lazy_item(text: &str) -> bool {
    let indent = run(text, 0, b' ');
    if indent > 3 {
        return false;
    }
    let bytes = &text.as_bytes()[indent..];
    let ends = |at: usize| bytes.get(at).is_none_or(|b| matches!(b, b' ' | b'\t'));
    let Some(&first) = bytes.first() else {
        return false;
    };
    let same = bytes.iter().take_while(|b| **b == first).count();
    let rule = matches!(first, b'-' | b'*' | b'_')
        && bytes
            .iter()
            .all(|b| *b == first || matches!(b, b' ' | b'\t'))
        && bytes.iter().filter(|b| **b == first).count() >= 3;
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    rule || match first {
        b'-' | b'+' | b'*' => ends(1),
        b'#' => same <= 6 && ends(same),
        b'`' => same >= 3 && !bytes[same..].contains(&b'`'),
        b'~' => same >= 3,
        _ => {
            (1..=9).contains(&digits)
                && matches!(bytes.get(digits), Some(b'.' | b')'))
                && ends(digits + 1)
        }
    }
}

/// What tells a list's items from another's: the bullet, or what follows the number.
fn marker(text: &[u8]) -> Option<u8> {
    let digits = text.iter().take_while(|b| b.is_ascii_digit()).count();
    let at = match text.first()? {
        b'-' | b'+' | b'*' => 0,
        _ if (1..=9).contains(&digits) && matches!(text.get(digits), Some(b'.' | b')')) => digits,
        _ => return None,
    };
    text.get(at + 1)
        .is_none_or(|b| matches!(b, b' ' | b'\t'))
        .then(|| text[at])
}
