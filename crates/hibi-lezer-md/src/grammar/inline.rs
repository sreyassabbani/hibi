//! Markup inside a paragraph, heading or table cell.

use std::collections::HashMap;

use super::{Kind, Node, byte, is_punctuation, is_space, is_word, longer, run, skip_space, space};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Underscore,
    Asterisk,
    Strike,
    Link,
    Image,
}

/// A run of markup that may open or close something.
#[derive(Clone, Copy)]
struct Delimiter {
    mark: Mark,
    from: usize,
    to: usize,
    opens: bool,
    closes: bool,
    /// The length the run had before parts of it were used.
    size: usize,
}

enum Part {
    Gone,
    Node(Node),
    Mark(Delimiter),
}

impl Part {
    fn mark(&self) -> Option<&Delimiter> {
        match self {
            Self::Mark(mark) => Some(mark),
            _ => None,
        }
    }
}

/// Formulas longer than this stay text.
pub const FORMULA_LIMIT: usize = 10_000;
/// How far a closing `$` may be.
const PAIR_LIMIT: usize = 65_536;

struct Inline<'a> {
    text: &'a str,
    /// Where `text` starts in the document. Positions below are within `text`.
    offset: usize,
    /// Where lines inside a list item start, which may follow the space before a closing `$`.
    line_starts: &'a [usize],
    parts: Vec<Part>,
    // The answers below hold for a range of positions, so long paragraphs stay linear.
    bracket: Option<(usize, usize)>,
    highlight: Option<(usize, usize, Option<usize>)>,
    dollar: Option<(usize, Option<usize>)>,
    runs: HashMap<u8, (usize, Option<usize>)>,
    brackets: Option<Vec<Option<usize>>>,
}

/// Reads the inline markup of `text`, which starts at `offset` in the document.
pub fn parse(text: &str, offset: usize, line_starts: &[usize]) -> Vec<Node> {
    let mut cx = Inline {
        text,
        offset,
        line_starts,
        parts: Vec::new(),
        bracket: None,
        highlight: None,
        dollar: None,
        runs: HashMap::new(),
        brackets: None,
    };
    let mut pos = 0;
    while pos < text.len() {
        pos = cx.token(pos).unwrap_or(pos + 1);
    }
    cx.resolve(0)
}

/// The end of a link destination starting at `at`.
pub enum Found {
    Yes(Node),
    /// Nothing here.
    No,
    /// It may go on past the text.
    Open,
}

impl Found {
    fn node(self) -> Option<Node> {
        match self {
            Self::Yes(node) => Some(node),
            _ => None,
        }
    }
}

pub fn url(text: &str, start: usize, offset: usize) -> Found {
    let bytes = text.as_bytes();
    if byte(text, start) == b'<' {
        let mut escaped = false;
        for (pos, &b) in bytes.iter().enumerate().skip(start + 1) {
            if b == b'>' && !escaped {
                return Found::Yes(Node::new(Kind::URL, start + offset, pos + 1 + offset));
            }
            if (b == b'<' && !escaped) || b == b'\n' {
                return Found::No;
            }
            escaped = b == b'\\';
        }
        return Found::Open;
    }
    let (mut depth, mut pos, mut escaped) = (0, start, false);
    while pos < bytes.len() {
        match bytes[pos] {
            b if space(b) => break,
            _ if escaped => escaped = false,
            b'(' => depth += 1,
            b')' if depth == 0 => break,
            b')' => depth -= 1,
            b'\\' => escaped = true,
            _ => {}
        }
        pos += 1;
    }
    if pos > start {
        Found::Yes(Node::new(Kind::URL, start + offset, pos + offset))
    } else if pos == bytes.len() {
        Found::Open
    } else {
        Found::No
    }
}

