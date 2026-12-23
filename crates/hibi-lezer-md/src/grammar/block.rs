//! Blocks: one line at a time, with a stack of the quotes and lists around it.

use super::inline::{self, Found};
use super::math::Math;
use super::{DEEPEST, Kind, Node, byte, inject_marks, run, skip_space, skip_space_back, space};

/// The line being read.
#[derive(Default)]
pub(super) struct Line<'a> {
    pub text: &'a str,
    /// The column and position where the innermost block around the line starts its content.
    pub base_indent: usize,
    pub base: usize,
    /// How many of the surrounding blocks the line continues.
    pub depth: usize,
    /// Marks of surrounding blocks on this line.
    pub markers: Vec<Node>,
    /// The first character after the base that isn't a space, and its column.
    pub pos: usize,
    pub indent: usize,
}

impl<'a> Line<'a> {
    fn reset(&mut self, text: &'a str) {
        *self = Self {
            text,
            ..Self::default()
        };
        self.forward_inner();
        self.depth = 1;
    }

    fn forward(&mut self) {
        if self.base > self.pos {
            self.forward_inner();
        }
    }

    fn forward_inner(&mut self) {
        let pos = skip_space(self.text, self.base);
        self.indent = self.column(pos, self.pos, self.indent);
        self.pos = pos;
    }

    /// The first byte of the content, or 0 for a blank line.
    pub fn next(&self) -> u8 {
        byte(self.text, self.pos)
    }

    fn blank(&self) -> bool {
        self.pos == self.text.len()
    }

    /// The column at `to`, from position `from` at column `indent`.
    fn column(&self, to: usize, from: usize, indent: usize) -> usize {
        let bytes = self.text.as_bytes();
        (from..to).fold(indent, |column, i| {
            column + if bytes[i] == b'\t' { 4 - column % 4 } else { 1 }
        })
    }

    fn find_column(&self, goal: usize) -> usize {
        let mut column = 0;
        let bytes = self.text.as_bytes();
        let mut i = 0;
        while i < bytes.len() && column < goal {
            column += if bytes[i] == b'\t' { 4 - column % 4 } else { 1 };
            i += 1;
        }
        i
    }

    fn move_base(&mut self, to: usize) {
        self.base = to;
        self.base_indent = self.column(to, self.pos, self.indent);
    }

    fn move_base_column(&mut self, column: usize) {
        self.base_indent = column;
        self.base = self.find_column(column);
    }

    /// Adds the line's content to `out`, with spaces for the marks before it.
    fn scrub(&self, out: &mut String) {
        if self.base_indent == 0 {
            out.push_str(self.text);
        } else {
            out.extend(std::iter::repeat_n(' ', self.base));
            out.push_str(&self.text[self.base..]);
        }
    }
}

/// A block that holds others.
pub(super) struct Container {
    pub kind: Kind,
    /// A list item's content column, or a list's marker.
    pub value: usize,
    pub from: usize,
    end: usize,
    children: Vec<Node>,
    blank_first_line: bool,
}

impl Container {
    fn finish(self) -> Node {
        let last = self.children.last().map_or(0, |child| child.to);
        Node::with(self.kind, self.from, self.end.max(last), self.children)
    }
}

/// A paragraph that may turn out to be something else.
struct Leaf {
    start: usize,
    content: String,
    marks: Vec<Node>,
}

enum LeafParser {
    Reference(Reference),
    /// The table's rows, once its second line shows that it is one.
    Table(Option<Option<Vec<Node>>>),
    Setext,
    Task,
}

pub(super) struct Context<'a> {
    pub src: &'a str,
    pub line: Line<'a>,
    pub line_start: usize,
    line_end: usize,
    at_end: bool,
    pub stack: Vec<Container>,
    pub math: Math,
}

/// Parses a whole document.
pub fn parse(src: &str) -> Node {
    let mut cx = Context {
        src,
        line: Line::default(),
        line_start: 0,
        line_end: 0,
        at_end: false,
        stack: vec![Container {
            kind: Kind::Document,
            value: 0,
            from: 0,
            end: 0,
            children: Vec::new(),
            blank_first_line: false,
        }],
        math: Math::default(),
    };
    cx.read_line();
    while cx.advance() {}
    while cx.stack.len() > 1 {
        cx.finish_container();
    }
    let mut document = cx.stack.pop().expect("the document");
    document.end = cx.line_start;
    document.finish()
}

