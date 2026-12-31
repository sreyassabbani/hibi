//! The text side of History: finding lost phrases, putting back one change and following a
//! passage back through versions. Pure functions over strings; no UI and no `State`.
//! See "Finding lost text", "Putting back one change" and "History of a selection" in
//! docs/history-plan.md.

use std::borrow::Cow;
use std::ops::Range;

use rune_kit::diff::{FileDiff, Side};

#[cfg(test)]
mod tests;

/// A typed phrase, folded once and matched against many texts.
#[derive(Clone, Debug, Default)]
pub struct Needle(String);

impl Needle {
    /// Folds `query` as texts are folded. Spaces at its ends are dropped.
    pub fn new(query: &str) -> Self {
        Self(Folded::new(query.trim()).text)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A text ready for phrase search: lowercase, with each run of whitespace as one space, and able
/// to say where in the original a match is. Keep one per moment.
#[derive(Clone, Debug, Default)]
pub struct Folded {
    text: String,
    /// Where folded and original offsets stop advancing together, in order.
    marks: Vec<Mark>,
}

/// From `folded` on, the original is at `source`. An `opaque` stretch is one character or
/// whitespace run that changed its length, which a match takes whole; it ends at the next mark.
#[derive(Clone, Copy, Debug)]
struct Mark {
    folded: u32,
    source: u32,
    opaque: bool,
}

impl Folded {
    pub fn new(original: &str) -> Self {
        let mut text = String::with_capacity(original.len());
        let mut marks = Vec::new();
        let mut chars = original.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let from = text.len();
            let mut end = at + c.len_utf8();
            if c.is_whitespace() {
                while let Some(&(next, c)) = chars.peek()
                    && c.is_whitespace()
                {
                    end = next + c.len_utf8();
                    chars.next();
                }
                text.push(' ');
            } else if c.is_ascii() {
                text.push(c.to_ascii_lowercase());
            } else {
                // As the workspace search folds: a final sigma is a sigma.
                text.extend(c.to_lowercase().map(|c| if c == 'ς' { 'σ' } else { c }));
            }
            if text.len() - from != end - at {
                marks.push(Mark {
                    folded: from as u32,
                    source: at as u32,
                    opaque: true,
                });
                marks.push(Mark {
                    folded: text.len() as u32,
                    source: end as u32,
                    opaque: false,
                });
            }
        }
        marks.shrink_to_fit();
        Self { text, marks }
    }

    /// How often the phrase appears, without overlaps.
    pub fn count(&self, needle: &Needle) -> usize {
        if needle.is_empty() {
            return 0;
        }
        self.text.matches(&needle.0).count()
    }

    /// Where the phrase appears, as byte ranges of the original text.
    pub fn ranges<'a>(&'a self, needle: &'a Needle) -> impl Iterator<Item = Range<usize>> + 'a {
        // An empty pattern would match everywhere.
        let pattern = if needle.is_empty() { "\0" } else { &needle.0 };
        let text = if needle.is_empty() { "" } else { &self.text };
        text.match_indices(pattern)
            .map(|(at, found)| self.start(at)..self.end(at + found.len()))
    }

    /// The mark in force for the folded byte at `at`.
    fn mark(&self, at: usize) -> Option<(usize, Mark)> {
        let i = self.marks.partition_point(|m| m.folded as usize <= at);
        i.checked_sub(1).map(|i| (i, self.marks[i]))
    }

    fn start(&self, at: usize) -> usize {
        match self.mark(at) {
            None => at,
            Some((_, m)) if m.opaque => m.source as usize,
            Some((_, m)) => m.source as usize + (at - m.folded as usize),
        }
    }

    /// The original end of a match whose folded end is `end`, which is never 0.
    fn end(&self, end: usize) -> usize {
        match self.mark(end - 1) {
            None => end,
            // Every opaque mark is followed by the one that closes it.
            Some((i, m)) if m.opaque => self.marks[i + 1].source as usize,
            Some((_, m)) => m.source as usize + (end - m.folded as usize),
        }
    }
}

/// The bytes of lines `lines` of `text`, line breaks included. Lines are numbered from 1 as
/// [`FileDiff`] numbers them, and the range excludes its end, so `3..3` is the point before line
/// 3 and `len + 1..len + 1` the end of the text. `None` when the text has no such lines.
pub fn line_range(text: &str, lines: Range<u32>) -> Option<Range<usize>> {
    if lines.start == 0 || lines.end < lines.start {
        return None;
    }
    let starts = line_starts(text);
    let at = |line: u32| starts.get(line as usize - 1).copied();
    Some(at(lines.start)?..at(lines.end)?)
}

/// Where each line starts, and then the end of the text.
pub(crate) fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    if starts.last() != Some(&text.len()) {
        starts.push(text.len());
    }
    starts
}