pub fn title(text: &str, start: usize, offset: usize) -> Option<Node> {
    let end = match byte(text, start) {
        b'(' => b')',
        quote @ (b'\'' | b'"') => quote,
        _ => return None,
    };
    let mut escaped = false;
    for (pos, &b) in text.as_bytes().iter().enumerate().skip(start + 1) {
        if escaped {
            escaped = false;
        } else if b == end {
            let (from, to) = (start + offset, pos + 1 + offset);
            return Some(Node::new(Kind::LinkTitle, from, to));
        } else if b == b'\\' {
            escaped = true;
        }
    }
    None
}

/// `[label]`. With `words`, a label of only spaces isn't one.
pub fn label(text: &str, start: usize, offset: usize, words: bool) -> Found {
    let mut blank = words;
    let mut escaped = false;
    let mut units = 0;
    for (i, c) in text.get(start + 1..).unwrap_or_default().char_indices() {
        if units >= 999 {
            break;
        }
        units += c.len_utf16();
        if escaped {
            escaped = false;
        } else if c == ']' {
            if blank {
                return Found::No;
            }
            let (from, to) = (start + offset, start + 1 + i + 1 + offset);
            return Found::Yes(Node::new(Kind::LinkLabel, from, to));
        } else {
            if !(c.is_ascii() && space(c as u8)) {
                blank = false;
            }
            if c == '[' {
                return Found::No;
            }
            escaped = c == '\\';
        }
    }
    Found::Open
}