impl<'a> Context<'a> {
    pub fn kind(&self) -> Kind {
        self.stack.last().expect("the document").kind
    }

    fn line_at(&self, start: usize) -> &'a str {
        let rest = self.src.get(start..).unwrap_or_default();
        rest.find('\n').map_or(rest, |end| &rest[..end])
    }

    /// Takes the line at `line_start`, past the marks of the blocks it continues.
    fn read_line(&mut self) {
        let text = self.line_at(self.line_start);
        self.line_end = self.line_start + text.len();
        self.line.reset(text);
        while self.line.depth < self.stack.len() {
            let marks = self.line.markers.len();
            let goes_on = self.continues(self.line.depth);
            self.line.forward();
            if !goes_on {
                if self.line.markers.len() > marks {
                    let end = self.line.markers.last().expect("a mark").to;
                    self.stack[self.line.depth].end = end;
                }
                break;
            }
            self.line.depth += 1;
        }
    }

    /// Moves to the next line. Returns whether there is one.
    pub fn next_line(&mut self) -> bool {
        let more = self.line_end < self.src.len();
        self.line_start = self.line_end + usize::from(more);
        self.at_end = !more;
        self.read_line();
        more
    }

    pub fn previous_line_end(&self) -> usize {
        if self.at_end {
            self.line_start
        } else {
            self.line_start - 1
        }
    }

    /// Whether the line goes on with the block at `depth`, whose marks it then skips.
    fn continues(&mut self, depth: usize) -> bool {
        let last = depth == self.stack.len() - 1;
        let line = &mut self.line;
        match self.stack[depth].kind {
            Kind::Blockquote => {
                if line.next() != b'>' {
                    return false;
                }
                let at = self.line_start + line.pos;
                line.markers.push(Node::new(Kind::QuoteMark, at, at + 1));
                let skip = if space(byte(line.text, line.pos + 1)) {
                    2
                } else {
                    1
                };
                line.move_base(line.pos + skip);
                self.stack[depth].end = self.line_start + line.text.len();
                true
            }
            Kind::ListItem => {
                let item = &self.stack[depth];
                let ends = if line.blank() {
                    item.blank_first_line && item.children.len() == 1
                } else {
                    line.indent < line.base_indent + item.value
                };
                if ends {
                    return false;
                }
                line.move_base_column(line.base_indent + item.value);
                true
            }
            kind @ (Kind::BulletList | Kind::OrderedList) => {
                if line.blank()
                    || (!last && line.indent >= self.stack[depth + 1].value + line.base_indent)
                {
                    return true;
                }
                if line.indent >= line.base_indent + 4 {
                    return false;
                }
                let marker = self.stack[depth].value;
                let size = if kind == Kind::OrderedList {
                    self.ordered_marker(false)
                } else {
                    self.bullet_marker(false).filter(|_| !self.is_rule(false))
                };
                size.is_some_and(|size| {
                    byte(self.line.text, self.line.pos + size - 1) as usize == marker
                })
            }
            _ => true,
        }
    }

    fn open(&mut self, kind: Kind, start: usize, value: usize) {
        self.stack.push(Container {
            kind,
            value,
            from: self.line_start + start,
            end: self.line_start + self.line.text.len(),
            children: Vec::new(),
            blank_first_line: false,
        });
    }

    fn finish_container(&mut self) {
        let node = self.stack.pop().expect("a container").finish();
        self.add(node);
    }

    pub fn add(&mut self, node: Node) {
        let top = self.stack.last_mut().expect("the document");
        top.children.push(node);
    }

    fn inline(&self, text: &str, offset: usize) -> Vec<Node> {
        inline::parse(text, offset, &self.math.line_starts)
    }

    /// Reads one block, or the start of one that holds others. Returns whether there is more.
    fn advance(&mut self) -> bool {
        self.keep_formula_in_item();
        loop {
            let mut markers = std::mem::take(&mut self.line.markers)
                .into_iter()
                .peekable();
            loop {
                let closing = self.line.depth < self.stack.len();
                let end = self.stack.last().expect("the document").end;
                while let Some(mark) = markers.next_if(|mark| !closing || mark.from < end) {
                    self.add(mark);
                }
                if !closing {
                    break;
                }
                self.finish_container();
            }
            if !self.line.blank() {
                break;
            }
            if !self.next_line() {
                return false;
            }
        }
        loop {
            if self.indented_code() || self.block_math() || self.fenced_code() {
                return true;
            }
            if self.blockquote() || {
                if self.rule() {
                    return true;
                }
                self.list()
            } {
                self.line.forward();
                continue;
            }
            if self.atx_heading() || self.html_block() {
                return true;
            }
            break;
        }
        if self.line.blank() {
            return self.next_line();
        }
        self.leaf();
        true
    }

    fn leaf(&mut self) {
        let mut leaf = Leaf {
            start: self.line_start + self.line.pos,
            content: self.line.text[self.line.pos..].to_owned(),
            marks: Vec::new(),
        };
        let mut parsers = Vec::new();
        if leaf.content.starts_with('[') {
            parsers.push(LeafParser::Reference(Reference::new(&leaf)));
        }
        let mut table = has_pipe(&leaf.content, 0);
        if table {
            parsers.push(LeafParser::Table(None));
        }
        parsers.push(LeafParser::Setext);
        if let [b'[', b' ' | b'x' | b'X', b']', b' ' | b'\t', ..] = leaf.content.as_bytes()
            && self.kind() == Kind::ListItem
        {
            parsers.push(LeafParser::Task);
        }
        // A paragraph can be a table from its start only.
        table = !table;
        while self.next_line() {
            if self.line.blank()
                || (self.line.indent < self.line.base_indent + 4 && self.ends_leaf(table))
            {
                break;
            }
            for parser in &mut parsers {
                if self.leaf_line(parser, &mut leaf) {
                    return;
                }
            }
            leaf.content.push('\n');
            self.line.scrub(&mut leaf.content);
            leaf.marks.extend(self.line.markers.iter().cloned());
        }
        for parser in parsers {
            if let Some(node) = self.finish_leaf(parser, &leaf) {
                self.add_leaf(node, leaf.marks);
                return;
            }
        }
        let nodes = self.inline(&leaf.content, leaf.start);
        let end = leaf.start + leaf.content.len();
        self.add_leaf(
            Node::with(Kind::Paragraph, leaf.start, end, nodes),
            leaf.marks,
        );
    }

    fn add_leaf(&mut self, mut node: Node, marks: Vec<Node>) {
        let children = std::mem::take(&mut node.children);
        node.fill(inject_marks(children, marks));
        self.add(node);
    }

    /// Whether the line starts a block that can interrupt a paragraph.
    fn ends_leaf(&mut self, table: bool) -> bool {
        self.atx_size().is_some()
            || fence(&self.line).is_some()
            || self.line.next() == b'>'
            || self.bullet_marker(true).is_some()
            || self.ordered_marker(true).is_some()
            || self.is_rule(true)
            || self.html_style(true).is_some()
            || (table && self.table_starts())
            || self.formula_ends_leaf()
    }

    /// Offers a paragraph's next line to `parser`. Returns whether that finished the block.
    fn leaf_line(&mut self, parser: &mut LeafParser, leaf: &mut Leaf) -> bool {
        match parser {
            LeafParser::Reference(reference) => {
                if reference.stage.is_none() {
                    return false;
                }
                // The line is added for a look, and taken off again for the paragraph to add.
                let len = leaf.content.len();
                leaf.content.push('\n');
                self.line.scrub(&mut leaf.content);
                let end = reference
                    .advance(&leaf.content)
                    .filter(|end| *end < leaf.content.len());
                leaf.content.truncate(len);
                let Some(end) = end else {
                    return false;
                };
                let node = reference.node(end);
                self.add_leaf(node, std::mem::take(&mut leaf.marks));
                true
            }
            LeafParser::Table(rows) => {
                let start = self.line_start;
                let (text, pos) = (self.line.text, self.line.pos);
                match rows {
                    None => {
                        *rows = Some(None);
                        if matches!(self.line.next(), b'-' | b':' | b'|')
                            && is_delimiter_row(&text[pos..])
                        {
                            let (count, cells) = self.row(&leaf.content, 0, leaf.start);
                            if count == cell_count(&text[pos..], 0) {
                                let header_end = leaf.start + leaf.content.len();
                                let header =
                                    Node::with(Kind::TableHeader, leaf.start, header_end, cells);
                                let (from, to) = (start + pos, start + text.len());
                                let delimiter = Node::new(Kind::TableDelimiter, from, to);
                                *rows = Some(Some(vec![header, delimiter]));
                            }
                        }
                    }
                    Some(Some(rows)) => {
                        let (_, cells) = self.row(text, pos, start);
                        let (from, to) = (start + pos, start + text.len());
                        rows.push(Node::with(Kind::TableRow, from, to, cells));
                    }
                    Some(None) => {}
                }
                false
            }
            LeafParser::Setext => {
                if self.line.depth < self.stack.len() {
                    return false;
                }
                let Some(end) = setext_underline(&self.line) else {
                    return false;
                };
                let kind = if self.line.next() == b'=' {
                    Kind::SetextHeading1
                } else {
                    Kind::SetextHeading2
                };
                let (from, to) = (self.line_start + self.line.pos, self.line_start + end);
                self.next_line();
                let mut nodes = self.inline(&leaf.content, leaf.start);
                nodes.push(Node::new(Kind::HeaderMark, from, to));
                let node = Node::with(kind, leaf.start, self.previous_line_end(), nodes);
                self.add_leaf(node, std::mem::take(&mut leaf.marks));
                true
            }
            LeafParser::Task => false,
        }
    }

    /// The block `parser` makes of a finished paragraph, if it does.
    fn finish_leaf(&self, parser: LeafParser, leaf: &Leaf) -> Option<Node> {
        let end = leaf.start + leaf.content.len();
        match parser {
            LeafParser::Reference(reference) => (matches!(reference.stage, Some(2 | 3))
                && skip_space(&leaf.content, reference.pos) == leaf.content.len())
            .then(|| reference.node(leaf.content.len())),
            LeafParser::Table(Some(Some(rows))) => {
                Some(Node::with(Kind::Table, leaf.start, end, rows))
            }
            LeafParser::Task => {
                let mut nodes = vec![Node::new(Kind::TaskMarker, leaf.start, leaf.start + 3)];
                nodes.extend(self.inline(&leaf.content[3..], leaf.start + 3));
                Some(Node::with(Kind::Task, leaf.start, end, nodes))
            }
            LeafParser::Table(_) | LeafParser::Setext => None,
        }
    }

    // Blocks, in the order they are tried.

    fn indented_code(&mut self) -> bool {
        let base = self.line.base_indent + 4;
        if self.line.indent < base {
            return false;
        }
        let from = self.line_start + self.line.find_column(base);
        let mut to = self.line_start + self.line.text.len();
        let mut nodes = Vec::new();
        let mut pending: Vec<Node> = Vec::new();
        add_code(&mut nodes, from, to);
        while self.next_line() && self.line.depth >= self.stack.len() {
            let start = self.line_start;
            if self.line.blank() {
                add_code(&mut pending, start - 1, start);
                pending.extend(self.line.markers.iter().cloned());
            } else if self.line.indent < base {
                break;
            } else {
                for node in pending.drain(..) {
                    if node.kind == Kind::CodeText {
                        add_code(&mut nodes, node.from, node.to);
                    } else {
                        nodes.push(node);
                    }
                }
                add_code(&mut nodes, start - 1, start);
                nodes.extend(self.line.markers.iter().cloned());
                to = start + self.line.text.len();
                let code = start + self.line.find_column(self.line.base_indent + 4);
                if code < to {
                    add_code(&mut nodes, code, to);
                }
            }
        }
        pending.retain(|node| node.kind != Kind::CodeText);
        if !pending.is_empty() {
            pending.append(&mut self.line.markers);
            self.line.markers = pending;
        }
        self.add(Node::with(Kind::CodeBlock, from, to, nodes));
        true
    }

    fn fenced_code(&mut self) -> bool {
        let Some(fence_end) = fence(&self.line) else {
            return false;
        };
        let start = self.line_start;
        let (pos, text, char) = (self.line.pos, self.line.text, self.line.next());
        let (from, len) = (start + pos, fence_end - pos);
        let info = skip_space(text, fence_end);
        let info_end = skip_space_back(text, text.len(), info);
        let mut nodes = vec![Node::new(Kind::CodeMark, from, from + len)];
        if info < info_end {
            nodes.push(Node::new(Kind::CodeInfo, start + info, start + info_end));
        }
        let (mut first, mut empty, mut has_line) = (true, true, false);
        while self.next_line() && self.line.depth >= self.stack.len() {
            let start = self.line_start;
            let line = &self.line;
            let mut i = line.pos;
            if line.indent - line.base_indent.min(line.indent) < 4 {
                i += run(line.text, i, char);
            }
            let closes = i - line.pos >= len && skip_space(line.text, i) == line.text.len();
            let (pos, base, end) = (line.pos, line.base, line.text.len());
            let markers = line.markers.iter().cloned();
            if closes {
                nodes.extend(markers);
                if empty && has_line {
                    add_code(&mut nodes, start - 1, start);
                }
                nodes.push(Node::new(Kind::CodeMark, start + pos, start + i));
                self.next_line();
                break;
            }
            has_line = true;
            if !first {
                add_code(&mut nodes, start - 1, start);
                empty = false;
            }
            nodes.extend(markers);
            if base < end {
                add_code(&mut nodes, start + base, start + end);
                empty = false;
            }
            first = false;
        }
        let to = self.previous_line_end();
        self.add(Node::with(Kind::FencedCode, from, to, nodes));
        true
    }

    fn blockquote(&mut self) -> bool {
        if self.line.next() != b'>' || self.stack.len() > DEEPEST {
            return false;
        }
        let pos = self.line.pos;
        let size = if byte(self.line.text, pos + 1) == b' ' {
            2
        } else {
            1
        };
        self.open(Kind::Blockquote, pos, 0);
        let at = self.line_start + pos;
        self.add(Node::new(Kind::QuoteMark, at, at + 1));
        self.line.move_base(pos + size);
        true
    }

    fn is_rule(&self, breaking: bool) -> bool {
        let line = &self.line;
        let char = line.next();
        if !matches!(char, b'*' | b'-' | b'_') {
            return false;
        }
        let rest = &line.text.as_bytes()[line.pos..];
        if !rest.iter().all(|b| *b == char || space(*b)) {
            return false;
        }
        if breaking
            && char == b'-'
            && line.depth == self.stack.len()
            && setext_underline(line).is_some()
        {
            return false;
        }
        rest.iter().filter(|b| **b == char).count() >= 3
    }

    fn rule(&mut self) -> bool {
        if !self.is_rule(false) {
            return false;
        }
        let from = self.line_start + self.line.pos;
        self.next_line();
        let to = self.previous_line_end();
        self.add(Node::new(Kind::HorizontalRule, from, to));
        true
    }

    fn within(&self, kind: Kind) -> bool {
        self.stack.iter().any(|block| block.kind == kind)
    }

    fn bullet_marker(&self, breaking: bool) -> Option<usize> {
        let line = &self.line;
        let end = line.text.len();
        (matches!(line.next(), b'-' | b'+' | b'*')
            && (line.pos + 1 == end || space(byte(line.text, line.pos + 1)))
            && (!breaking
                || self.within(Kind::BulletList)
                || skip_space(line.text, line.pos + 2) < end))
            .then_some(1)
    }

    fn ordered_marker(&self, breaking: bool) -> Option<usize> {
        let line = &self.line;
        let rest = &line.text.as_bytes()[line.pos..];
        let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if !(1..=9).contains(&digits) || !matches!(rest.get(digits), Some(b'.' | b')')) {
            return None;
        }
        if rest.get(digits + 1).is_some_and(|b| !space(*b)) {
            return None;
        }
        if breaking
            && !self.within(Kind::OrderedList)
            && (skip_space(line.text, line.pos + digits + 1) == line.text.len()
                || digits > 1
                || rest[0] != b'1')
        {
            return None;
        }
        Some(digits + 1)
    }

    fn list(&mut self) -> bool {
        if self.stack.len() > DEEPEST {
            return false;
        }
        let (kind, size) = if let Some(size) = self.bullet_marker(false) {
            (Kind::BulletList, size)
        } else if let Some(size) = self.ordered_marker(false) {
            (Kind::OrderedList, size)
        } else {
            return false;
        };
        let (pos, base, text) = (self.line.pos, self.line.base, self.line.text);
        if self.kind() != kind {
            self.open(kind, base, byte(text, pos + size - 1).into());
        }
        let column = content_column(&self.line, pos + size);
        self.open(Kind::ListItem, base, column - self.line.base_indent);
        let at = self.line_start + pos;
        self.add(Node::new(Kind::ListMark, at, at + size));
        self.line.move_base_column(column);
        // Lezer compares a column with a length here, and differently for each kind of list.
        let blank = if kind == Kind::BulletList {
            column >= text.len()
        } else {
            column == text.len()
        };
        self.stack.last_mut().expect("the item").blank_first_line = blank;
        true
    }

    fn atx_size(&self) -> Option<usize> {
        let (text, pos) = (self.line.text, self.line.pos);
        let size = run(text, pos, b'#');
        ((1..=6).contains(&size) && text.as_bytes().get(pos + size).is_none_or(|b| space(*b)))
            .then_some(size)
    }

    fn atx_heading(&mut self) -> bool {
        let Some(size) = self.atx_size() else {
            return false;
        };
        let (text, off, start) = (self.line.text, self.line.pos, self.line_start);
        let bytes = text.as_bytes();
        let end = skip_space_back(text, text.len(), off);
        let mut after = end;
        while after > off && bytes[after - 1] == b'#' {
            after -= 1;
        }
        if after == end || after == off || !space(bytes[after - 1]) {
            after = text.len();
        }
        let from = start + off;
        let mut nodes = vec![Node::new(Kind::HeaderMark, from, from + size)];
        let body = off + size + 1;
        nodes.extend(self.inline(text.get(body..after).unwrap_or_default(), start + body));
        if after < text.len() {
            nodes.push(Node::new(Kind::HeaderMark, start + after, start + end));
        }
        let kind = [
            Kind::ATXHeading1,
            Kind::ATXHeading2,
            Kind::ATXHeading3,
            Kind::ATXHeading4,
            Kind::ATXHeading5,
            Kind::ATXHeading6,
        ][size - 1];
        self.next_line();
        self.add(Node::with(kind, from, start + text.len(), nodes));
        true
    }

    fn html_style(&self, breaking: bool) -> Option<Html> {
        if self.line.next() != b'<' {
            return None;
        }
        let rest = &self.line.text[self.line.pos..];
        if regex!(r"^<(?i:script|pre|style|textarea)(?:[\s\x{feff}]|>|$)").is_match(rest) {
            Some(Html::Raw)
        } else if rest.starts_with("<!--") {
            Some(Html::Comment)
        } else if rest.starts_with("<?") {
            Some(Html::Instruction)
        } else if rest.starts_with("<!") && byte(rest, 2).is_ascii_uppercase() {
            Some(Html::Declaration)
        } else if rest.starts_with("<![CDATA[") {
            Some(Html::Cdata)
        } else if regex!(
            r"^</?(?i:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h1|h2|h3|h4|h5|h6|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|nav|noframes|ol|optgroup|option|p|param|section|source|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?:[\s\x{feff}]|/?>|$)"
        )
        .is_match(rest)
            || (!breaking
                && regex!(
                    r#"^(?:</[a-zA-Z][a-zA-Z0-9_-]*[\s\x{feff}]*>|<[a-zA-Z][a-zA-Z0-9_-]*(?:[\s\x{feff}]+[a-zA-Z:_][a-zA-Z0-9_\-.]*(?:[\s\x{feff}]*=[\s\x{feff}]*(?:[^\s\x{feff}"'=<>`]+|'[^']*'|"[^"]*"))?)*[\s\x{feff}]*>)[\s\x{feff}]*$"#
                )
                .is_match(rest))
        {
            Some(Html::Block)
        } else {
            None
        }
    }

    fn html_block(&mut self) -> bool {
        let Some(style) = self.html_style(false) else {
            return false;
        };
        let from = self.line_start + self.line.pos;
        let mut nodes = Vec::new();
        let mut trailing = style != Html::Block;
        while !style.ends(self.line.text) && self.next_line() {
            if self.line.depth < self.stack.len() {
                trailing = false;
                break;
            }
            nodes.extend(self.line.markers.iter().cloned());
        }
        if trailing {
            self.next_line();
        }
        let kind = match style {
            Html::Comment => Kind::CommentBlock,
            Html::Instruction => Kind::ProcessingInstructionBlock,
            _ => Kind::HTMLBlock,
        };
        let to = self.previous_line_end();
        self.add(Node::with(kind, from, to, nodes));
        true
    }

    // Tables.

    fn table_starts(&self) -> bool {
        let (text, base) = (self.line.text, self.line.base);
        if !has_pipe(text, base) {
            return false;
        }
        let next = self.line_at(self.line_end + 1);
        // The next line's own quote marks aren't read yet, so it is cut at the same character.
        let mut units = 0;
        let start = next.char_indices().find(|(_, c)| {
            units += c.len_utf16();
            units > base
        });
        is_delimiter_row(next)
            && cell_count(text, base) == cell_count(next, start.map_or(next.len(), |(i, _)| i))
    }

    /// The cells of a row and their nodes.
    fn row(&self, text: &str, start: usize, offset: usize) -> (usize, Vec<Node>) {
        let mut nodes = Vec::new();
        let count = cells(text, start, |cell| match cell {
            Cell::Text(from, to) => {
                let inner = self.inline(&text[from..to], offset + from);
                nodes.push(Node::with(
                    Kind::TableCell,
                    offset + from,
                    offset + to,
                    inner,
                ));
            }
            Cell::Bar(at) => {
                nodes.push(Node::new(
                    Kind::TableDelimiter,
                    offset + at,
                    offset + at + 1,
                ));
            }
        });
        (count, nodes)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Html {
    Raw,
    Comment,
    Instruction,
    Declaration,
    Cdata,
    Block,
}

impl Html {
    fn ends(self, line: &str) -> bool {
        match self {
            Self::Raw => regex!(r"</(?i:script|pre|style|textarea)>").is_match(line),
            Self::Comment => line.contains("-->"),
            Self::Instruction => line.contains("?>"),
            Self::Declaration => line.contains('>'),
            Self::Cdata => line.contains("]]>"),
            Self::Block => line.bytes().all(|b| matches!(b, b' ' | b'\t')),
        }
    }
}

/// Adds code text, joined to what comes right before it.
fn add_code(nodes: &mut Vec<Node>, from: usize, to: usize) {
    match nodes.last_mut() {
        Some(last) if last.to == from && last.kind == Kind::CodeText => last.to = to,
        _ => nodes.push(Node::new(Kind::CodeText, from, to)),
    }
}

/// Where the marks of a line that opens a code fence end.
fn fence(line: &Line) -> Option<usize> {
    let char = line.next();
    if !matches!(char, b'`' | b'~') {
        return None;
    }
    let end = line.pos + run(line.text, line.pos, char);
    (end >= line.pos + 3 && (char == b'~' || !line.text[end..].contains('`'))).then_some(end)
}

fn setext_underline(line: &Line) -> Option<usize> {
    let char = line.next();
    if !matches!(char, b'-' | b'=') || line.indent >= line.base_indent + 4 {
        return None;
    }
    let end = line.pos + run(line.text, line.pos, char);
    (skip_space(line.text, end) == line.text.len()).then_some(end)
}

/// The column where an item's content starts, after a marker that ends at `pos`.
fn content_column(line: &Line, pos: usize) -> usize {
    let after = line.column(pos, line.pos, line.indent);
    let text = skip_space(line.text, pos);
    let column = line.column(text, pos, after);
    if column >= after + 5 || text == line.text.len() {
        after + 1
    } else {
        column
    }
}

fn has_pipe(text: &str, start: usize) -> bool {
    let bytes = text.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'|' => return true,
            b'\\' => i += 2,
            _ => i += 1,
        }
    }
    false
}