/// The bytes of one changed block in both texts, from its line ranges as [`line_range`] takes
/// them. For a block of only added lines, `old_lines` is the empty range before the old line
/// that follows them, and likewise `new_lines` for removed ones.
pub fn block_ranges(
    older: &str,
    newer: &str,
    old_lines: Range<u32>,
    new_lines: Range<u32>,
) -> Option<(Range<usize>, Range<usize>)> {
    Some((line_range(older, old_lines)?, line_range(newer, new_lines)?))
}

/// The edit that makes `current` hold the older side of one change between `older` and `newer`:
/// the bytes of `current` to replace, and what to put there. The ranges are the block's two
/// sides, from [`block_ranges`].
///
/// `None` when the place can't be told for certain. It is certain when `current` is `newer`, or
/// when the block is still there with the nearest written line on each side of it, or when the
/// block's text is still the only one of its kind and one of those sides is intact.
pub fn put_back(
    older: &str,
    newer: &str,
    older_range: Range<usize>,
    newer_range: Range<usize>,
    current: &str,
) -> Option<(Range<usize>, String)> {
    let replacement = older.get(older_range)?;
    let block = newer.get(newer_range.clone())?;
    let at = if current == newer {
        newer_range.start
    } else {
        by_neighbors(newer, newer_range.clone(), current)
            .or_else(|| by_block(newer, newer_range, replacement, current))?
    };
    Some((at..at + block.len(), replacement.to_owned()))
}

/// [`put_back`] for one block of the diff of `older` and `newer`, by its line numbers on each
/// side. `None` also when `current` already holds the older side. The diff shows nothing of line
/// endings, so where `current` ends all its lines one way, what is put back does too.
pub fn put_back_lines(
    older: &str,
    newer: &str,
    old_lines: Range<u32>,
    new_lines: Range<u32>,
    current: &str,
) -> Option<(Range<usize>, String)> {
    let (old, new) = block_ranges(older, newer, old_lines, new_lines)?;
    let (range, mut with) = put_back(older, newer, old, new, current)?;
    let lines = current.matches('\n').count();
    let crlf = current.matches("\r\n").count();
    if lines > 0 && crlf == lines && !with.contains('\r') {
        with = with.replace('\n', "\r\n");
    } else if lines > 0 && crlf == 0 {
        with = with.replace("\r\n", "\n");
    }
    (current.get(range.clone()) != Some(with.as_str())).then_some((range, with))
}

/// Past this many places, a stretch of text says nothing about where it was.
const PLACES: usize = 64;

/// Where `needle` is in `hay`, overlaps included, up to [`PLACES`] of them.
fn places(hay: &str, needle: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let Some(first) = needle.chars().next() else {
        return out;
    };
    let mut from = 0;
    while out.len() < PLACES
        && let Some(found) = hay[from..].find(needle)
    {
        let at = from + found;
        out.push(at);
        from = at + first.len_utf8();
    }
    out
}

