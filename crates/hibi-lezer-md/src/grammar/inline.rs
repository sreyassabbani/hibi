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

/// The last search for something ahead. Its answer also holds for every position between where
/// it started and what it found.
#[derive(Clone, Copy, Default)]
struct Next(Option<(usize, Option<usize>)>);

impl Next {
    fn get(&mut self, from: usize, find: impl FnOnce() -> Option<usize>) -> Option<usize> {
        if let Some((start, at)) = self.0
            && start <= from
            && at.is_none_or(|at| at >= from)
        {
            return at;
        }
        let found = find();
        self.0 = Some((from, found));
        found
    }
}

/// What is remembered so that no rule reads the rest of a paragraph over and over.
#[derive(Default)]
struct Ahead {
    bracket: Next,
    /// `>`, `-->`, `?>` and `]]>`.
    angle: Next,
    comment: Next,
    instruction: Next,
    cdata: Next,
    /// A `$` that can close a formula.
    dollar: Next,
    /// `]`, wherever it is.
    square: Next,
    /// Where an autolink in angle brackets and a plain web address have to stop.
    tag_stop: Next,
    url_stop: Next,
    /// What ends a link title: `)`, `'` or `"`.
    titles: [Next; 3],
    /// A run of `_`, `*` or `~` that can close.
    runs: [Next; 3],
    /// Where the last run of backticks of each length starts.
    ticks: Option<HashMap<usize, usize>>,
    /// Each bracket, and the `]` that ends the brackets around the text up to it.
    brackets: Option<Vec<(usize, Option<usize>)>>,
    /// The UTF-16 length of the text before each byte.
    units: Option<Vec<usize>>,
    /// How far link destinations have been read, and then where each one would end.
    destinations: usize,
    destination_ends: Option<Vec<usize>>,
    /// The end of the last web address whose domain was refused.
    refused_host: (usize, usize),
}

#[derive(Default)]
struct Inline<'a> {
    text: &'a str,
    /// Where `text` starts in the document. Positions below are within `text`.
    offset: usize,
    /// Where lines inside a list item start, which may follow the space before a closing `$`.
    line_starts: &'a [usize],
    parts: Vec<Part>,
    /// The `[` and `![` in `parts`, and whether each is an image.
    links: Vec<(usize, bool)>,
    images: usize,
    /// Links before this part can't become one, since links don't nest.
    dead_links: usize,
    /// For each `_`, `*` and `~` in `parts`, how many of each are open after it.
    open_marks: Vec<(usize, [usize; 3])>,
    ahead: Ahead,
    /// Where the last search for a closing `==` started and ended, and what it found.
    highlight: Option<(usize, usize, Option<usize>)>,
}