fn is_delimiter_row(line: &str) -> bool {
    regex!(
        r"^[>\s\x{feff}]*\|?(?:[\s\x{feff}]*:?-+:?[\s\x{feff}]*\|)+(?:[\s\x{feff}]*:?-+:?[\s\x{feff}]*)?$"
    )
    .is_match(line)
}

enum Cell {
    Text(usize, usize),
    Bar(usize),
}

fn cell_count(text: &str, start: usize) -> usize {
    cells(text, start, |_| {})
}

fn cells(text: &str, start: usize, mut found: impl FnMut(Cell)) -> usize {
    let (mut count, mut first, mut escaped) = (0, true, false);
    let mut cell: Option<(usize, usize)> = None;
    for (i, &b) in text.as_bytes().iter().enumerate().skip(start) {
        if b == b'|' && !escaped {
            if !first || cell.is_some() {
                count += 1;
            }
            first = false;
            if let Some((from, to)) = cell.take() {
                found(Cell::Text(from, to));
            }
            found(Cell::Bar(i));
        } else if escaped || !matches!(b, b' ' | b'\t') {
            cell = Some((cell.map_or(i, |(from, _)| from), i + 1));
        }
        escaped = !escaped && b == b'\\';
    }
    if let Some((from, to)) = cell {
        count += 1;
        found(Cell::Text(from, to));
    }
    count
}

