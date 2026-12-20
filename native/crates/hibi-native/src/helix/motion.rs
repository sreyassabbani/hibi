//! Where the movement keys go (`helix-core/src/movement.rs`). Positions are byte offsets on
//! grapheme boundaries, so emoji and combining marks move as one character and a CRLF as one
//! line ending.
use super::range::Range;
use crate::modes::{line, line_start, line_tail, next_grapheme, prev_grapheme};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Eol,
    Space,
    Word,
    Punctuation,
    Other,
}

/// The kind of the grapheme starting `rest`.
pub fn category(rest: &str) -> Category {
    match rest.chars().next() {
        Some('\n' | '\r') => Category::Eol,
        Some(c) if c.is_whitespace() => Category::Space,
        Some(c) if c.is_alphanumeric() || c == '_' => Category::Word,
        Some(c) if c.is_ascii_punctuation() || ('\u{2010}'..='\u{205e}').contains(&c) => {
            Category::Punctuation
        }
        _ => Category::Other,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Word {
    NextStart,
    NextEnd,
    PrevStart,
}

impl Word {
    /// Whether the motion stops between the graphemes `before` and `after`, in its direction.
    fn stops(self, before: Category, after: Category, long: bool) -> bool {
        let boundary = before != after
            && !(long
                && !matches!(before, Category::Eol | Category::Space)
                && !matches!(after, Category::Eol | Category::Space));
        let blank = |c| c == Category::Space;
        boundary
            && match self {
                Self::NextStart => after == Category::Eol || !blank(after),
                Self::NextEnd | Self::PrevStart => after == Category::Eol || !blank(before),
            }
    }
}

/// `w`, `b` and `e`, or their `long` forms: a new range over the word moved across.
pub fn word(text: &str, range: Range, to: Word, long: bool, count: usize) -> Range {
    let back = to == Word::PrevStart;
    if (back && range.head == 0) || (!back && range.head == text.len()) {
        return range;
    }
    // The block cursor's character starts the new range, whichever way it was facing.
    let mut at = match (back, range.anchor < range.head) {
        (true, true) => Range::new(range.head, prev_grapheme(text, range.head)),
        (true, false) => Range::new(next_grapheme(text, range.head), range.head),
        (false, true) => Range::new(prev_grapheme(text, range.head), range.head),
        (false, false) => Range::new(range.head, next_grapheme(text, range.head)),
    };
    for _ in 0..count {
        let next = one_word(text, at, to, long);
        if next == at {
            break;
        }
        at = next;
    }
    at
}

fn one_word(text: &str, origin: Range, to: Word, long: bool) -> Range {
    let back = to == Word::PrevStart;
    let step = |at: usize| {
        if back {
            prev_grapheme(text, at)
        } else {
            next_grapheme(text, at)
        }
    };
    let ahead = |at: usize| -> Option<Category> {
        if back {
            (at > 0).then(|| category(&text[prev_grapheme(text, at)..]))
        } else {
            (at < text.len()).then(|| category(&text[at..]))
        }
    };
    let Range {
        mut anchor,
        mut head,
    } = origin;
    let mut before = if back {
        (head < text.len()).then(|| category(&text[head..]))
    } else {
        (head > 0).then(|| category(&text[prev_grapheme(text, head)..]))
    };
    while ahead(head) == Some(Category::Eol) {
        before = Some(Category::Eol);
        head = step(head);
    }
    if before == Some(Category::Eol) {
        anchor = head;
    }
    let start = head;
    while let Some(next) = ahead(head) {
        if before.is_none_or(|before| to.stops(before, next, long)) {
            if head != start {
                break;
            }
            anchor = head;
        }
        before = Some(next);
        head = step(head);
    }
    Range::new(anchor, head)
}

/// `f`, `F`, `t` and `T`, which look across lines. `target` is a grapheme, or `\n` for the
/// end of a line.
pub fn find(
    text: &str,
    range: Range,
    target: char,
    forward: bool,
    till: bool,
    count: usize,
) -> Option<usize> {
    let cursor = range.cursor(text);
    let matches = |(_, found): &(usize, char)| *found == target;
    let at = if forward {
        let mut start = next_grapheme(text, cursor);
        if till {
            start = next_grapheme(text, start);
        }
        text[start..]
            .char_indices()
            .filter(matches)
            .nth(count - 1)
            .map(|(i, _)| start + i)
    } else {
        let start = if till {
            prev_grapheme(text, cursor)
        } else {
            cursor
        };
        text[..start]
            .char_indices()
            .rev()
            .filter(matches)
            .nth(count - 1)
            .map(|(i, _)| i)
    }?;
    // A match inside a CRLF or a combined character is the whole of it.
    let at = prev_grapheme(text, next_grapheme(text, at));
    Some(match (till, forward) {
        (false, _) => at,
        (true, true) => prev_grapheme(text, at),
        (true, false) => next_grapheme(text, at),
    })
}

// Lines, counted from zero.

pub fn line_of(text: &str, at: usize) -> usize {
    text[..at].bytes().filter(|&b| b == b'\n').count()
}

/// Where line `n` starts, or the end of the text past the last one.
pub fn line_offset(text: &str, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    text.match_indices('\n')
        .nth(n - 1)
        .map_or(text.len(), |(i, _)| i + 1)
}

/// The last line to go to: the empty one after a final newline doesn't count.
pub fn last_line(text: &str) -> usize {
    let lines = line_of(text, text.len());
    lines - usize::from(text.ends_with('\n'))
}

/// The end of the line holding `at`, on its line ending.
pub fn line_end(text: &str, at: usize) -> usize {
    line_tail(text, &line(text, at))
}

/// `gl`: the last character of the line.
pub fn last_of_line(text: &str, at: usize) -> usize {
    let row = line(text, at);
    prev_grapheme(text, line_tail(text, &row)).max(row.start)
}

/// `gs`, if the line has anything on it.
pub fn first_nonblank(text: &str, at: usize) -> Option<usize> {
    let row = line(text, at);
    let start = line_start(text, row.clone());
    (start < row.end).then_some(start)
}

/// Graphemes from the start of the line to `at`.
pub fn column(text: &str, at: usize) -> usize {
    let mut from = line(text, at).start;
    let mut column = 0;
    while from < at {
        from = next_grapheme(text, from);
        column += 1;
    }
    column
}

/// The position `column` graphemes into line `n`, or on its line ending if it is shorter.
pub fn at_column(text: &str, n: usize, column: usize) -> usize {
    let start = line_offset(text, n);
    let end = line_end(text, start);
    let mut at = start;
    for _ in 0..column {
        if at >= end {
            break;
        }
        at = next_grapheme(text, at);
    }
    at.min(end)
}