/// Reads the inline markup of `text`, which starts at `offset` in the document.
pub fn parse(text: &str, offset: usize, line_starts: &[usize]) -> Vec<Node> {
    let mut cx = Inline {
        text,
        offset,
        line_starts,
        ..Inline::default()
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
    let end = title_end(byte(text, start))?;
    let close = unescaped(text, start + 1, end)?;
    let (from, to) = (start + offset, close + 1 + offset);
    Some(Node::new(Kind::LinkTitle, from, to))
}

/// What ends a title that starts with `open`.
pub fn title_end(open: u8) -> Option<u8> {
    match open {
        b'(' => Some(b')'),
        quote @ (b'\'' | b'"') => Some(quote),
        _ => None,
    }
}

/// The first `end` from `from` on that no backslash escapes. `from` must not be escaped itself.
pub fn unescaped(text: &str, from: usize, end: u8) -> Option<usize> {
    let mut escaped = false;
    for (pos, &b) in text.as_bytes().iter().enumerate().skip(from) {
        if escaped {
            escaped = false;
        } else if b == end {
            return Some(pos);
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

    /// The first `needle` from `from` on.
    fn find(text: &str, next: &mut Next, from: usize, needle: &str) -> Option<usize> {
        next.get(from, || Some(from + text.get(from..)?.find(needle)?))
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
                if self.byte(end) == b'\n' && end >= pos + 2 {
                    self.push(Kind::HardBreak, pos, end + 1, Vec::new())
                } else {
                    // No later space of this run can break the line either.
                    Some(end)
                }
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
            b if is_word(b) || matches!(b, b'.' | b'+' | b'-') => {
                self.autolink(pos).or_else(|| {
                    // Nothing starts at a letter or digit that follows another.
                    let rest = &self.text.as_bytes()[pos..];
                    let word = rest
                        .iter()
                        .take_while(|b| b.is_ascii_alphanumeric())
                        .count();
                    (word > 1).then_some(pos + word)
                })
            }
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
        let index = self.parts.len();
        if matches!(mark, Mark::Link | Mark::Image) {
            self.links.push((index, mark == Mark::Image));
            self.images += usize::from(mark == Mark::Image);
        } else {
            let mut open = self.open_marks.last().map_or([0; 3], |last| last.1);
            let count = &mut open[mark as usize];
            if closes && *count > 0 {
                *count -= 1;
            } else if opens {
                *count += 1;
            }
            self.open_marks.push((index, open));
        }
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
        if let Some(last) = &self.ahead.ticks
            && last.get(&size).is_none_or(|&last| last <= pos)
        {
            return None;
        }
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
        // Nothing closes this one. Note which lengths could close the ones after it.
        let text = self.text;
        self.ahead.ticks.get_or_insert_with(|| {
            let mut last = HashMap::new();
            let mut at = 0;
            while at < text.len() {
                let ticks = run(text, at, b'`');
                if ticks > 0 {
                    last.insert(ticks, at);
                }
                at += ticks.max(1);
            }
            last
        });
        None
    }

    fn html(&mut self, pos: usize) -> Option<usize> {
        let text = self.text;
        let after = &text[pos + 1..];
        if after.is_empty() {
            return None;
        }
        // Neither kind of address has a space, so it ends at the first `>` or not at all.
        let stop = self.ahead.tag_stop.get(pos + 1, || {
            after
                .find(|c| is_space(c) || c == '\u{85}' || c == '>')
                .map(|i| pos + 1 + i)
        });
        // A domain part is at most 63 characters and can't end with a hyphen.
        let url = regex!(
            r"^(?:[a-zA-Z][-a-zA-Z0-9_+.]+:[^\s\x{feff}>]+|[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*)>"
        );
        if stop.is_some_and(|at| self.byte(at) == b'>')
            && let Some(found) = url.find(after)
        {
            let end = pos + 1 + found.len();
            let parts = vec![
                self.node(Kind::LinkMark, pos, pos + 1),
                self.node(Kind::URL, pos + 1, end - 1),
                self.node(Kind::LinkMark, end - 1, end),
            ];
            return self.push(Kind::Autolink, pos, end, parts);
        }
        if let Some(rest) = after.strip_prefix("!--") {
            let start = pos + 4;
            let end = if rest.starts_with('>') {
                Some(start + 1)
            } else if rest.starts_with("->") {
                Some(start + 2)
            } else {
                Self::find(text, &mut self.ahead.comment, start, "-->").map(|at| at + 3)
            };
            return self.push(Kind::Comment, pos, end?, Vec::new());
        }
        if after.starts_with('?') {
            let at = Self::find(text, &mut self.ahead.instruction, pos + 2, "?>")?;
            return self.push(Kind::ProcessingInstruction, pos, at + 2, Vec::new());
        }
        if let [b'!', b'A'..=b'Z', ..] = after.as_bytes() {
            let at = Self::find(text, &mut self.ahead.angle, pos + 3, ">")?;
            return self.push(Kind::HTMLTag, pos, at + 1, Vec::new());
        }
        if after.starts_with("![CDATA[") {
            let at = Self::find(text, &mut self.ahead.cdata, pos + 9, "]]>")?;
            return self.push(Kind::HTMLTag, pos, at + 3, Vec::new());
        }
        let tag = regex!(
            r#"^(?:/[a-zA-Z][a-zA-Z0-9_-]*[\s\x{feff}]*>|[a-zA-Z][a-zA-Z0-9_-]*(?:[\s\x{feff}]+[a-zA-Z:_][a-zA-Z0-9_\-.:]*(?:[\s\x{feff}]*=[\s\x{feff}]*(?:[^\s\x{feff}"'=<>`]+|'[^']*'|"[^"]*"))?)*[\s\x{feff}]*/?>)"#
        );
        let len = tag.find(after)?.len();
        self.push(Kind::HTMLTag, pos, pos + 1 + len, Vec::new())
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
        let &(i, image) = self.links.last()?;
        let open = *self.parts[i].mark()?;
        let opens = image || i >= self.dead_links;
        let empty = skip_space(self.text, open.to) == pos;
        self.links.pop();
        self.images -= usize::from(image);
        if !opens || (empty && !matches!(self.byte(pos + 1), b'(' | b'[')) {
            self.parts[i] = Part::Gone;
            return None;
        }
        let content = self.resolve(i);
        while self.open_marks.last().is_some_and(|mark| mark.0 >= i) {
            self.open_marks.pop();
        }
        let end = self.finish_link(content, image, open.from, pos + 1);
        // Links don't nest, so what is still open before a link can't become one.
        self.dead_links = if image { self.dead_links.min(i) } else { i };
        Some(end)
    }

    /// Where the link destination at `pos` is, without reading the same text again and again.
    fn destination(&mut self, pos: usize) -> Option<Node> {
        let (text, offset) = (self.text, self.offset);
        if byte(text, pos) == b'<' {
            return url(text, pos, offset).node();
        }
        if self.ahead.destinations <= text.len() {
            let found = url(text, pos, offset).node();
            self.ahead.destinations += found.as_ref().map_or(0, |node| node.to - node.from);
            return found;
        }
        // Unclosed parentheses make destinations overlap, so work out every end at once.
        let ends = self
            .ahead
            .destination_ends
            .get_or_insert_with(|| destination_ends(text));
        let end = ends[pos.min(text.len())];
        (end > pos).then(|| Node::new(Kind::URL, pos + offset, end + offset))
    }

    /// The link title at `pos`, if it is one.
    fn link_title(&mut self, pos: usize) -> Option<Node> {
        let end = title_end(self.byte(pos))?;
        let slot = match end {
            b')' => 0,
            b'\'' => 1,
            _ => 2,
        };
        let text = self.text;
        let close = self.ahead.titles[slot].get(pos + 1, || unescaped(text, pos + 1, end))?;
        Some(self.node(Kind::LinkTitle, pos, close + 1))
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
                let dest = self.destination(pos);
                if let Some(dest) = &dest {
                    let after = dest.to - offset;
                    pos = skip_space(text, after);
                    if pos != after {
                        name = self.link_title(pos);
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
        let input = self.parts.split_off(from);
        let mut out: Vec<Part> = Vec::with_capacity(input.len());
        // Where in `out` the runs that can still open are: by mark, by length modulo three and
        // by whether they can close too, which is all that decides whether a pair fits.
        let mut openers: [Vec<usize>; 18] = Default::default();
        for part in input {
            let mut close = match part {
                Part::Mark(mark) if !matches!(mark.mark, Mark::Link | Mark::Image) => mark,
                part => {
                    out.push(part);
                    continue;
                }
            };
            let mark = close.mark as usize * 6;
            let slot = mark + close.size % 3 * 2 + usize::from(close.closes);
            let emphasis = close.mark != Mark::Strike;
            // Runs that could both open and close only pair when their lengths fit.
            let fits = |close: &Delimiter, open: &Delimiter| {
                !(emphasis
                    && (close.opens || open.closes)
                    && (open.size + close.size).is_multiple_of(3)
                    && (!open.size.is_multiple_of(3) || !close.size.is_multiple_of(3)))
            };
            loop {
                let opener = close
                    .closes
                    .then(|| {
                        openers[mark..mark + 6]
                            .iter()
                            .filter_map(|stack| {
                                let &j = stack.last()?;
                                let open = *out[j].mark()?;
                                fits(&close, &open).then_some((j, open))
                            })
                            .max_by_key(|&(j, _)| j)
                    })
                    .flatten();
                let Some((j, open)) = opener else {
                    if close.opens {
                        openers[slot].push(out.len());
                    }
                    out.push(Part::Mark(close));
                    break;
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
                content.extend(out.drain(j + 1..).filter_map(|part| match part {
                    Part::Node(node) => Some(node),
                    _ => None,
                }));
                content.push(self.node(mark, close.from, end));
                let mut node = self.node(kind, start, end);
                node.fill(content);
                // What is left of the opening run stays.
                if emphasis && open.from != start {
                    out[j] = Part::Mark(Delimiter { to: start, ..open });
                } else {
                    out.pop();
                }
                for stack in &mut openers {
                    while stack.last().is_some_and(|&at| at >= out.len()) {
                        stack.pop();
                    }
                }
                out.push(Part::Node(node));
                if !(emphasis && close.to != end) {
                    break;
                }
                close = Delimiter { from: end, ..close };
            }
        }
        out.into_iter()
            .filter_map(|part| match part {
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
            self.url_end(pos, pos + start.len())?
        } else {
            // No name is longer than 100.
            let name = rest
                .bytes()
                .take(101)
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

    /// Where the web address at `pos` ends, with its domain at `from`.
    fn url_end(&mut self, pos: usize, from: usize) -> Option<usize> {
        let text = self.text;
        // A domain inside a refused one, after one of its dots, ends the same way.
        let (start, refused) = self.ahead.refused_host;
        if start < from && from < refused && self.byte(from - 1) == b'.' {
            return None;
        }
        let host = regex!(r"^[a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)+").find(&text[from..])?;
        // No underscore in the last two parts.
        if host.as_str().rsplit('.').take(2).any(|p| p.contains('_')) {
            self.ahead.refused_host = (from, from + host.len());
            return None;
        }
        let mut end = from + host.len();
        if self.byte(end) == b':' {
            let port = &text.as_bytes()[end + 1..];
            let digits = port.iter().take_while(|b| b.is_ascii_digit()).count();
            if digits > 0 {
                end += 1 + digits;
            }
        }
        let path = self.byte(end) == b'/';
        if path {
            let after = end + 1;
            end = self
                .ahead
                .url_stop
                .get(after, || {
                    let stops = |c| is_space(c) || c == '<';
                    text[after..]
                        .find(|c| stops(c) || c == '\u{85}')
                        .map(|i| after + i)
                })
                .unwrap_or(text.len());
        }
        // Inside a link, the address also stops before a bracket without its pair.
        if !self.links.is_empty() && path {
            let mut at = pos;
            while at < end {
                match self.byte(at) {
                    b']' => return Some(at),
                    b'[' => match Self::find(text, &mut self.ahead.square, at + 1, "]") {
                        Some(close) if close < end => at = close + 1,
                        _ => return Some(at),
                    },
                    _ => at += 1,
                }
            }
        }
        Some(trim_url(text, from, end))
    }

    // Obsidian's wikilinks and highlights.

    /// The first `]` or line break from `pos` on.
    fn bracket_stop(&mut self, pos: usize) -> usize {
        let text = self.text;
        let found = self.ahead.bracket.get(pos, || {
            let rest = text.as_bytes().get(pos..).unwrap_or_default();
            let stop = rest.iter().position(|b| matches!(b, b']' | b'\n' | b'\r'));
            stop.map(|i| pos + i)
        });
        found.unwrap_or(text.len())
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
        let mut dollar = self.ahead.dollar;
        let found = dollar.get(from, || {
            let bytes = self.text.as_bytes();
            (from..bytes.len()).find(|&at| bytes[at] == b'$' && self.closes(at))
        });
        self.ahead.dollar = dollar;
        let found = found?;
        (!self.too_far(pos, found, PAIR_LIMIT)).then_some(found + 1)
    }

    /// `longer` for a stretch of the text that many openers may measure.
    fn too_far(&mut self, from: usize, to: usize, limit: usize) -> bool {
        if to - from <= limit {
            return false;
        }
        // A UTF-16 unit is at most three bytes.
        if to - from > 3 * limit {
            return true;
        }
        let text = self.text;
        let units = self.ahead.units.get_or_insert_with(|| {
            let mut total = 0;
            std::iter::once(0)
                .chain(text.bytes().map(|b| {
                    total += usize::from(b & 0xc0 != 0x80) + usize::from(b >= 0xf0);
                    total
                }))
                .collect()
        });
        units[to] - units[from] > limit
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
        let open = self.open_marks.last().map_or([0; 3], |last| last.1);
        let link = self.images > 0
            || self
                .links
                .last()
                .is_some_and(|&(i, _)| i >= self.dead_links);
        let mut end = self.text.len();
        for (slot, char) in b"_*~".iter().copied().enumerate() {
            if open[slot] > 0
                && let Some(close) = self.run_close(slot, char, pos)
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
    fn run_close(&mut self, slot: usize, char: u8, from: usize) -> Option<usize> {
        let mut runs = self.ahead.runs[slot];
        let found = runs.get(from, || {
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
                            return Some(at);
                        }
                    }
                    at = end - 1;
                }
                at += 1;
            }
            None
        });
        self.ahead.runs[slot] = runs;
        found
    }

    /// The `]` that ends the brackets around `from`.
    fn bracket_close(&mut self, from: usize) -> Option<usize> {
        let text = self.text;
        let brackets = self.ahead.brackets.get_or_insert_with(|| {
            let bytes = text.as_bytes();
            let mut found = Vec::new();
            let (mut at, mut escaped) = (0, false);
            while at < bytes.len() {
                if !escaped && matches!(bytes[at], b'[' | b']') {
                    found.push((at, None));
                }
                escaped = !escaped && bytes[at] == b'\\';
                at += 1;
            }
            // From the end, so that a pair of brackets hides what is between them.
            let mut closes = Vec::new();
            for (at, close) in found.iter_mut().rev() {
                if bytes[*at] == b']' {
                    closes.push(*at);
                } else {
                    closes.pop();
                }
                *close = closes.last().copied();
            }
            found
        });
        let next = brackets.partition_point(|&(at, _)| at < from);
        brackets.get(next)?.1
    }
}

/// For each position, where a link destination starting there ends.
fn destination_ends(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut ends = vec![len; len + 1];
    for at in (0..len).rev() {
        ends[at] = match bytes[at] {
            b if space(b) => at,
            b')' => at,
            b'\\' if at + 1 == len => len,
            b'\\' if space(bytes[at + 1]) => at + 1,
            b'\\' => ends[at + 2],
            b'(' => {
                let close = ends[at + 1];
                if bytes.get(close) == Some(&b')') {
                    ends[close + 1]
                } else {
                    close
                }
            }
            _ => ends[at + 1],
        };
    }
    ends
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

/// Leaves out the punctuation after a web address whose domain is at `from`.
fn trim_url(text: &str, from: usize, mut end: usize) -> usize {
    // How many `)` there are beyond the `(`, counted once one is at the end.
    let mut unopened = None;
    while end > from {
        match text.as_bytes()[end - 1] {
            b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' => end -= 1,
            b')' => {
                // Nothing else cut from the end has a parenthesis.
                let extra = unopened.get_or_insert_with(|| {
                    let parens = text.as_bytes()[from..end].iter();
                    parens.fold(0isize, |extra, b| match b {
                        b')' => extra + 1,
                        b'(' => extra - 1,
                        _ => extra,
                    })
                });
                if *extra <= 0 {
                    break;
                }
                *extra -= 1;
                end -= 1;
            }
            b';' => match entity_start(&text.as_bytes()[from..end - 1]) {
                Some(at) => end = from + at,
                None => break,
            },
            _ => break,
        }
    }
    end
}

/// Where the entity that `url` ends with starts, given the address without its `;`. Unlike
/// entities in text, hexadecimal ones count only in lowercase here.
fn entity_start(url: &[u8]) -> Option<usize> {
    let name = url.iter().rev().take_while(|b| is_word(**b)).count();
    let at = url.len().checked_sub(name + 1)?;
    let name = &url[at + 1..];
    match url[at] {
        b'&' => (!name.is_empty()).then_some(at),
        b'#' => {
            let number = match name {
                [b'x', hex @ ..] => {
                    !hex.is_empty() && hex.iter().all(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9'))
                }
                _ => !name.is_empty() && name.iter().all(u8::is_ascii_digit),
            };
            let at = at.checked_sub(1)?;
            (number && url[at] == b'&').then_some(at)
        }
        _ => None,
    }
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
