//! Match mode's text objects and surrounding pairs (`textobject.rs`, `surround.rs`,
//! `match_brackets.rs`).
use super::motion::{Category, category, last_line, line_of, line_offset};
use super::range::Range;
use crate::modes::{next_grapheme, run};

const BRACKETS: [(char, char); 9] = [
    ('(', ')'),
    ('{', '}'),
    ('[', ']'),
    ('<', '>'),
    ('‘', '’'),
    ('“', '”'),
    ('«', '»'),
    ('「', '」'),
    ('（', '）'),
];
const QUOTES: [char; 3] = ['"', '\'', '`'];

/// The pair `ch` belongs to. Other characters surround with themselves.
pub fn pair(ch: char) -> (char, char) {
    BRACKETS
        .into_iter()
        .find(|&(open, close)| ch == open || ch == close)
        .unwrap_or((ch, ch))
}

/// `miw`, `maw` and their `W` forms.
pub fn word(text: &str, at: usize, long: bool, around: bool) -> Option<Range> {
    let kind = |text: &str, at: usize| match category(&text[at..]) {
        Category::Eol => 0,
        Category::Space => 1,
        Category::Word => 2,
        _ if long => 2,
        Category::Punctuation => 3,
        Category::Other => 4,
    };
    if at >= text.len() || kind(text, at) < 2 {
        return None;
    }
    let mut found = run(text, at, kind);
    if around {
        let blank = |c: char| c.is_whitespace() && c != '\n' && c != '\r';
        let after = text[found.end..].len() - text[found.end..].trim_start_matches(blank).len();
        if after > 0 {
            found.end += after;
        } else {
            found.start = text[..found.start].trim_end_matches(blank).len();
        }
    }
    Some(Range::new(found.start, found.end))
}

/// `mip` and `map`: `count` runs of lines that aren't empty, and around them the empty lines
/// that follow.
pub fn paragraph(text: &str, at: usize, around: bool, count: usize) -> Option<Range> {
    let last = last_line(text);
    let empty = |n: usize| {
        let rest = &text[line_offset(text, n)..];
        rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n")
    };
    let mut first = line_of(text, at).min(last);
    while empty(first) && first < last {
        first += 1;
    }
    while empty(first) && first > 0 {
        first -= 1;
    }
    if empty(first) {
        return None;
    }
    while first > 0 && !empty(first - 1) {
        first -= 1;
    }
    let mut end = first;
    let mut inside = first;
    for _ in 0..count {
        while end <= last && !empty(end) {
            end += 1;
        }
        inside = end;
        while end <= last && empty(end) {
            end += 1;
        }
    }
    let end = if around { end } else { inside };
    Some(Range::new(
        line_offset(text, first),
        line_offset(text, end),
    ))
}

/// The `skip`th bracket left open before `at`.
fn opening(text: &str, at: usize, open: char, close: char, skip: usize) -> Option<usize> {
    let mut depth = 0;
    let mut left = skip;
    for (i, ch) in text[..at].char_indices().rev() {
        if ch == close {
            depth += 1;
        } else if ch == open {
            if depth > 0 {
                depth -= 1;
            } else {
                left -= 1;
                if left == 0 {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// The `skip`th bracket left unclosed at or after `at`.
fn closing(text: &str, at: usize, open: char, close: char, skip: usize) -> Option<usize> {
    let mut depth = 0;
    let mut left = skip;
    for (i, ch) in text[at..].char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            if depth > 0 {
                depth -= 1;
            } else {
                left -= 1;
                if left == 0 {
                    return Some(at + i);
                }
            }
        }
    }
    None
}

/// The offsets of the two `ch` characters around `range`, the `count`th pair out.
pub fn surrounding(text: &str, range: Range, ch: char, count: usize) -> Option<(usize, usize)> {
    let at = range.cursor(text);
    let (open, close) = pair(ch);
    let here = text[at..].chars().next();
    if open == close {
        // Quotes pair up in order along the line.
        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let before = |to: usize, n: usize| text[..to].rmatch_indices(open).nth(n - 1);
        let after = |from: usize, n: usize| {
            text[from..]
                .match_indices(open)
                .nth(n - 1)
                .map(|(i, _)| from + i)
        };
        if here == Some(open) {
            return if text[start..at].matches(open).count() % 2 == 0 {
                Some((at, after(at + open.len_utf8(), count)?))
            } else {
                Some((before(at, count)?.0, at))
            };
        }
        return Some((before(at, count)?.0, after(at, count)?));
    }
    if here == Some(open) {
        let start = if count == 1 {
            at
        } else {
            opening(text, at, open, close, count - 1)?
        };
        let end = closing(text, start + open.len_utf8(), open, close, 1)?;
        return Some((start, end));
    }
    let end = closing(text, at, open, close, count)?;
    Some((opening(text, end, open, close, 1)?, end))
}

/// The innermost pair of any kind around `range`, for `mim` and `mdm`.
pub fn closest(text: &str, range: Range, count: usize) -> Option<(usize, usize)> {
    let mut found: Vec<(usize, usize)> = BRACKETS
        .iter()
        .map(|&(open, _)| open)
        .chain(QUOTES)
        .filter_map(|ch| surrounding(text, range, ch, 1))
        .filter(|&(open, close)| open <= range.from() && close + 1 >= range.to())
        .collect();
    found.sort_by_key(|&(open, _)| std::cmp::Reverse(open));
    found.get(count - 1).copied()
}

/// Where `mm` goes: the partner of the bracket or quote under the cursor, or else the end of
/// the pair it is inside.
pub fn matching(text: &str, range: Range) -> Option<usize> {
    let at = range.cursor(text);
    let here = text[at..].chars().next()?;
    let (open, close) = pair(here);
    if BRACKETS.contains(&(open, close)) || QUOTES.contains(&here) {
        let (a, b) = surrounding(text, range, here, 1)?;
        return Some(if a == at { b } else { a });
    }
    closest(text, Range::new(at, next_grapheme(text, at)), 1).map(|(_, close)| close)
}

/// The text between a pair at `open` and `close`, or including them.
pub fn inside(text: &str, open: usize, close: usize, around: bool) -> Range {
    if around {
        Range::new(open, next_grapheme(text, close))
    } else {
        let after = next_grapheme(text, open);
        Range::new(after, close.max(after))
    }
}