/// How many times `stretch` stands on lines of its own in `text`, up to [`PLACES`]. A last
/// line counts whether or not a line break ends it.
fn copies(text: &str, stretch: &str) -> usize {
    let ended = |text: &str| -> String {
        let end = if text.ends_with('\n') { "" } else { "\n" };
        format!("{text}{end}")
    };
    if stretch.is_empty() {
        return 0;
    }
    let (text, stretch) = (ended(text), ended(stretch));
    let found = places(&text, &stretch);
    // Ones inside a line don't count, but running out of places still says nothing is known.
    if found.len() == PLACES {
        return PLACES;
    }
    found
        .into_iter()
        .filter(|&at| starts_line(&text, at))
        .count()
}

/// The start of the line before the one `at` is in, or of its own line when `at` is inside it.
fn line_before(text: &str, at: usize) -> usize {
    let head = &text.as_bytes()[..at.saturating_sub(1)];
    head.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1)
}

/// The end of the line `at` is in, its break included.
fn line_after(text: &str, at: usize) -> usize {
    let tail = &text.as_bytes()[at..];
    tail.iter()
        .position(|&b| b == b'\n')
        .map_or(text.len(), |i| at + i + 1)
}

/// `range` with the lines around it as far as the first one on each side that has writing, or
/// the end of the text.
fn neighborhood(text: &str, range: Range<usize>) -> Range<usize> {
    let (mut start, mut end) = (range.start, range.end);
    while start > 0 && text[start..range.start].trim().is_empty() {
        start = line_before(text, start);
    }
    while end < text.len() && text[range.end..end].trim().is_empty() {
        end = line_after(text, end);
    }
    start..end
}

/// Finds the block by it and its neighbors, taking more lines around it until that stretch
/// comes once in `newer`.
fn by_neighbors(newer: &str, range: Range<usize>, current: &str) -> Option<usize> {
    let near = neighborhood(newer, range.clone());
    let stretch = &newer[near.clone()];
    // A copy gained or lost since makes it unclear which one this is, even where the ends of
    // the text would settle it.
    if !stretch.is_empty() {
        let before = copies(newer, stretch);
        if before == PLACES || copies(current, stretch) != before {
            return None;
        }
    }
    let mut around = Stretch {
        // A side with no writing is the end of the text itself.
        first: newer[near.start..range.start].trim().is_empty(),
        last: newer[range.end..near.end].trim().is_empty(),
        range: near,
    };
    let mut lines = 1;
    // Being at an end of the text doesn't tell repeated lines apart: a copy added there would
    // be taken for them. So the lines themselves must come once too.
    while around.find(newer, newer).len() != 1 || copies(newer, &newer[around.range.clone()]) > 1 {
        for _ in 0..lines {
            around.grow(newer);
        }
        lines *= 2;
    }
    if copies(current, &newer[around.range.clone()]) > 1 {
        return None;
    }
    match around.find(newer, current)[..] {
        [at] => Some(at + (range.start - around.range.start)),
        _ => None,
    }
}

/// Lines of `newer` to look for, and whether they must begin or end what they're found in.
struct Stretch {
    range: Range<usize>,
    first: bool,
    last: bool,
}

impl Stretch {
    /// Takes one more line on each side. Where there is none, being at that end now counts.
    fn grow(&mut self, newer: &str) {
        if self.range.start == 0 {
            self.first = true;
        } else {
            self.range.start = line_before(newer, self.range.start);
        }
        if self.range.end == newer.len() {
            self.last = true;
        } else {
            self.range.end = line_after(newer, self.range.end);
        }
    }

    /// Where it starts in `hay`, on a line of its own.
    fn find(&self, newer: &str, hay: &str) -> Vec<usize> {
        let needle = &newer[self.range.clone()];
        if self.first || self.last {
            let at = if self.first {
                Some(0)
            } else {
                hay.len().checked_sub(needle.len())
            };
            return at
                .filter(|&at| {
                    hay.as_bytes().get(at..at + needle.len()) == Some(needle.as_bytes())
                        && (!self.last || at + needle.len() == hay.len())
                        && (self.first || starts_line(hay, at))
                })
                .into_iter()
                .collect();
        }
        let mut found = places(hay, needle);
        found.retain(|&at| starts_line(hay, at));
        found
    }
}

