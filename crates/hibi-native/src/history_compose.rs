//! The text of a comparison as one page: the newer version's source with what only the older
//! one had put back among it. Both are read block by block from their own parses and aligned;
//! the page is never parsed again, so half a construct that was taken out can't change what is
//! around it. No UI.
//!
//! What holds for any two texts: the page's writing without what was added is the older one's,
//! and without what was removed the newer one's.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use hibi_lezer_md::Span as Node;

use crate::blocks::{BlockTree, is_block};

/// A paragraph pairs with one of the other version when they share this much of their words.
const PAIR: f32 = 0.35;
/// A pair of paragraphs sharing less than this is shown as the old one, then the new one.
const REWRITTEN: f32 = 0.4;
/// Below this many words a pair is always shown word by word.
const REWRITTEN_WORDS: usize = 6;
/// A pair with more separate changes than a quarter of its words, sharing less than this, reads
/// as confetti, so it is shown as rewritten too.
const SCATTERED: f32 = 0.55;
/// Between two changes, this many words or fewer, of this many characters, join them.
const JOIN_WORDS: usize = 2;
const JOIN_CHARS: usize = 8;
/// A word is split only to show its ending: the stem is at least this long, and what differs
/// after it at most [`ENDING`].
const STEM: usize = 3;
const ENDING: usize = 3;
/// Paragraphs of at least this many words that are gone from one place and whole in another
/// have moved.
const MOVED_WORDS: usize = 8;
/// The most cells a table of one comparison has. Past it the two are shown whole.
const CELLS: usize = 4_000_000;

/// One version: its text, its parse, and what the formatted view hides and shows differently.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub text: &'a str,
    pub nodes: &'a [Node],
    pub concealed: &'a [Range<usize>],
    pub replacements: &'a [(Range<usize>, String)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Age {
    Old,
    New,
}

/// A stretch of the page copied from one version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub at: usize,
    pub source: usize,
    pub len: usize,
    pub from: Age,
}

impl Piece {
    /// Where `range` of this piece's version is on the page, as far as the piece holds it.
    pub fn place(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let start = range.start.max(self.source);
        let end = range.end.min(self.source + self.len);
        (start < end).then(|| start - self.source + self.at..end - self.source + self.at)
    }
}