impl Inline<'_> {
    fn byte(&self, at: usize) -> u8 {
        byte(self.text, at)
    }

    fn before(&self, at: usize) -> Option<char> {
        self.text[..at].chars().next_back()
    }

    fn after(&self, at: usize) -> Option<char> {
        self.text.get(at..)?.chars().next()
    }

    fn node(&self, kind: Kind, from: usize, to: usize) -> Node {
        Node::new(kind, from + self.offset, to + self.offset)
    }

    fn push(&mut self, kind: Kind, from: usize, to: usize, children: Vec<Node>) -> Option<usize> {
        let mut node = self.node(kind, from, to);
        node.fill(children);
        self.parts.push(Part::Node(node));
        Some(to)
    }

    /// Reads what starts at `pos` and returns where it ends.
    fn token(&mut self, pos: usize) -> Option<usize> {
        match self.byte(pos) {
            b'\\' => self.escape(pos),
            b'&' => self.entity(pos),
            b'`' => self.code(pos),
            b'<' => self.html(pos),
            b'=' => self.highlighted(pos),
            b'_' => self.emphasis(pos, Mark::Underscore),
            b'*' => self.emphasis(pos, Mark::Asterisk),
            b'~' => self.strikethrough(pos),
            b' ' => {
                let end = pos + run(self.text, pos, b' ');
                (self.byte(end) == b'\n' && end >= pos + 2)
                    .then(|| self.push(Kind::HardBreak, pos, end + 1, Vec::new()))?
            }
            b'[' => self
                .wiki(Kind::WikiLink, pos, pos + 2)
                .or_else(|| self.open(Mark::Link, pos, pos + 1)),
            b'!' => self.wiki(Kind::WikiEmbed, pos, pos + 3).or_else(|| {
                (self.byte(pos + 1) == b'[').then(|| self.open(Mark::Image, pos, pos + 2))?
            }),
            b'$' => self.math(pos),
            b'#' => self.hashtag(pos),
            b']' => self.link_end(pos),
            b if is_word(b) || matches!(b, b'.' | b'+' | b'-') => self.autolink(pos),
            _ => None,
        }
    }

    fn open(&mut self, mark: Mark, from: usize, to: usize) -> Option<usize> {
        self.delimiter(mark, from, to, true, false)
    }

    fn delimiter(
        &mut self,
        mark: Mark,
        from: usize,
        to: usize,
        opens: bool,
        closes: bool,
    ) -> Option<usize> {
        self.parts.push(Part::Mark(Delimiter {
            mark,
            from,
            to,
            opens,
            closes,
            size: to - from,
        }));
        Some(to)
    }

    fn escape(&mut self, pos: usize) -> Option<usize> {
        match self.byte(pos + 1) {
            b if b.is_ascii_punctuation() => self.push(Kind::Escape, pos, pos + 2, Vec::new()),
            b'\n' => self.push(Kind::HardBreak, pos, pos + 2, Vec::new()),
            _ => None,
        }
    }

    fn entity(&mut self, pos: usize) -> Option<usize> {
        let rest = &self.text.as_bytes()[pos + 1..];
        let rest = &rest[..rest.len().min(30)];
        let len = entity(rest)?;
        self.push(Kind::Entity, pos, pos + 1 + len, Vec::new())
    }

    fn code(&mut self, pos: usize) -> Option<usize> {
        if pos > 0 && self.byte(pos - 1) == b'`' {
            return None;
        }
        let size = run(self.text, pos, b'`');
        let mut at = pos + size;
        while at < self.text.len() {
            let ticks = run(self.text, at, b'`');
            if ticks == size {
                let end = at + size;
                let marks = vec![
                    self.node(Kind::CodeMark, pos, pos + size),
                    self.node(Kind::CodeMark, at, end),
                ];
                return self.push(Kind::InlineCode, pos, end, marks);
            }
            at += ticks.max(1);
        }
        None
    }

    fn html(&mut self, pos: usize) -> Option<usize> {
        let after = &self.text[pos + 1..];
        if after.is_empty() {
            return None;
        }
        // A domain part is at most 63 characters and can't end with a hyphen.
        let url = regex!(
            r"^(?:[a-zA-Z][-a-zA-Z0-9_+.]+:[^\s\x{feff}>]+|[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*)>"
        );
        if let Some(found) = url.find(after) {
            let end = pos + 1 + found.len();
            let parts = vec![
                self.node(Kind::LinkMark, pos, pos + 1),
                self.node(Kind::URL, pos + 1, end - 1),
                self.node(Kind::LinkMark, end - 1, end),
            ];
            return self.push(Kind::Autolink, pos, end, parts);
        }
        let mut span = |kind, len: usize| self.push(kind, pos, pos + 1 + len, Vec::new());
        if let Some(rest) = after.strip_prefix("!--") {
            let len = if rest.starts_with('>') {
                Some(1)
            } else if rest.starts_with("->") {
                Some(2)
            } else {
                rest.find("-->").map(|i| i + 3)
            };
            if let Some(len) = len {
                return span(Kind::Comment, 3 + len);
            }
        }
        if let Some(rest) = after.strip_prefix('?')
            && let Some(len) = rest.find("?>")
        {
            return span(Kind::ProcessingInstruction, 1 + len + 2);
        }
        let tag = regex!(
            r#"^(?:![A-Z](?s:.)*?>|!\[CDATA\[(?s:.)*?\]\]>|/[a-zA-Z][a-zA-Z0-9_-]*[\s\x{feff}]*>|[a-zA-Z][a-zA-Z0-9_-]*(?:[\s\x{feff}]+[a-zA-Z:_][a-zA-Z0-9_\-.:]*(?:[\s\x{feff}]*=[\s\x{feff}]*(?:[^\s\x{feff}"'=<>`]+|'[^']*'|"[^"]*"))?)*[\s\x{feff}]*/?>)"#
        );
        let len = tag.find(after)?.len();
        span(Kind::HTMLTag, len)
    }

    /// Whether a run between `from` and `to` can open and close, from what is beside it.
    fn flanking(&self, from: usize, to: usize) -> (bool, bool, bool, bool) {
        let (before, after) = (self.before(from), self.after(to));
        let blank = |c: Option<char>| c.is_none_or(is_space);
        let punct = |c: Option<char>| c.is_some_and(is_punctuation);
        let (s_before, s_after) = (blank(before), blank(after));
        let (p_before, p_after) = (punct(before), punct(after));
        let left = !s_after && (!p_after || s_before || p_before);
        let right = !s_before && (!p_before || s_after || p_after);
        (left, right, p_before, p_after)
    }

    fn emphasis(&mut self, pos: usize, mark: Mark) -> Option<usize> {
        let end = pos + run(self.text, pos, self.byte(pos));
        let (left, right, p_before, p_after) = self.flanking(pos, end);
        let star = mark == Mark::Asterisk;
        let opens = left && (star || !right || p_before);
        let closes = right && (star || !left || p_after);
        self.delimiter(mark, pos, end, opens, closes)
    }

    fn strikethrough(&mut self, pos: usize) -> Option<usize> {
        if self.byte(pos + 1) != b'~' || self.byte(pos + 2) == b'~' {
            return None;
        }
        let (left, right, ..) = self.flanking(pos, pos + 2);
        self.delimiter(Mark::Strike, pos, pos + 2, left, right)
    }

    fn link_end(&mut self, pos: usize) -> Option<usize> {
        let (i, open) = self
            .parts
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(i, part)| Some((i, *part.mark()?)))
            .find(|(_, open)| matches!(open.mark, Mark::Link | Mark::Image))?;
        let empty = skip_space(self.text, open.to) == pos;
        if !open.opens || (empty && !matches!(self.byte(pos + 1), b'(' | b'[')) {
            self.parts[i] = Part::Gone;
            return None;
        }
        let content = self.resolve(i);
        self.parts.truncate(i);
        let image = open.mark == Mark::Image;
        let end = self.finish_link(content, image, open.from, pos + 1);
        if !image {
            // Links don't nest, so what is still open before this one can't become one.
            for part in &mut self.parts[..i] {
                if let Part::Mark(mark) = part
                    && mark.mark == Mark::Link
                {
                    mark.opens = false;
                }
            }
        }
        Some(end)
    }

    fn finish_link(
        &mut self,
        content: Vec<Node>,
        image: bool,
        start: usize,
        close: usize,
    ) -> usize {
        let open = start + if image { 2 } else { 1 };
        let mut nodes = vec![self.node(Kind::LinkMark, start, open)];
        nodes.extend(content);
        nodes.push(self.node(Kind::LinkMark, close - 1, close));
        let mut end = close;
        let (text, offset) = (self.text, self.offset);
        match self.byte(close) {
            b'(' => {
                let mut pos = skip_space(text, close + 1);
                let mut name = None;
                let dest = url(text, pos, offset).node();
                if let Some(dest) = &dest {
                    let after = dest.to - offset;
                    pos = skip_space(text, after);
                    if pos != after {
                        name = title(text, pos, offset);
                        if let Some(name) = &name {
                            pos = skip_space(text, name.to - offset);
                        }
                    }
                }
                if self.byte(pos) == b')' {
                    nodes.push(self.node(Kind::LinkMark, close, close + 1));
                    end = pos + 1;
                    nodes.extend(dest);
                    nodes.extend(name);
                    nodes.push(self.node(Kind::LinkMark, pos, end));
                }
            }
            b'[' => {
                if let Some(found) = label(text, close, offset, false).node() {
                    end = found.to - offset;
                    nodes.push(found);
                }
            }
            _ => {}
        }
        let kind = if image { Kind::Image } else { Kind::Link };
        self.push(kind, start, end, nodes);
        end
    }

    /// Pairs the delimiters from part `from` on, and takes the nodes there.
    fn resolve(&mut self, from: usize) -> Vec<Node> {
        let mut i = from;
        while i < self.parts.len() {
            let Some(&close) = self.parts[i]
                .mark()
                .filter(|m| m.closes && !matches!(m.mark, Mark::Link | Mark::Image))
            else {
                i += 1;
                continue;
            };
            let emphasis = close.mark != Mark::Strike;
            // Runs that could both open and close only pair when their lengths fit.
            let fits = |open: &Delimiter| {
                !(emphasis
                    && (close.opens || open.closes)
                    && (open.size + close.size).is_multiple_of(3)
                    && (!open.size.is_multiple_of(3) || !close.size.is_multiple_of(3)))
            };
            let opener = (from..i).rev().find_map(|j| {
                let open = *self.parts[j].mark()?;
                (open.opens && open.mark == close.mark && fits(&open)).then_some((j, open))
            });
            let Some((j, open)) = opener else {
                i += 1;
                continue;
            };
            let (mut start, mut end) = (open.from, close.to);
            let (mut kind, mut mark) = (Kind::Strikethrough, Kind::StrikethroughMark);
            if emphasis {
                let size = 2.min(open.to - open.from).min(close.to - close.from);
                start = open.to - size;
                end = close.from + size;
                mark = Kind::EmphasisMark;
                kind = if size == 1 {
                    Kind::Emphasis
                } else {
                    Kind::StrongEmphasis
                };
            }
            let mut content = vec![self.node(mark, start, open.to)];
            for part in &mut self.parts[j + 1..i] {
                if let Part::Node(node) = std::mem::replace(part, Part::Gone) {
                    content.push(node);
                }
            }
            content.push(self.node(mark, close.from, end));
            let mut node = self.node(kind, start, end);
            node.fill(content);
            self.parts[j] = if emphasis && open.from != start {
                Part::Mark(Delimiter { to: start, ..open })
            } else {
                Part::Gone
            };
            self.parts[i] = Part::Node(node);
            if emphasis && close.to != end {
                let rest = Part::Mark(Delimiter { from: end, ..close });
                self.parts.insert(i + 1, rest);
            }
            i += 1;
        }
        self.parts[from..]
            .iter_mut()
            .filter_map(|part| match std::mem::replace(part, Part::Gone) {
                Part::Node(node) => Some(node),
                _ => None,
            })
            .collect()
    }

    // Links GitHub finds in plain text.

    fn autolink(&mut self, pos: usize) -> Option<usize> {
        if pos > 0 && is_word(self.byte(pos - 1)) {
            return None;
        }
        let text = self.text;
        let rest = &text[pos..];
        let web = ["www.", "http://", "https://"]
            .into_iter()
            .find(|start| rest.starts_with(start));
        let end = if let Some(start) = web {
            let end = url_end(text, pos + start.len())?;
            let inside = self
                .parts
                .iter()
                .filter_map(Part::mark)
                .any(|m| matches!(m.mark, Mark::Link | Mark::Image));
            if inside {
                pos + balanced(&text[pos..end])
            } else {
                end
            }
        } else {
            let name = rest
                .bytes()
                .take_while(|b| is_word(*b) || matches!(b, b'.' | b'+' | b'-'))
                .count();
            if (1..=100).contains(&name) && byte(rest, name) == b'@' {
                email_end(text, pos)?
            } else if rest.starts_with("mailto:") {
                email_end(text, pos + 7)?
            } else if rest.starts_with("xmpp:") {
                let end = email_end(text, pos + 5)?;
                let resource = regex!(r"^/[a-zA-Z0-9@.]+").find(&text[end..]);
                end + resource.map_or(0, |found| found.len())
            } else {
                return None;
            }
        };
        self.push(Kind::URL, pos, end, Vec::new())
    }

    // Obsidian's wikilinks and highlights.

    /// The first `]` or line break from `pos` on.
    fn bracket_stop(&mut self, pos: usize) -> usize {
        if let Some((from, stop)) = self.bracket
            && (from..=stop).contains(&pos)
        {
            return stop;
        }
        let rest = self.text.as_bytes().get(pos..).unwrap_or_default();
        let stop = rest
            .iter()
            .position(|b| matches!(b, b']' | b'\n' | b'\r'))
            .map_or(self.text.len(), |i| pos + i);
        self.bracket = Some((pos, stop));
        stop
    }

    fn wiki(&mut self, kind: Kind, from: usize, open: usize) -> Option<usize> {
        if self.byte(open - 2) != b'[' || self.byte(open - 1) != b'[' {
            return None;
        }
        let stop = self.bracket_stop(open);
        if stop == open || self.byte(stop) != b']' || self.byte(stop + 1) != b']' {
            return None;
        }
        let name = &self.text[open..stop];
        if name.trim_start_matches(is_space).is_empty()
            || name.trim_start_matches(is_space).starts_with('|')
        {
            return None;
        }
        let end = stop + 2;
        let mut nodes = vec![self.node(Kind::WikiMark, from, open)];
        let bar = name.find('|').map_or(stop, |i| open + i);
        nodes.extend(self.trimmed(Kind::WikiTarget, open, bar));
        if bar < stop {
            nodes.push(self.node(Kind::WikiMark, bar, bar + 1));
            let alias_end = self.text[bar + 1..stop]
                .find('|')
                .map_or(stop, |i| bar + 1 + i);
            nodes.extend(self.trimmed(Kind::WikiAlias, bar + 1, alias_end));
        }
        nodes.push(self.node(Kind::WikiMark, stop, end));
        self.push(kind, from, end, nodes)
    }

    fn trimmed(&self, kind: Kind, from: usize, to: usize) -> Option<Node> {
        let text = &self.text[from..to];
        let start = text.len() - text.trim_start_matches(is_space).len();
        let end = text.trim_end_matches(is_space).len();
        (start < end).then(|| self.node(kind, from + start, from + end))
    }

    fn highlighted(&mut self, pos: usize) -> Option<usize> {
        if self.byte(pos + 1) != b'=' {
            return None;
        }
        let first = self.after(pos + 2).filter(|c| !is_space(*c))?;
        // The mark can't close right after the first character, unless that takes two UTF-16 units.
        let from = pos + 2 + first.len_utf8() - (first.len_utf16() - 1);
        let close = match self.highlight {
            Some((start, _, Some(at))) if start <= from && at > from => Some(at),
            Some((start, to, None)) if start <= from && from <= to => None,
            _ => {
                let bytes = self.text.as_bytes();
                let mut at = from;
                let mut found = None;
                while at < bytes.len() && !matches!(bytes[at], b'\n' | b'\r') {
                    if at > from
                        && bytes[at] == b'='
                        && self.byte(at + 1) == b'='
                        && !self.before(at).is_some_and(is_space)
                    {
                        found = Some(at);
                        break;
                    }
                    at += 1;
                }
                self.highlight = Some((from, at, found));
                found
            }
        };
        let end = match close {
            Some(at) => at + 2,
            None if self.byte(from) == b'=' && self.byte(from + 1) == b'=' => from + 2,
            None => return None,
        };
        let marks = vec![
            self.node(Kind::HighlightMark, pos, pos + 2),
            self.node(Kind::HighlightMark, end - 2, end),
        ];
        self.push(Kind::Highlight, pos, end, marks)
    }

    fn hashtag(&mut self, pos: usize) -> Option<usize> {
        if self
            .before(pos)
            .is_some_and(|c| !is_space(c) && !matches!(c, '(' | '[' | '{'))
        {
            return None;
        }
        let name = regex!(r"^[\p{L}\p{N}_-]+(?:/[\p{L}\p{N}_-]+)*").find(&self.text[pos + 1..])?;
        if !regex!(r"[\p{L}_]").is_match(name.as_str()) {
            return None;
        }
        let end = pos + 1 + name.len();
        self.push(Kind::Hashtag, pos, end, Vec::new())
    }

    // Formulas.

    fn math(&mut self, pos: usize) -> Option<usize> {
        let mark = if self.byte(pos + 1) == b'$' { 2 } else { 1 };
        let end = if mark == 2 {
            self.display_end(pos)
        } else {
            self.dollar_end(pos)
        }?;
        if end > self.open_syntax_end(pos) {
            return None;
        }
        let formula = &self.text[pos + mark..end - mark];
        if longer(formula, FORMULA_LIMIT) {
            return Some(end);
        }
        let kind = if formula.contains('\n') {
            Kind::InlineMathLines
        } else {
            Kind::InlineMath
        };
        let marks = vec![
            self.node(Kind::MathMark, pos, pos + mark),
            self.node(Kind::MathMark, end - mark, end),
        ];
        self.push(kind, pos, end, marks)
    }

    fn dollar_end(&mut self, pos: usize) -> Option<usize> {
        if pos + 1 >= self.text.len() || matches!(self.byte(pos + 1), b'$' | b' ' | b'\t') {
            return None;
        }
        let from = pos + 2;
        let found = match self.dollar {
            Some((start, at)) if start <= from && at.is_none_or(|at| at >= from) => at,
            _ => {
                let bytes = self.text.as_bytes();
                let found = (from..bytes.len()).find(|&at| bytes[at] == b'$' && self.closes(at));
                self.dollar = Some((from, found));
                found
            }
        }?;
        (!longer(&self.text[pos..found], PAIR_LIMIT)).then_some(found + 1)
    }

    fn closes(&self, at: usize) -> bool {
        let bytes = self.text.as_bytes();
        if self.byte(at + 1).is_ascii_digit() {
            return false;
        }
        if matches!(bytes[at - 1], b' ' | b'\t')
            && self.line_starts.binary_search(&(at + self.offset)).is_err()
        {
            return false;
        }
        let slashes = bytes[..at]
            .iter()
            .rev()
            .take_while(|b| **b == b'\\')
            .count();
        slashes.is_multiple_of(2)
    }

    fn display_end(&self, pos: usize) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let mut at = pos + 2;
        while at + 2 <= bytes.len() {
            match bytes[at] {
                b'\\' => at += 1,
                b'$' if bytes[at + 1] == b'$' => {
                    let near = !longer(&self.text[pos + 2..at], PAIR_LIMIT);
                    return near.then_some(at + 2);
                }
                _ => {}
            }
            at += 1;
        }
        None
    }

    /// Where the emphasis or link that a formula at `pos` is in would close. Those come first.
    fn open_syntax_end(&mut self, pos: usize) -> usize {
        let mut open: Vec<(u8, usize)> = Vec::new();
        let mut link = false;
        for part in &self.parts {
            let Some(part) = part.mark() else { continue };
            if matches!(part.mark, Mark::Link | Mark::Image) {
                link |= part.opens;
                continue;
            }
            let char = self.text.as_bytes()[part.from];
            let at = open.iter().position(|(c, _)| *c == char);
            let count = at.map_or(0, |i| open[i].1);
            let next = if part.closes && count > 0 {
                count - 1
            } else if part.opens {
                count + 1
            } else {
                count
            };
            match at {
                Some(i) => open[i].1 = next,
                None => open.push((char, next)),
            }
        }
        let mut end = self.text.len();
        for (char, count) in open {
            if count > 0
                && let Some(close) = self.run_close(char, pos)
            {
                end = end.min(close);
            }
        }
        if link && let Some(close) = self.bracket_close(pos) {
            end = end.min(close);
        }
        end
    }

    /// The next run of `char` from `from` on that can close.
    fn run_close(&mut self, char: u8, from: usize) -> Option<usize> {
        if let Some(&(start, at)) = self.runs.get(&char)
            && start <= from
            && at.is_none_or(|at| at >= from)
        {
            return at;
        }
        let mut found = None;
        let mut at = from;
        while at < self.text.len() {
            let b = self.byte(at);
            if b == b'\\' {
                at += 1;
            } else if b == char {
                let end = at + run(self.text, at, char);
                if char != b'~' || end - at == 2 {
                    let (left, right, _, p_after) = self.flanking(at, end);
                    if right && (char != b'_' || !left || p_after) {
                        found = Some(at);
                        break;
                    }
                }
                at = end - 1;
            }
            at += 1;
        }
        self.runs.insert(char, (from, found));
        found
    }

    /// The `]` that ends the brackets around `from`.
    fn bracket_close(&mut self, from: usize) -> Option<usize> {
        let text = self.text;
        let brackets = self.brackets.get_or_insert_with(|| {
            let bytes = text.as_bytes();
            let mut depth = vec![0i32; bytes.len()];
            let mut closes = vec![false; bytes.len()];
            let (mut at, mut level) = (0, 0);
            while at < bytes.len() {
                depth[at] = level;
                match bytes[at] {
                    b'\\' if at + 1 < bytes.len() => {
                        at += 1;
                        depth[at] = level;
                    }
                    b'[' => level += 1,
                    b']' => {
                        closes[at] = true;
                        level -= 1;
                    }
                    _ => {}
                }
                at += 1;
            }
            let mut next: HashMap<i32, usize> = HashMap::new();
            let mut out = vec![None; bytes.len()];
            for at in (0..bytes.len()).rev() {
                if closes[at] {
                    next.insert(depth[at], at);
                }
                out[at] = next.get(&depth[at]).copied();
            }
            out
        });
        brackets.get(from).copied().flatten()
    }
}