fn starts_line(text: &str, at: usize) -> bool {
    at == 0 || text.as_bytes()[at - 1] == b'\n'
}

/// Finds a block whose text is the only one of its kind, then and now, beside at least one
/// intact neighbor, so a copy made elsewhere isn't taken for it.
fn by_block(newer: &str, range: Range<usize>, replacement: &str, current: &str) -> Option<usize> {
    let block = &newer[range.clone()];
    if block.trim().is_empty() || places(newer, block).len() != 1 {
        return None;
    }
    let [at] = places(current, block)[..] else {
        return None;
    };
    let end = at + block.len();
    let last = end == current.len();
    // Whole lines must stay whole lines.
    let whole = (!starts_line(newer, range.start) || starts_line(current, at))
        && (last
            || (block.ends_with('\n') && (replacement.is_empty() || replacement.ends_with('\n'))));
    if !whole {
        return None;
    }
    let near = neighborhood(newer, range.clone());
    let (before, after) = (&newer[near.start..range.start], &newer[range.end..near.end]);
    let head = current.as_bytes();
    let above = if before.trim().is_empty() {
        at == before.len() && head.starts_with(before.as_bytes())
    } else {
        head[..at].ends_with(before.as_bytes())
    };
    let below = if after.trim().is_empty() {
        &head[end..] == after.as_bytes()
    } else {
        head[end..].starts_with(after.as_bytes())
    };
    (above || below).then_some(at)
}

/// Follows the passage at `range` of the newest text back through `texts`, newest first. Gives
/// its range in each text from the newest to the one where it first appears, so a result shorter
/// than `texts` means the next older one doesn't have it. Edits touching the passage become part
/// of it. A range off a character boundary is widened, and an empty one gives nothing.
#[cfg(test)]
pub fn track<T: AsRef<str>>(texts: &[T], range: Range<usize>) -> Vec<Range<usize>> {
    let Some((newest, older)) = texts.split_first() else {
        return Vec::new();
    };
    let at = widen(newest.as_ref(), range);
    if at.is_empty() {
        return Vec::new();
    }
    let known = [(newest.as_ref(), at.clone())];
    std::iter::once(at).chain(follow(&known, older)).collect()
}

/// Follows a passage back through `older`, newest first. `known` holds where it is in the newest
/// text, and then in texts the note had before changes made to the passage since it was first
/// chosen; it can't be empty. Gives its range in each of `older` as far as it can be followed.
pub fn follow<T: AsRef<str>, U: AsRef<str>>(
    known: &[(U, Range<usize>)],
    older: &[T],
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let Some((newest, at)) = known.first() else {
        return out;
    };
    let (mut newer, mut at) = (newest.as_ref(), at.clone());
    for text in older {
        let text = text.as_ref();
        let found = known
            .iter()
            .find(|(seen, _)| seen.as_ref() == text)
            .map(|(_, range)| range.clone())
            .or_else(|| step(text, newer, at.clone()))
            // What a change put back holds may be nothing like what was there before it.
            .or_else(|| {
                let mut before = known[1..].iter();
                before.find_map(|(seen, range)| step(text, seen.as_ref(), range.clone()))
            });
        let Some(found) = found else {
            break;
        };
        (newer, at) = (text, found.clone());
        out.push(found);
    }
    out
}

#[cfg(test)]
fn widen(text: &str, range: Range<usize>) -> Range<usize> {
    let mut start = range.start.min(text.len());
    let mut end = range.end.min(text.len()).max(start);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    while !text.is_char_boundary(end) {
        end += 1;
    }
    start..end
}