/// `[label]: url "title"`, which can take several lines.
struct Reference {
    /// Which part comes next: label, address, title or the end. `None` once it can't be one.
    stage: Option<u8>,
    nodes: Vec<Node>,
    pos: usize,
    start: usize,
    /// How much of the content has nothing that ends the title.
    untitled: usize,
}

impl Reference {
    fn new(leaf: &Leaf) -> Self {
        let mut reference = Self {
            stage: Some(0),
            nodes: Vec::new(),
            pos: 0,
            start: leaf.start,
            untitled: 0,
        };
        reference.advance(&leaf.content);
        reference
    }

    fn node(&self, len: usize) -> Node {
        let end = self.start + len;
        Node::with(Kind::LinkReference, self.start, end, self.nodes.clone())
    }

    fn take(&mut self, found: Found) -> Option<()> {
        match found {
            Found::Yes(node) => {
                self.pos = node.to - self.start;
                self.nodes.push(node);
                self.stage = self.stage.map(|stage| stage + 1);
                Some(())
            }
            Found::No => {
                self.stage = None;
                None
            }
            Found::Open => None,
        }
    }

    /// Whether the title at `start` could end, looking only at what hasn't been looked at.
    fn title_may_end(&mut self, content: &str, start: usize) -> bool {
        let Some(end) = inline::title_end(byte(content, start)) else {
            return false;
        };
        // Each look ends where a line does, so no escape carries over.
        let from = self.untitled.max(start + 1);
        let found = inline::unescaped(content, from, end).is_some();
        if !found {
            self.untitled = content.len();
        }
        found
    }