/// The length of `name;`, `#1;` or `#x1f;`.
fn entity(rest: &[u8]) -> Option<usize> {
    let name = match rest {
        [b'#', b'x' | b'X', hex @ ..] => {
            2 + counted(hex.iter().take_while(|b| b.is_ascii_hexdigit()).count())?
        }
        [b'#', digits @ ..] => {
            1 + counted(digits.iter().take_while(|b| b.is_ascii_digit()).count())?
        }
        _ => counted(rest.iter().take_while(|b| is_word(**b)).count())?,
    };
    (rest.get(name) == Some(&b';')).then_some(name + 1)
}

fn counted(count: usize) -> Option<usize> {
    (count > 0).then_some(count)
}

fn url_end(text: &str, from: usize) -> Option<usize> {
    let found = regex!(r"^[a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)+(?::[0-9]+)?(?:/[^\s\x{feff}<]*)?")
        .find(&text[from..])?;
    let domain = regex!(r"[a-zA-Z0-9_-]+\.[a-zA-Z0-9_-]+(?:$|[/:])").find(found.as_str())?;
    if domain.as_str().contains('_') {
        return None;
    }
    let mut end = from + found.len();
    while end > from {
        let url = &text[from..end];
        let closing = |b: u8| url.bytes().filter(|x| *x == b).count();
        match text.as_bytes()[end - 1] {
            b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' => end -= 1,
            b')' if closing(b')') > closing(b'(') => end -= 1,
            b';' => {
                // Unlike entities in text, hexadecimal ones count only in lowercase here.
                let entity = regex!(r"&(?:#[0-9]+|#x[a-f0-9]+|[a-zA-Z0-9_]+);$").find(url);
                let Some(at) = entity.map(|found| found.start()) else {
                    break;
                };
                end = from + at;
            }
            _ => break,
        }
    }
    Some(end)
}

fn email_end(text: &str, from: usize) -> Option<usize> {
    let found = regex!(r"^[a-zA-Z0-9_.+-]+@[a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_.-]+)+")
        .find(text.get(from..)?)?;
    let end = from + found.len();
    match text.as_bytes()[end - 1] {
        b'_' | b'-' => None,
        b'.' => Some(end - 1),
        _ => Some(end),
    }
}

/// How much of `text` comes before a bracket without its pair.
fn balanced(text: &str) -> usize {
    let mut at = 0;
    while at < text.len() {
        match text.as_bytes()[at] {
            b']' => break,
            b'[' => match text[at..].find(']') {
                Some(len) => at += len + 1,
                None => break,
            },
            _ => at += 1,
        }
    }
    at
}
