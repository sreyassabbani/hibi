//! Hibi's Markdown grammar: a port of `@lezer/markdown` with its GitHub extensions, and of the
//! wikilink, highlight, math and tag rules the Electron app adds to it. `tests/oracle.rs` checks
//! it against the JavaScript it came from, so keep the order of rules and their odd corners.

#![allow(clippy::regex_creation_in_loops, clippy::upper_case_acronyms)]

macro_rules! regex {
    ($pattern:expr) => {{
        static REGEX: std::sync::OnceLock<::regex::Regex> = std::sync::OnceLock::new();
        REGEX.get_or_init(|| ::regex::Regex::new($pattern).expect("a valid pattern"))
    }};
}

mod block;
mod inline;
mod math;

pub use block::parse;

macro_rules! kinds {
    ($($name:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Kind { $($name),* }

        impl Kind {
            pub fn name(self) -> &'static str {
                match self { $(Self::$name => stringify!($name)),* }
            }
        }
    };
}

kinds! {
    Document, CodeBlock, FencedCode, Blockquote, HorizontalRule, BulletList, OrderedList, ListItem,
    ATXHeading1, ATXHeading2, ATXHeading3, ATXHeading4, ATXHeading5, ATXHeading6,
    SetextHeading1, SetextHeading2, HTMLBlock, LinkReference, Paragraph, CommentBlock,
    ProcessingInstructionBlock, Escape, Entity, HardBreak, Emphasis, StrongEmphasis, Link, Image,
    InlineCode, HTMLTag, Comment, ProcessingInstruction, Autolink, HeaderMark, QuoteMark, ListMark,
    LinkMark, EmphasisMark, CodeMark, CodeText, CodeInfo, LinkTitle, LinkLabel, URL,
    Table, TableHeader, TableRow, TableCell, TableDelimiter, Task, TaskMarker,
    Strikethrough, StrikethroughMark,
    WikiLink, WikiEmbed, WikiMark, WikiTarget, WikiAlias, Highlight, HighlightMark,
    InlineMath, InlineMathLines, MathMark, BlockMath, MathText, Hashtag,
}

/// A node, with byte positions in the document.
#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    pub from: usize,
    pub to: usize,
    pub children: Vec<Node>,
    /// How many levels of nodes are inside.
    height: usize,
}

/// Nodes are walked recursively, so nothing nests deeper than this.
const DEEPEST: usize = 500;

impl Node {
    fn new(kind: Kind, from: usize, to: usize) -> Self {
        Self::flat(kind, from, to)
    }

    fn with(kind: Kind, from: usize, to: usize, children: Vec<Node>) -> Self {
        let mut node = Self::flat(kind, from, to);
        node.fill(children);
        node
    }

    fn flat(kind: Kind, from: usize, to: usize) -> Self {
        Self {
            kind,
            from,
            to,
            children: Vec::new(),
            height: 0,
        }
    }

    /// Sets what is inside the node, without anything too deep.
    fn fill(&mut self, mut children: Vec<Node>) {
        let mut height = 0;
        for child in &mut children {
            if child.height >= DEEPEST {
                child.children.clear();
                child.height = 0;
            }
            height = height.max(child.height + 1);
        }
        self.children = children;
        self.height = height;
    }
}

/// Puts the marks of surrounding blocks, such as `>`, among a leaf's nodes.
fn inject_marks(mut nodes: Vec<Node>, marks: Vec<Node>) -> Vec<Node> {
    if nodes.is_empty() {
        return marks;
    }
    let mut i = 0;
    for mark in marks {
        while i < nodes.len() && nodes[i].to < mark.to {
            i += 1;
        }
        if i < nodes.len() && nodes[i].from < mark.from {
            // Wikilink text is opaque. A link never spans lines, so this is a formality.
            if !matches!(nodes[i].kind, Kind::WikiTarget | Kind::WikiAlias) {
                let children = std::mem::take(&mut nodes[i].children);
                nodes[i].fill(inject_marks(children, vec![mark]));
            }
        } else {
            nodes.insert(i, mark);
            i += 1;
        }
    }
    nodes
}

fn space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// The byte at `at`, or 0 past the end. No rule looks for NUL.
fn byte(text: &str, at: usize) -> u8 {
    text.as_bytes().get(at).copied().unwrap_or(0)
}

fn skip_space(text: &str, from: usize) -> usize {
    let rest = text.as_bytes().get(from..).unwrap_or_default();
    from + rest.iter().take_while(|b| space(**b)).count()
}

fn skip_space_back(text: &str, mut at: usize, to: usize) -> usize {
    while at > to && space(text.as_bytes()[at - 1]) {
        at -= 1;
    }
    at
}

/// How many bytes equal to `b` start at `from`.
fn run(text: &str, from: usize, b: u8) -> usize {
    let rest = text.as_bytes().get(from..).unwrap_or_default();
    rest.iter().take_while(|x| **x == b).count()
}

/// JavaScript's `\s`.
fn is_space(c: char) -> bool {
    matches!(c, '\u{feff}') || (c.is_whitespace() && c != '\u{85}')
}

/// JavaScript's `\w`.
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// A symbol or punctuation. Characters outside the basic plane don't count, because the rules
/// were written for UTF-16 and only ever saw half of one.
fn is_punctuation(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_punctuation();
    }
    c.len_utf16() == 1 && regex!(r"^[\p{S}\p{P}]$").is_match(c.encode_utf8(&mut [0; 4]))
}

/// Whether `text` is longer than `limit` UTF-16 units, which the rules' limits count.
fn longer(text: &str, limit: usize) -> bool {
    text.len() > limit && text.encode_utf16().count() > limit
}