/// Where the passage `newer[range]` was in `older`, if it was there.
fn step(older: &str, newer: &str, range: Range<usize>) -> Option<Range<usize>> {
    if older == newer {
        return Some(range);
    }
    untouched(older, newer, range.clone())
        .or_else(|| edited(older, newer, range.clone()))
        .or_else(|| moved(older, &newer[range]))
}

/// The range in `older` of a passage whose lines, and those near them, `older` has as they
/// are, in one place. It is told without comparing the texts line by line.
fn untouched(older: &str, newer: &str, range: Range<usize>) -> Option<Range<usize>> {
    let (mut start, mut end) = (range.start, line_after(newer, range.end));
    start = line_before(newer, start + 1);
    for _ in 0..=REACH {
        start = line_before(newer, start);
        end = line_after(newer, end);
    }
    let window = &newer[start..end];
    let once = |text: &str| {
        let at = text.find(window)?;
        let next = at + window.chars().next().map_or(1, char::len_utf8);
        text[next..].find(window).is_none().then_some(at)
    };
    let (in_newer, at) = (once(newer)?, once(older)?);
    // At an end of the text, it has to be at the same end.
    let ends = (start > 0 || at == 0) && (end < newer.len() || at + window.len() == older.len());
    (in_newer == start && ends).then(|| {
        let from = at + (range.start - start);
        from..from + range.len()
    })
}

/// A passage moved, or cut and pasted back: the one place `older` has these words.
fn moved(older: &str, passage: &str) -> Option<Range<usize>> {
    // Fewer characters than this turn up by chance.
    if letters(passage) < 8 {
        return None;
    }
    let needle = Needle::new(passage);
    let folded = Folded::new(older);
    let mut found = folded.ranges(&needle);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// The changes from `old` to `new`, each as the 0-based lines it takes from both.
fn changes(old: &str, new: &str) -> Vec<(Range<usize>, Range<usize>)> {
    // Rune takes a NUL for a binary file and compares nothing.
    fn readable(text: &str) -> Cow<'_, str> {
        if text.contains('\0') {
            text.replace('\0', "\u{1}").into()
        } else {
            text.into()
        }
    }
    let (old, new) = (readable(old), readable(new));
    let file = FileDiff::from_texts_with_context("", &old, &new, 0);
    file.hunks
        .iter()
        .map(|hunk| {
            let lines = |side, count: u32| {
                let start = hunk.first(side) as usize - 1;
                start..start + count as usize
            };
            (
                lines(Side::Old, hunk.old_count),
                lines(Side::New, hunk.new_count),
            )
        })
        .collect()
}

/// Lines this far apart may be one edit, such as two paragraphs joined around a blank line.
const REACH: usize = 2;

/// The passage in `older` as the diff to `newer` tells it.
fn edited(older: &str, newer: &str, range: Range<usize>) -> Option<Range<usize>> {
    let (old_starts, new_starts) = (line_starts(older), line_starts(newer));
    let changes = changes(older, newer);
    // The passage's lines, and then every change near them.
    let line_of = |at: usize| new_starts.partition_point(|&start| start <= at) - 1;
    let mut new = line_of(range.start)..line_of(range.end - 1) + 1;
    loop {
        let grown = changes
            .iter()
            .filter(|(_, n)| n.start <= new.end + REACH && n.end + REACH >= new.start)
            .fold(new.clone(), |all, (_, n)| {
                all.start.min(n.start)..all.end.max(n.end)
            });
        if grown == new {
            break;
        }
        new = grown;
    }
    // Unchanged lines pair off one to one, so each end is as far from the change before it.
    let old_line = |line: usize| {
        let before = changes.partition_point(|(_, n)| n.end <= line);
        match before.checked_sub(1).map(|i| &changes[i]) {
            Some((o, n)) => o.end + (line - n.end),
            None => line,
        }
    };
    let start = match changes.iter().find(|(_, n)| n.start == new.start) {
        Some((o, _)) => o.start,
        None => old_line(new.start),
    };
    let end = old_line(new.end);
    let byte = |starts: &[usize], line: usize| starts[line.min(starts.len() - 1)];
    let old_region = byte(&old_starts, start)..byte(&old_starts, end.max(start));
    let new_region = byte(&new_starts, new.start)..byte(&new_starts, new.end);
    among_words(older, old_region, newer, new_region, range)
}