/// One change of the page, which can be put back by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Region {
    /// The bytes of the page it covers.
    pub at: Range<usize>,
    /// The bytes of each version it stands for; empty where that one has nothing here.
    pub old: Range<usize>,
    pub new: Range<usize>,
    /// The writing taken out and put in, for what is read aloud.
    pub removed: String,
    pub added: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Composite {
    pub text: String,
    pub pieces: Vec<Piece>,
    /// Words added and removed inside a paragraph.
    pub added: Vec<Range<usize>>,
    pub removed: Vec<Range<usize>>,
    /// Whole blocks added and removed.
    pub new_blocks: Vec<Range<usize>>,
    pub old_blocks: Vec<Range<usize>>,
    /// Writing that only changed its formatting, and what changed.
    pub formatted: Vec<(Range<usize>, String)>,
    /// Blocks that moved here from elsewhere, as they were.
    pub moved: Vec<Range<usize>>,
    pub regions: Vec<Region>,
    /// Where moved blocks came from, as places among `pieces`, with their old bytes.
    came_from: Vec<(usize, Range<usize>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Text,
    Code,
    /// Drawn whole or not at all: a table, math, front matter, a picture.
    Atom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Form {
    heading: u8,
    quote: u8,
    /// 0 for no list, 1 bulleted, 2 numbered.
    list: u8,
    task: Option<bool>,
}

struct Block {
    /// Its lines, with the blank ones after it.
    range: Range<usize>,
    class: Class,
    kind: &'static str,
    form: Form,
    shown: String,
    tokens: Vec<Token>,
    words: HashMap<u64, u32>,
    count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Word,
    Space,
    Punct,
}

#[derive(Clone, Debug)]
struct Token {
    at: Range<usize>,
    text: String,
    sort: Sort,
    style: u64,
}

const EMPHASIS: u64 = 1;
const STRONG: u64 = 2;
const STRIKE: u64 = 4;
const MARK: u64 = 8;
const CODE: u64 = 16;
const LINK: u64 = 32;
const STYLE_BITS: u64 = 63;

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

fn cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

/// What is read of each byte of a version.
struct Reading<'a> {
    side: Side<'a>,
    hidden: Vec<bool>,
    marker: Vec<bool>,
    style: Vec<u64>,
    shown_as: HashMap<usize, (usize, &'a str)>,
}

impl<'a> Reading<'a> {
    fn new(side: Side<'a>) -> Self {
        let len = side.text.len();
        let mut hidden = vec![false; len];
        for range in side.concealed {
            hidden[range.start.min(len)..range.end.min(len)].fill(true);
        }
        let mut marker = vec![false; len];
        let mut style = vec![0; len];
        for (i, node) in side.nodes.iter().enumerate() {
            let range = node.from.min(len)..node.to.min(len);
            let bit = match node.kind {
                "ListMark" | "QuoteMark" | "TaskMarker" | "HeaderMark" => {
                    marker[range].fill(true);
                    continue;
                }
                "Emphasis" => EMPHASIS,
                "StrongEmphasis" => STRONG,
                "Strikethrough" => STRIKE,
                "Highlight" => MARK,
                "InlineCode" => CODE,
                "Link" | "WikiLink" | "Autolink" => {
                    // A link's address is part of how its words look.
                    let target = side.nodes[i + 1..]
                        .iter()
                        .take_while(|n| n.from < node.to)
                        .find(|n| matches!(n.kind, "URL" | "WikiLinkTarget"))
                        .map_or(&side.text[range.clone()], |n| &side.text[n.from..n.to]);
                    LINK | (hash(target) & !STYLE_BITS)
                }
                _ => continue,
            };
            for value in &mut style[range] {
                *value |= bit;
            }
        }
        let shown_as = side
            .replacements
            .iter()
            .map(|(range, with)| (range.start, (range.end, with.as_str())))
            .collect();
        Self {
            side,
            hidden,
            marker,
            style,
            shown_as,
        }
    }

    /// Every character of `range` the formatted view shows as writing, spaces aside.
    fn shown(&self, range: Range<usize>) -> String {
        let mut out = String::new();
        let mut at = range.start;
        while at < range.end {
            if let Some(&(end, with)) = self.shown_as.get(&at) {
                if !self.marker[at] {
                    out.extend(with.chars().filter(|c| !c.is_whitespace()));
                }
                at = end.max(at + 1);
                continue;
            }
            let Some(c) = self.side.text[at..].chars().next() else {
                break;
            };
            if !self.hidden[at] && !self.marker[at] && !c.is_whitespace() {
                out.push(c);
            }
            at += c.len_utf8();
        }
        out
    }

    /// The writing of `range`: what the formatted view shows of it, without its markers.
    fn tokens(&self, range: Range<usize>) -> Vec<Token> {
        let text = self.side.text;
        let mut out: Vec<Token> = Vec::new();
        let mut at = range.start;
        while at < range.end {
            if let Some(&(end, with)) = self.shown_as.get(&at) {
                if !self.marker[at] && !with.is_empty() {
                    out.push(Token {
                        at: at..end,
                        text: with.to_owned(),
                        sort: Sort::Punct,
                        style: self.style[at],
                    });
                }
                at = end.max(at + 1);
                continue;
            }
            let Some(c) = text[at..].chars().next() else {
                break;
            };
            let next = at + c.len_utf8();
            if self.hidden[at] || self.marker[at] {
                at = next;
                continue;
            }
            let apostrophe = matches!(c, '\'' | '’')
                && out
                    .last()
                    .is_some_and(|t| t.sort == Sort::Word && t.at.end == at)
                && text[next..].chars().next().is_some_and(char::is_alphabetic);
            let sort = if c.is_whitespace() {
                Sort::Space
            } else if c.is_alphanumeric() || apostrophe {
                Sort::Word
            } else {
                Sort::Punct
            };
            let style = self.style[at];
            match out.last_mut() {
                Some(last)
                    if last.sort == sort
                        && sort != Sort::Punct
                        && last.at.end == at
                        && last.style == style
                        && !cjk(c)
                        && !last.text.ends_with(cjk) =>
                {
                    last.at.end = next;
                    last.text.push(c);
                }
                _ => out.push(Token {
                    at: at..next,
                    text: c.to_string(),
                    sort,
                    style,
                }),
            }
            at = next;
        }
        while out.last().is_some_and(|t| t.sort == Sort::Space) {
            out.pop();
        }
        let lead = out.iter().take_while(|t| t.sort == Sort::Space).count();
        out.drain(..lead);
        out
    }

    /// The version cut into blocks that together are all of it.
    fn blocks(&self) -> Vec<Block> {
        let (text, nodes) = (self.side.text, self.side.nodes);
        let tree = BlockTree::new(nodes);
        let mut leaves = Vec::new();
        if !nodes.is_empty() {
            let mut open = vec![0];
            while let Some(i) = open.pop() {
                let container = matches!(
                    nodes[i].kind,
                    "Document" | "BulletList" | "OrderedList" | "Blockquote" | "ListItem"
                );
                let blocks: Vec<usize> = tree.children[i]
                    .iter()
                    .copied()
                    .filter(|&k| is_block(nodes[k].kind) || nodes[k].kind == "Frontmatter")
                    .collect();
                if !container {
                    leaves.push(i);
                } else if blocks.is_empty() {
                    if i != 0 {
                        leaves.push(i);
                    }
                } else {
                    open.extend(blocks.into_iter().rev());
                }
            }
        }
        let mut starts: Vec<(usize, usize)> = Vec::new();
        for i in leaves {
            let start = line_start(text, nodes[i].from);
            if starts.last().is_none_or(|&(last, _)| start > last) {
                starts.push((start, i));
            }
        }
        if let Some(first) = starts.first_mut() {
            first.0 = 0;
        }
        if starts.is_empty() && !text.is_empty() {
            starts.push((0, 0));
        }
        (0..starts.len())
            .map(|n| {
                let (start, node) = starts[n];
                let end = starts.get(n + 1).map_or(text.len(), |next| next.0);
                self.block(&tree, node, start..end)
            })
            .collect()
    }

    fn block(&self, tree: &BlockTree, node: usize, range: Range<usize>) -> Block {
        let nodes = self.side.nodes;
        let kind = nodes.get(node).map_or("Paragraph", |n| n.kind);
        let mut form = Form::default();
        if let Some(level) = crate::preview::heading_level(kind) {
            form.heading = level as u8;
        }
        let mut up = tree.parent.get(node).copied().flatten();
        while let Some(p) = up {
            match nodes[p].kind {
                "Blockquote" => form.quote = form.quote.saturating_add(1),
                "BulletList" if form.list == 0 => form.list = 1,
                "OrderedList" if form.list == 0 => form.list = 2,
                _ => {}
            }
            up = tree.parent[p];
        }
        let within = nodes
            .iter()
            .skip(node)
            .take_while(|n| n.from < range.end)
            .filter(|n| n.from >= range.start);
        let mut atom = matches!(
            kind,
            "Table"
                | "BlockMath"
                | "Frontmatter"
                | "HorizontalRule"
                | "HTMLBlock"
                | "CommentBlock"
                | "ProcessingInstructionBlock"
        );
        for inner in within {
            match inner.kind {
                "InlineMath" | "Image" | "Embed" => atom = true,
                "TaskMarker" => {
                    form.task = Some(self.side.text[inner.from..inner.to].contains(['x', 'X']))
                }
                _ => {}
            }
        }
        let class = if matches!(kind, "FencedCode" | "CodeBlock") {
            Class::Code
        } else if atom {
            Class::Atom
        } else {
            Class::Text
        };
        // What is drawn whole is compared as it is typed.
        let tokens = if class == Class::Atom {
            let body = self.side.text[range.clone()].trim_end();
            (!body.is_empty())
                .then(|| Token {
                    at: range.start..range.start + body.len(),
                    text: body.to_owned(),
                    sort: Sort::Word,
                    style: 0,
                })
                .into_iter()
                .collect()
        } else {
            self.tokens(range.clone())
        };
        let mut words = HashMap::new();
        let mut count = 0;
        for word in tokens.iter().filter(|t| t.sort == Sort::Word) {
            let pieces = if class == Class::Atom {
                word.text.split_whitespace().collect()
            } else {
                vec![word.text.as_str()]
            };
            for piece in pieces {
                *words.entry(hash(piece.to_lowercase())).or_insert(0) += 1;
                count += 1;
            }
        }
        Block {
            shown: self.shown(range.clone()),
            range,
            class,
            kind,
            form,
            tokens,
            words,
            count,
        }
    }
}

/// The writing of a block as one string, for finding it again.
fn writing(block: &Block) -> String {
    let mut out = String::new();
    for token in &block.tokens {
        if token.sort == Sort::Space {
            out.push(' ');
        } else {
            out.push_str(&token.text);
        }
    }
    out
}

/// How much of their words two runs of blocks share, one of them a single block. This is asked
/// for every pair the alignment considers, so it allocates nothing.
fn shared(old: &[Block], new: &[Block]) -> f32 {
    let (one, others) = if old.len() == 1 {
        (&old[0], new)
    } else {
        (&new[0], old)
    };
    let common: u32 = one
        .words
        .iter()
        .map(|(word, &n)| {
            let there: u32 = others.iter().filter_map(|b| b.words.get(word)).sum();
            n.min(there)
        })
        .sum();
    let total: usize = old.iter().chain(new).map(|b| b.count).sum();
    if total == 0 {
        0.0
    } else {
        2.0 * common as f32 / total as f32
    }
}

/// How well a run of old blocks answers to a run of new ones, or `None` when it doesn't.
fn fit(old: &[Block], new: &[Block]) -> Option<f32> {
    let class = old[0].class;
    if old.iter().chain(new).any(|b| b.class != class) {
        return None;
    }
    if old.len() + new.len() > 2 {
        // A paragraph split in two, or two joined.
        if class != Class::Text {
            return None;
        }
        let score = shared(old, new);
        if score < 0.6 {
            return None;
        }
        let alone = old
            .iter()
            .flat_map(|o| new.iter().map(move |n| shared_one(o, n)))
            .fold(0.0, f32::max);
        return (score > alone + 0.15).then_some(score * 1.5);
    }
    let (old, new) = (&old[0], &new[0]);
    if class == Class::Atom && old.kind != new.kind {
        return None;
    }
    let score = shared_one(old, new);
    if score >= PAIR {
        return Some(score);
    }
    // A short heading or item in the same place is the same one, written differently.
    let short = old.count <= 3 && new.count <= 3 && class == Class::Text;
    (short && old.form == new.form && old.form != Form::default()).then_some(0.05)
}

fn shared_one(old: &Block, new: &Block) -> f32 {
    if old.count == 0 && new.count == 0 {
        // Rules, empty items.
        return if old.kind == new.kind { 1.0 } else { 0.0 };
    }
    shared(std::slice::from_ref(old), std::slice::from_ref(new))
}

/// One step of the alignment: blocks of each version that answer to each other, or to nothing.
#[derive(Clone, Debug)]
struct Step {
    old: Range<usize>,
    new: Range<usize>,
}

/// Whether two blocks are typed alike and read alike, which their surroundings can keep the
/// same words from doing.
fn alike(a: &Block, b: &Block, before: &str, after: &str) -> bool {
    before[a.range.clone()].trim_end() == after[b.range.clone()].trim_end() && a.shown == b.shown
}

/// The longest run of pairs, in order, that `same` accepts, among equal-scoring ones the first.
fn common(n: usize, m: usize, same: impl Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    let head = (0..n.min(m)).take_while(|&i| same(i, i)).count();
    let tail = (0..n.min(m) - head)
        .take_while(|&i| same(n - 1 - i, m - 1 - i))
        .count();
    let mut out: Vec<(usize, usize)> = (0..head).map(|i| (i, i)).collect();
    let (a, b) = (n - head - tail, m - head - tail);
    if a > 0 && b > 0 && a.saturating_mul(b) <= CELLS {
        let mut table = vec![0u32; (a + 1) * (b + 1)];
        let at = |i: usize, j: usize| i * (b + 1) + j;
        for i in (0..a).rev() {
            for j in (0..b).rev() {
                table[at(i, j)] = if same(head + i, head + j) {
                    table[at(i + 1, j + 1)] + 1
                } else {
                    table[at(i + 1, j)].max(table[at(i, j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a && j < b {
            if same(head + i, head + j) && table[at(i, j)] == table[at(i + 1, j + 1)] + 1 {
                out.push((head + i, head + j));
                i += 1;
                j += 1;
            } else if table[at(i + 1, j)] >= table[at(i, j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out.extend((0..tail).rev().map(|i| (n - 1 - i, m - 1 - i)));
    out
}

/// Pairs the blocks between two that are the same in both.
fn fill(
    old: &[Block],
    new: &[Block],
    from: (usize, usize),
    to: (usize, usize),
    out: &mut Vec<Step>,
) {
    let (n, m) = (to.0 - from.0, to.1 - from.1);
    if n == 0 || m == 0 || n.saturating_mul(m) > CELLS / 16 {
        out.extend((from.0..to.0).map(|i| Step {
            old: i..i + 1,
            new: from.1..from.1,
        }));
        out.extend((from.1..to.1).map(|j| Step {
            old: to.0..to.0,
            new: j..j + 1,
        }));
        return;
    }
    const MOVES: [(usize, usize); 5] = [(1, 1), (1, 2), (2, 1), (1, 0), (0, 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    let mut best = vec![(0.0f32, 4usize); (n + 1) * (m + 1)];
    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            if i == n && j == m {
                continue;
            }
            let mut found = (f32::MIN, 4);
            for (k, &(a, b)) in MOVES.iter().enumerate() {
                if i + a > n || j + b > m {
                    continue;
                }
                let score = if a > 0 && b > 0 {
                    let o = &old[from.0 + i..from.0 + i + a];
                    let q = &new[from.1 + j..from.1 + j + b];
                    match fit(o, q) {
                        Some(score) => score,
                        None => continue,
                    }
                } else {
                    0.0
                };
                let total = score + best[at(i + a, j + b)].0;
                if total > found.0 {
                    found = (total, k);
                }
            }
            best[at(i, j)] = found;
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        let (a, b) = MOVES[best[at(i, j)].1];
        out.push(Step {
            old: from.0 + i..from.0 + i + a,
            new: from.1 + j..from.1 + j + b,
        });
        i += a;
        j += b;
    }
}

fn align(old: &[Block], new: &[Block], before: &str, after: &str) -> Vec<Step> {
    let same = |i: usize, j: usize| {
        let (a, b) = (&old[i], &new[j]);
        a.class == b.class && alike(a, b, before, after)
    };
    let mut out = Vec::new();
    let mut from = (0, 0);
    for (i, j) in common(old.len(), new.len(), same) {
        fill(old, new, from, (i, j), &mut out);
        out.push(Step {
            old: i..i + 1,
            new: j..j + 1,
        });
        from = (i + 1, j + 1);
    }
    fill(old, new, from, (old.len(), new.len()), &mut out);
    out
}

/// A run of tokens that differs: places among each side's tokens.
#[derive(Clone, Debug, PartialEq)]
struct Change {
    old: Range<usize>,
    new: Range<usize>,
}

fn same_token(a: &Token, b: &Token) -> bool {
    a.sort == b.sort && (a.sort == Sort::Space || a.text == b.text)
}

/// Where two runs of tokens differ, or `None` when they are too long to compare.
fn differences(old: &[Token], new: &[Token]) -> Option<Vec<Change>> {
    let (n, m) = (old.len(), new.len());
    let weight = |t: &Token| match t.sort {
        Sort::Word => 4 * t.text.chars().count() as u32,
        Sort::Punct => 2,
        Sort::Space => 1,
    };
    let same = |i: usize, j: usize| same_token(&old[i], &new[j]);
    let head = (0..n.min(m)).take_while(|&i| same(i, i)).count();
    let tail = (0..n.min(m) - head)
        .take_while(|&i| same(n - 1 - i, m - 1 - i))
        .count();
    let (a, b) = (n - head - tail, m - head - tail);
    if a.saturating_mul(b) > CELLS {
        return None;
    }
    let mut table = vec![0u32; (a + 1) * (b + 1)];
    let at = |i: usize, j: usize| i * (b + 1) + j;
    for i in (0..a).rev() {
        for j in (0..b).rev() {
            let mut best = table[at(i + 1, j)].max(table[at(i, j + 1)]);
            if same(head + i, head + j) {
                best = best.max(table[at(i + 1, j + 1)] + weight(&old[head + i]));
            }
            table[at(i, j)] = best;
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut open: Option<(usize, usize)> = None;
    while i < a || j < b {
        let matched = i < a
            && j < b
            && same(head + i, head + j)
            && table[at(i, j)] == table[at(i + 1, j + 1)] + weight(&old[head + i]);
        if matched {
            if let Some((from_old, from_new)) = open.take() {
                out.push(Change {
                    old: head + from_old..head + i,
                    new: head + from_new..head + j,
                });
            }
            i += 1;
            j += 1;
        } else {
            open.get_or_insert((i, j));
            if j >= b || (i < a && table[at(i + 1, j)] >= table[at(i, j + 1)]) {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    if let Some((from_old, from_new)) = open {
        out.push(Change {
            old: head + from_old..head + a,
            new: head + from_new..head + b,
        });
    }
    Some(out)
}

/// Joins changes that only a few short words or marks keep apart, so a rewritten phrase reads as
/// one old phrase and one new one, and then gives back what both ends of a change share.
fn clean(changes: Vec<Change>, old: &[Token], new: &[Token]) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    for change in changes {
        if let Some(last) = out.last_mut() {
            let between = &old[last.old.end..change.old.start];
            let words = between.iter().filter(|t| t.sort == Sort::Word);
            let (count, chars) =
                words.fold((0, 0), |(n, c), t| (n + 1, c + t.text.chars().count()));
            let paragraph = between.iter().any(|t| t.text.contains("\n\n"));
            // Marks alone don't reach across a word.
            let worded = |c: &Change| {
                old[c.old.clone()]
                    .iter()
                    .chain(&new[c.new.clone()])
                    .any(|t| t.sort == Sort::Word)
            };
            let reaches = count == 0 || (worded(last) && worded(&change));
            let takes = !last.old.is_empty() || !change.old.is_empty();
            let gives = !last.new.is_empty() || !change.new.is_empty();
            if takes && gives && reaches && !paragraph && count <= JOIN_WORDS && chars <= JOIN_CHARS
            {
                last.old.end = change.old.end;
                last.new.end = change.new.end;
                continue;
            }
        }
        out.push(change);
    }
    for change in &mut out {
        while !change.old.is_empty()
            && !change.new.is_empty()
            && same_token(&old[change.old.start], &new[change.new.start])
        {
            change.old.start += 1;
            change.new.start += 1;
        }
        while !change.old.is_empty()
            && !change.new.is_empty()
            && same_token(&old[change.old.end - 1], &new[change.new.end - 1])
        {
            change.old.end -= 1;
            change.new.end -= 1;
        }
    }
    out.retain(|c| !c.old.is_empty() || !c.new.is_empty());
    for i in 0..out.len() {
        let floor = i
            .checked_sub(1)
            .map_or((0, 0), |i| (out[i].old.end, out[i].new.end));
        whole(&mut out[i], floor, old, new);
    }
    out
}

/// Takes back the first half of a hyphenated word when the other was replaced, so "co-lead"
/// isn't struck from its middle.
fn whole(change: &mut Change, floor: (usize, usize), old: &[Token], new: &[Token]) {
    let word = |tokens: &[Token], at: usize| tokens[at].sort == Sort::Word;
    let begins =
        |tokens: &[Token], range: &Range<usize>| !range.is_empty() && word(tokens, range.start);
    while begins(old, &change.old)
        && begins(new, &change.new)
        && stem(&old[change.old.clone()], &new[change.new.clone()]).is_none()
        && change.old.start >= floor.0 + 2
        && change.new.start >= floor.1 + 2
        && [(old, change.old.start), (new, change.new.start)]
            .iter()
            .all(|&(t, at)| {
                t[at - 1].text == "-"
                    && word(t, at - 2)
                    && t[at - 2].at.end == t[at - 1].at.start
                    && t[at - 1].at.end == t[at].at.start
            })
        && same_token(&old[change.old.start - 2], &new[change.new.start - 2])
    {
        change.old.start -= 2;
        change.new.start -= 2;
    }
}

/// Whether so little of a paragraph was kept that marking it word by word wouldn't read.
fn rewritten(changes: &[Change], old: &[Token], new: &[Token]) -> bool {
    let words = |tokens: &[Token]| tokens.iter().filter(|t| t.sort == Sort::Word).count();
    let taken: usize = changes.iter().map(|c| words(&old[c.old.clone()])).sum();
    let most = words(old).max(words(new));
    let share = (words(old) - taken) as f32 / most.max(1) as f32;
    // Places where something changed: words swapped in a row are one.
    let places = changes
        .windows(2)
        .filter(|pair| {
            old[pair[0].old.end..pair[1].old.start]
                .iter()
                .any(|t| t.sort == Sort::Word)
        })
        .count()
        + usize::from(!changes.is_empty());
    let endings = changes
        .iter()
        .all(|c| stem(&old[c.old.clone()], &new[c.new.clone()]).is_some());
    most >= REWRITTEN_WORDS
        && !endings
        && (share < REWRITTEN || (places * 4 > most && share < SCATTERED))
}

/// The bytes the two words of a change share as a stem, when only their endings differ.
fn stem(old: &[Token], new: &[Token]) -> Option<usize> {
    let ([a], [b]) = (old, new) else { return None };
    if a.sort != Sort::Word || b.sort != Sort::Word || a.style != b.style {
        return None;
    }
    // The texts must be the bytes themselves, to cut them.
    if a.at.len() != a.text.len() || b.at.len() != b.text.len() {
        return None;
    }
    let same = a
        .text
        .chars()
        .zip(b.text.chars())
        .take_while(|(x, y)| x == y);
    let (chars, bytes) = same.fold((0, 0), |(n, len), (c, _)| (n + 1, len + c.len_utf8()));
    let (x, y) = (a.text.chars().count(), b.text.chars().count());
    let short = x.min(y);
    (chars >= STEM && chars * 10 >= short * 6 && x - chars <= ENDING && y - chars <= ENDING)
        .then_some(bytes)
}

/// What changed in how tokens of the same writing look.
fn restyled(old: u64, new: u64) -> Option<&'static str> {
    if old == new {
        return None;
    }
    let turned = |bit| {
        (
            old & bit == 0 && new & bit != 0,
            old & bit != 0 && new & bit == 0,
        )
    };
    for (bit, on, off) in [
        (STRONG, "Made bold", "No longer bold"),
        (EMPHASIS, "Made italic", "No longer italic"),
        (STRIKE, "Struck through", "No longer struck through"),
        (MARK, "Highlighted", "No longer highlighted"),
        (CODE, "Made code", "No longer code"),
        (LINK, "Made a link", "No longer a link"),
    ] {
        match turned(bit) {
            (true, _) => return Some(on),
            (_, true) => return Some(off),
            _ => {}
        }
    }
    Some("Link address changed")
}

fn reformed(old: Form, new: Form) -> Option<String> {
    if old == new {
        return None;
    }
    Some(if old.heading != new.heading {
        match (old.heading, new.heading) {
            (0, n) => format!("Made a level {n} heading"),
            (_, 0) => "No longer a heading".to_owned(),
            (a, b) => format!("Heading level {a} to {b}"),
        }
    } else if old.task != new.task {
        match (old.task, new.task) {
            (_, Some(true)) => "Checked".to_owned(),
            (Some(_), Some(false)) => "Unchecked".to_owned(),
            (None, Some(false)) => "Made a task".to_owned(),
            _ => "No longer a task".to_owned(),
        }
    } else if old.list != new.list {
        match new.list {
            0 => "No longer a list item".to_owned(),
            1 => "Made a bulleted item".to_owned(),
            _ => "Made a numbered item".to_owned(),
        }
    } else if new.quote > old.quote {
        "Made a quote".to_owned()
    } else {
        "Quoted less".to_owned()
    })
}

struct Composer<'a> {
    old: &'a str,
    new: &'a str,
    readings: [&'a Reading<'a>; 2],
    out: Composite,
}

impl Composer<'_> {
    /// Copies `range` of one version onto the page, and says where it went.
    fn copy(&mut self, from: Age, range: Range<usize>) -> Range<usize> {
        let at = self.out.text.len();
        let source = match from {
            Age::Old => self.old,
            Age::New => self.new,
        };
        self.out.text.push_str(&source[range.clone()]);
        if !range.is_empty() {
            // A place something moved from stays between pieces.
            let held = self
                .out
                .came_from
                .last()
                .is_some_and(|(n, _)| *n == self.out.pieces.len());
            match self.out.pieces.last_mut().filter(|_| !held) {
                Some(last)
                    if last.from == from
                        && last.at + last.len == at
                        && last.source + last.len == range.start =>
                {
                    last.len += range.len();
                }
                _ => self.out.pieces.push(Piece {
                    at,
                    source: range.start,
                    len: range.len(),
                    from,
                }),
            }
        }
        at..self.out.text.len()
    }

    /// Starts a new block: on its own line, and after a blank one where blocks would run
    /// together.
    fn part(&mut self, tight: bool) {
        let text = &mut self.out.text;
        if text.is_empty() {
            return;
        }
        if !text.ends_with('\n') {
            text.push('\n');
        }
        if !tight && !text.ends_with("\n\n") {
            text.push('\n');
        }
    }

    /// A whole block of one version, marked.
    fn whole(&mut self, from: Age, block: &Block) -> Range<usize> {
        self.part(block.form.list != 0);
        let range = block.range.clone();
        let placed = self.copy(from, range.clone());
        let source = match from {
            Age::Old => self.old,
            Age::New => self.new,
        };
        let body = placed.start..placed.start + source[range].trim_end().len();
        match from {
            Age::Old => self.out.old_blocks.push(body.clone()),
            Age::New => self.out.new_blocks.push(body.clone()),
        }
        body
    }

    /// The old block, then the new one: either may be nothing.
    fn replaced(&mut self, old: &[Block], new: &[Block], at: (usize, usize)) {
        let start = self.out.text.len();
        let mut region = Region {
            old: at.0..at.0,
            new: at.1..at.1,
            ..Region::default()
        };
        for block in old {
            self.whole(Age::Old, block);
            region.removed.push_str(&writing(block));
            region.removed.push(' ');
        }
        for block in new {
            self.whole(Age::New, block);
            region.added.push_str(&writing(block));
            region.added.push(' ');
        }
        if let (Some(first), Some(last)) = (old.first(), old.last()) {
            region.old = first.range.start..last.range.end;
        }
        if let (Some(first), Some(last)) = (new.first(), new.last()) {
            region.new = first.range.start..last.range.end;
        }
        region.at = start..self.out.text.len();
        self.out.regions.push(region);
    }

    /// Blocks of the new version with what the old ones had put back where it was, word by
    /// word. `false` when that wouldn't read, and they are better shown whole.
    fn merged(&mut self, old: &[Block], new: &[Block]) -> bool {
        let class = new[0].class;
        if class == Class::Atom {
            return false;
        }
        let gather = |blocks: &[Block], source: &str| {
            let mut all: Vec<Token> = Vec::new();
            for block in blocks {
                if let (Some(last), Some(next)) = (all.last(), block.tokens.first()) {
                    let gap = last.at.end..next.at.start;
                    all.push(Token {
                        text: source[gap.clone()].to_owned(),
                        at: gap,
                        sort: Sort::Space,
                        style: 0,
                    });
                }
                all.extend(block.tokens.iter().cloned());
            }
            all
        };
        if class == Class::Code {
            return old.len() == 1 && new.len() == 1 && self.code(&old[0], &new[0]);
        }
        let (a, b) = (gather(old, self.old), gather(new, self.new));
        let Some(changes) = differences(&a, &b) else {
            return false;
        };
        // Judged before close changes are joined, which counts kept words as changed.
        if class == Class::Text && rewritten(&changes, &a, &b) {
            return false;
        }
        let changes = clean(changes, &a, &b);
        let first = self.out.text.len();
        self.part(new[0].form.list != 0 && old[0].form.list != 0);
        let start = self.out.text.len();
        let span = new[0].range.start..new[new.len() - 1].range.end;
        // Where each new byte goes, as the page is built.
        let mut copied = span.start;
        let mut places: Vec<(Range<usize>, usize)> = Vec::new();
        let mut removed = String::new();
        let mut added = String::new();
        let mut inserted: Vec<Range<usize>> = Vec::new();
        for change in &changes {
            let (gone, come) = (&a[change.old.clone()], &b[change.new.clone()]);
            let cut = stem(gone, come);
            let mut taken = gone
                .first()
                .map(|t| t.at.start..gone[gone.len() - 1].at.end);
            let mut put = come
                .first()
                .map(|t| t.at.start..come[come.len() - 1].at.end);
            if let Some(stem) = cut {
                for range in [&mut taken, &mut put].into_iter().flatten() {
                    range.start += stem;
                }
            }
            // Where the old words go: before the new ones, or where the text closed up, on the
            // side of any syntax there that looks as they did.
            let here = match &put {
                Some(put) => put.start,
                None => {
                    let next = b.get(change.new.start);
                    let before = change.new.start.checked_sub(1).map(|i| &b[i]);
                    match (before, next, gone.first()) {
                        (Some(before), Some(next), Some(first))
                            if next.style == first.style && before.style != first.style =>
                        {
                            next.at.start
                        }
                        (Some(before), _, _) => before.at.end,
                        (None, Some(next), _) => next.at.start,
                        (None, None, _) => span.start + self.new[span.clone()].trim_end().len(),
                    }
                }
            }
            .max(copied);
            let placed = self.copy(Age::New, copied..here);
            places.push((copied..here, placed.start));
            copied = here;
            if let Some(taken) = taken.filter(|r| !r.is_empty()) {
                if cut.is_none() {
                    self.space(&self.old[taken.clone()].to_owned());
                }
                let source = &self.old[taken.clone()];
                removed.push_str(source);
                removed.push(' ');
                let placed = self.copy(Age::Old, taken.clone());
                self.out.removed.push(placed);
                if cut.is_none()
                    && let Some(put) = &put
                    && self.new[put.clone()].starts_with(char::is_alphanumeric)
                    && self.out.text.ends_with(|c: char| !c.is_whitespace())
                {
                    self.out.text.push(' ');
                }
            }
            if let Some(put) = put.take().filter(|r| !r.is_empty()) {
                let placed = self.copy(Age::New, copied..put.start);
                places.push((copied..put.start, placed.start));
                added.push_str(&self.new[put.clone()]);
                added.push(' ');
                let placed = self.copy(Age::New, put.clone());
                places.push((put.clone(), placed.start));
                inserted.push(placed.clone());
                copied = put.end;
            }
        }
        let placed = self.copy(Age::New, copied..span.end);
        places.push((copied..span.end, placed.start));
        self.out.added.extend(inserted);

        // Writing that stayed but looks different, and blocks that changed their kind.
        let place = |at: Range<usize>| {
            places
                .iter()
                .find(|(source, _)| source.start <= at.start && at.end <= source.end)
                .map(|(source, to)| at.start - source.start + to..at.end - source.start + to)
        };
        let (mut i, mut j) = (0, 0);
        let end = Change {
            old: a.len()..a.len(),
            new: b.len()..b.len(),
        };
        let mut restyle: Vec<(Range<usize>, &'static str)> = Vec::new();
        for change in changes.iter().chain(std::iter::once(&end)) {
            while i < change.old.start && j < change.new.start {
                if b[j].sort != Sort::Space
                    && let Some(said) = restyled(a[i].style, b[j].style)
                    && let Some(at) = place(b[j].at.clone())
                {
                    match restyle.last_mut() {
                        Some((last, same))
                            if *same == said
                                && self.out.text[last.end.min(at.start)..at.start]
                                    .trim_matches(|c: char| !c.is_alphanumeric())
                                    .is_empty() =>
                        {
                            last.end = at.end;
                        }
                        _ => restyle.push((at, said)),
                    }
                }
                i += 1;
                j += 1;
            }
            (i, j) = (change.old.end, change.new.end);
        }
        self.out
            .formatted
            .extend(restyle.into_iter().map(|(at, said)| (at, said.to_owned())));
        if old.len() == 1
            && new.len() == 1
            && let Some(said) = reformed(old[0].form, new[0].form)
        {
            // What was taken out is on the page too, so the page says where the block ends.
            let end = start + self.out.text[start..].trim_end().len();
            self.out.formatted.push((start..end, said));
        }

        let changed = !changes.is_empty()
            || self
                .out
                .formatted
                .last()
                .is_some_and(|(at, _)| at.start >= start);
        if changed {
            self.out.regions.push(Region {
                at: first..self.out.text.len(),
                old: old[0].range.start..old[old.len() - 1].range.end,
                new: span,
                removed,
                added,
            });
        }
        true
    }

    /// A block of code with the lines that were taken out of it back among the others.
    fn code(&mut self, old: &Block, new: &Block) -> bool {
        let lines = |source: &str, range: &Range<usize>| {
            let mut at = range.start;
            source[range.clone()]
                .trim_end()
                .split_inclusive('\n')
                .map(|line| {
                    let from = at;
                    at += line.len();
                    from..at
                })
                .collect::<Vec<_>>()
        };
        let (a, b) = (lines(self.old, &old.range), lines(self.new, &new.range));
        let pairs = common(a.len(), b.len(), |i, j| {
            self.old[a[i].clone()].trim_end() == self.new[b[j].clone()].trim_end()
                && self.readings[0].shown(a[i].clone()) == self.readings[1].shown(b[j].clone())
        });
        // The fences, at least, are nearly always the same.
        let most = a.len().max(b.len());
        if most >= 6 && (pairs.len().saturating_sub(2) as f32) < REWRITTEN * (most - 2) as f32 {
            return false;
        }
        if pairs.len() == a.len() && pairs.len() == b.len() {
            self.copy(Age::New, new.range.clone());
            return true;
        }
        let first = self.out.text.len();
        self.part(false);
        let mut copied = new.range.start;
        let (mut removed, mut added) = (String::new(), String::new());
        let (mut i, mut j) = (0, 0);
        let end = b.last().map_or(new.range.start, |l| l.end);
        for (x, y) in pairs.into_iter().chain(std::iter::once((a.len(), b.len()))) {
            if x > i || y > j {
                let here = b.get(j).map_or(end, |l| l.start);
                self.copy(Age::New, copied..here);
                copied = here;
                if x > i {
                    self.part(true);
                    let range = a[i].start..a[x - 1].end;
                    removed.push_str(&self.old[range.clone()]);
                    let placed = self.copy(Age::Old, range.clone());
                    let len = self.old[range].trim_end_matches(['\n', '\r']).len();
                    self.out.removed.push(placed.start..placed.start + len);
                    if y > j || x < a.len() {
                        self.part(true);
                    }
                }
                if y > j {
                    let range = b[j].start..b[y - 1].end;
                    added.push_str(&self.new[range.clone()]);
                    let placed = self.copy(Age::New, range.clone());
                    let len = self.new[range.clone()].trim_end_matches(['\n', '\r']).len();
                    self.out.added.push(placed.start..placed.start + len);
                    copied = range.end;
                }
            }
            (i, j) = (x + 1, y + 1);
        }
        self.copy(Age::New, copied..new.range.end);
        self.out.regions.push(Region {
            at: first..self.out.text.len(),
            old: old.range.clone(),
            new: new.range.clone(),
            removed,
            added,
        });
        true
    }

    /// A space between the writing on the page and `next`, where they would run together.
    fn space(&mut self, next: &str) {
        if next.starts_with(char::is_alphanumeric)
            && self
                .out
                .text
                .ends_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | ',' | ';' | ':'))
        {
            self.out.text.push(' ');
        }
    }
}

/// The page of `new` as it differs from `old`.
pub fn compose(old: Side, new: Side) -> Composite {
    let (before, after) = (old.text, new.text);
    let (old_reading, new_reading) = (Reading::new(old), Reading::new(new));
    let (a, b) = (old_reading.blocks(), new_reading.blocks());
    let mut steps = align(&a, &b, before, after);

    // Removed blocks come before the added ones that stand in their place.
    let mut at = 0;
    while at < steps.len() {
        let alone = |s: &Step| s.old.is_empty() || s.new.is_empty();
        let end = at + steps[at..].iter().take_while(|s| alone(s)).count();
        steps[at..end].sort_by_key(|s| s.old.is_empty());
        at = end.max(at + 1);
    }

    // A block gone from one place and written whole in another has moved.
    let mut gone: HashMap<String, Vec<usize>> = HashMap::new();
    let mut come: HashMap<String, Vec<usize>> = HashMap::new();
    for step in &steps {
        if step.new.is_empty() && a[step.old.start].count >= MOVED_WORDS {
            gone.entry(writing(&a[step.old.start]))
                .or_default()
                .push(step.old.start);
        }
        if step.old.is_empty() && b[step.new.start].count >= MOVED_WORDS {
            come.entry(writing(&b[step.new.start]))
                .or_default()
                .push(step.new.start);
        }
    }
    let moved: HashMap<usize, usize> = gone
        .iter()
        .filter_map(
            |(text, from)| match (from.as_slice(), come.get(text)?.as_slice()) {
                (&[from], &[to]) => Some((from, to)),
                _ => None,
            },
        )
        .collect();
    let arrived: HashSet<usize> = moved.values().copied().collect();

    let mut composer = Composer {
        old: before,
        new: after,
        readings: [&old_reading, &new_reading],
        out: Composite::default(),
    };
    // Runs of blocks that answer to nothing are one change.
    let mut lost: Vec<usize> = Vec::new();
    let mut found: Vec<usize> = Vec::new();
    let mut next = (0, 0);
    let flush = |composer: &mut Composer,
                 lost: &mut Vec<usize>,
                 found: &mut Vec<usize>,
                 next: (usize, usize)| {
        let old = lost.first().map_or(&a[0..0], |&i| &a[i..i + lost.len()]);
        let new = found.first().map_or(&b[0..0], |&j| &b[j..j + found.len()]);
        if old.is_empty() && new.is_empty() {
            return;
        }
        let at = (
            a.get(next.0).map_or(composer.old.len(), |x| x.range.start),
            b.get(next.1).map_or(composer.new.len(), |x| x.range.start),
        );
        composer.replaced(old, new, at);
        lost.clear();
        found.clear();
    };
    for step in &steps {
        if step.new.is_empty() {
            let i = step.old.start;
            if moved.contains_key(&i) {
                flush(&mut composer, &mut lost, &mut found, next);
                let place = composer.out.pieces.len();
                composer.out.came_from.push((place, a[i].range.clone()));
            } else {
                if lost.last().is_some_and(|&last| last + 1 != i) || !found.is_empty() {
                    flush(&mut composer, &mut lost, &mut found, next);
                }
                lost.push(i);
            }
            next.0 = step.old.end;
            continue;
        }
        if step.old.is_empty() {
            let j = step.new.start;
            if arrived.contains(&j) {
                flush(&mut composer, &mut lost, &mut found, next);
                composer.part(b[j].form.list != 0);
                let placed = composer.copy(Age::New, b[j].range.clone());
                let end = placed.start + after[b[j].range.clone()].trim_end().len();
                composer.out.moved.push(placed.start..end);
            } else {
                if found.last().is_some_and(|&last| last + 1 != j) {
                    flush(&mut composer, &mut lost, &mut found, next);
                }
                found.push(j);
            }
            next.1 = step.new.end;
            continue;
        }
        flush(&mut composer, &mut lost, &mut found, next);
        next = (step.old.end, step.new.end);
        let (old, new) = (&a[step.old.clone()], &b[step.new.clone()]);
        let unchanged = old.len() == 1 && new.len() == 1 && alike(&old[0], &new[0], before, after);
        if unchanged {
            composer.copy(Age::New, new[0].range.clone());
        } else if !composer.merged(old, new) {
            composer.replaced(old, new, (old[0].range.start, new[0].range.start));
        }
    }
    flush(&mut composer, &mut lost, &mut found, next);
    let mut out = composer.out;
    // A mark covers words, not the space around them.
    for marks in [&mut out.added, &mut out.removed] {
        marks.retain_mut(|range| {
            let part = &out.text[range.clone()];
            let start = range.start + (part.len() - part.trim_start().len());
            *range = start..start + part.trim().len();
            !range.is_empty()
        });
    }
    out
}

/// One version as a page, nothing marked.
pub fn alone(text: &str) -> Composite {
    Composite {
        text: text.to_owned(),
        pieces: vec![Piece {
            at: 0,
            source: 0,
            len: text.len(),
            from: Age::New,
        }],
        ..Composite::default()
    }
}

impl Composite {
    /// Where bytes `range` of one version are on the page.
    pub fn places(&self, from: Age, range: &Range<usize>) -> Vec<Range<usize>> {
        self.pieces
            .iter()
            .filter(|p| p.from == from)
            .filter_map(|p| p.place(range))
            .collect()
    }

    /// The writing of one version, read back off the page: what is not the other's alone.
    /// Spaces don't count.
    #[cfg(test)]
    pub fn writing(&self, of: Age, old: Side, new: Side) -> String {
        let (a, b) = (Reading::new(old), Reading::new(new));
        let other = match of {
            Age::Old => self.added.iter().chain(&self.new_blocks),
            Age::New => self.removed.iter().chain(&self.old_blocks),
        };
        // What moved here is read where it came from.
        let moved = if of == Age::Old { &self.moved[..] } else { &[] };
        let other: Vec<&Range<usize>> = other.chain(moved).collect();
        let mut out = String::new();
        let mut came = self.came_from.iter().peekable();
        let push = |out: &mut String, reading: &Reading, range: Range<usize>| {
            out.push_str(&reading.shown(range));
        };
        for (n, piece) in self.pieces.iter().enumerate() {
            while of == Age::Old
                && let Some((_, range)) = came.next_if(|(place, _)| *place <= n)
            {
                push(&mut out, &a, range.clone());
            }
            // A piece of the other version counts only where it is marked as this one's.
            let reading = match piece.from {
                Age::Old => &a,
                Age::New => &b,
            };
            let mut at = piece.at;
            let end = piece.at + piece.len;
            while at < end {
                if let Some(mark) = other.iter().find(|m| m.start <= at && at < m.end) {
                    at = mark.end;
                    continue;
                }
                let stop = other
                    .iter()
                    .map(|m| m.start)
                    .filter(|&s| s > at)
                    .min()
                    .map_or(end, |s| s.min(end));
                let from = at - piece.at + piece.source;
                push(&mut out, reading, from..stop - piece.at + piece.source);
                at = stop;
            }
        }
        if of == Age::Old {
            for (_, range) in came {
                push(&mut out, &a, range.clone());
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "history_compose_tests.rs"]
mod tests;