    /// Reads as far as `content` goes. Returns where the reference ends, if that is known.
    fn advance(&mut self, content: &str) -> Option<usize> {
        loop {
            match self.stage? {
                0 => {
                    self.take(inline::label(content, self.pos, self.start, true))?;
                    if byte(content, self.pos) != b':' {
                        self.stage = None;
                        return None;
                    }
                    let at = self.pos + self.start;
                    self.nodes.push(Node::new(Kind::LinkMark, at, at + 1));
                    self.pos += 1;
                }
                1 => {
                    let at = skip_space(content, self.pos);
                    self.take(inline::url(content, at, self.start))?;
                }
                2 => {
                    let skip = skip_space(content, self.pos);
                    let mut end = 0;
                    let mut closed = false;
                    if skip > self.pos
                        && self.title_may_end(content, skip)
                        && let Some(title) = inline::title(content, skip, self.start)
                    {
                        closed = true;
                        if let Some(title_end) = line_end(content, title.to - self.start)
                            && title_end > 0
                        {
                            self.take(Found::Yes(title));
                            end = title_end;
                        }
                    }
                    if end == 0 {
                        end = line_end(content, self.pos).unwrap_or(0);
                        // A title that closed with more after it, on the address's own line,
                        // stays that way.
                        if end == 0 && closed {
                            self.stage = None;
                        }
                    }
                    return (end > 0 && end < content.len()).then_some(end);
                }
                _ => return line_end(content, self.pos),
            }
        }
    }
}

/// The end of the line at `pos`, if only space is left on it.
fn line_end(text: &str, pos: usize) -> Option<usize> {
    for (i, &b) in text.as_bytes().iter().enumerate().skip(pos) {
        if b == b'\n' {
            return Some(i);
        }
        if !space(b) {
            return None;
        }
    }
    Some(text.len())
}