/// The words and punctuation marks of `text[region]`.
fn words(text: &str, region: Range<usize>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut joined = false;
    for (at, c) in text[region.clone()].char_indices() {
        let at = region.start + at;
        let letter = c.is_alphanumeric();
        match out.last_mut() {
            Some(word) if letter && joined => word.end = at + c.len_utf8(),
            _ if c.is_whitespace() || c == '\0' => {}
            _ => out.push(at..at + c.len_utf8()),
        }
        joined = letter;
    }
    out
}

/// Which words the two stretches share, as (old, new) indexes.
fn shared(
    older: &str,
    old: &[Range<usize>],
    newer: &str,
    new: &[Range<usize>],
) -> Vec<(usize, usize)> {
    let lines = |text: &str, words: &[Range<usize>]| {
        let mut out = String::new();
        for word in words {
            out.push_str(&text[word.clone()]);
            out.push('\n');
        }
        out
    };
    let changed = changes(&lines(older, old), &lines(newer, new));
    let mut runs = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (o, n) in &changed {
        runs.push((i, j, o.start - i));
        (i, j) = (o.end, n.end);
    }
    runs.push((i, j, old.len() - i));
    // A lone "the" or full stop inside a rewrite is chance, not the same writing.
    runs.retain(|&(i, j, len)| {
        let at_edge = (i == 0 && j == 0) || (i + len == old.len() && j + len == new.len());
        len >= 3
            || at_edge
            || old[i..i + len]
                .iter()
                .map(|word| letters(&older[word.clone()]))
                .sum::<usize>()
                >= 4
    });
    runs.into_iter()
        .flat_map(|(i, j, len)| (0..len).map(move |k| (i + k, j + k)))
        .collect()
}

fn among_words(
    older: &str,
    old_region: Range<usize>,
    newer: &str,
    new_region: Range<usize>,
    range: Range<usize>,
) -> Option<Range<usize>> {
    let old = words(older, old_region);
    let new = words(newer, new_region);
    let inside =
        new.partition_point(|w| w.end <= range.start)..new.partition_point(|w| w.start < range.end);
    if old.is_empty() || inside.is_empty() {
        return None;
    }
    let pairs = shared(older, &old, newer, &new);
    let mut found: Option<(usize, usize)> = None;
    let mut take = |from: usize, to: usize| {
        if from < to {
            let (a, b) = found.unwrap_or((from, to));
            found = Some((a.min(from), b.max(to)));
        }
    };
    let mut kept = 0;
    let (mut i, mut j) = (0, 0);
    for &(o, n) in pairs.iter().chain([&(old.len(), new.len())]) {
        // Words replaced wholly inside the passage were part of it.
        if j < n && j >= inside.start && n <= inside.end {
            take(i, o);
        }
        if n < new.len() && inside.contains(&n) {
            take(o, o + 1);
            kept += letters(&newer[new[n].clone()]);
            // A passage of only punctuation has no letters to count.
            kept += usize::from(letters(&newer[range.clone()]) == 0);
        }
        (i, j) = (o + 1, n + 1);
    }
    let (from, to) = found?;
    let was = old[from].start..old[to - 1].end;
    let enough = kept > 0 && kept * 4 >= letters(&newer[range.clone()]);
    // A respelled word shares no whole word with what it replaced.
    (enough || similar(&older[was.clone()], &newer[range])).then_some(was)
}

/// Whether two stretches begin and end alike for most of the shorter one.
fn similar(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let short = a.chars().count().min(b.chars().count());
    let head = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let tail = a
        .chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .count();
    short >= 3 && (head + tail).min(short) * 3 >= short * 2
}
