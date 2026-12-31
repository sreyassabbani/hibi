//! Daily notes: where they live, what `@` queries mean, and the lists of a day's changed notes
//! that end a daily note.
//!
//! The lists are three blocks, as older tools wrote them:
//!
//! ```text
//! %% LIST CREATED %%
//! - [[Note]]
//! %% END %%
//! %% LIST MODIFIED %%
//! %% END %%
//! %% LIST DELETED %%
//! %% END %%
//! ```
//!
//! [`rewrite`] and [`add_missing`] return edits that stay inside these blocks or add whole
//! blocks, so every other byte of a note stays as it is.

mod changes;
mod past;
mod phrases;

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use jiff::civil::Weekday;
pub use jiff::{Span, Zoned, civil::Date};
use unicode_normalization::UnicodeNormalization;

pub use changes::{Day, Memory, Report, Request, collect};
pub use past::{backfill, logs, write_day, write_past};
pub use phrases::{LONGEST, named_days, quick_open_days};

/// How a daily note's date reads everywhere: `2026.12.20`.
pub fn label(date: Date) -> String {
    date.strftime("%Y.%m.%d").to_string()
}

/// The day `text` is the whole name of, as [`label`] writes it.
pub fn exact(text: &str) -> Option<Date> {
    let mut parts = text.split('.');
    let date = civil(parts.next()?, parts.next()?, parts.next()?)?;
    parts.next().is_none().then_some(date)
}

/// Whether an `@` after `before` starts a word. Inside one it belongs to an address.
pub fn starts_mention(before: &str) -> bool {
    let opens = |c: char| c.is_whitespace() || "([{<\"'“‘«\u{feff}".contains(c);
    before.chars().next_back().is_none_or(opens)
}

/// Every `@2026.12.20` in `text`, which links to that day's note.
pub fn mentions(text: &str) -> impl Iterator<Item = (Range<usize>, Date)> {
    text.match_indices('@').filter_map(|(at, _)| {
        let end = at + 11;
        let date = exact(text.get(at + 1..end)?)?;
        // `@2026.12.20.` ends a sentence, but `@2026.12.203` and `@2026.12.20.1` aren't days.
        let mut rest = text[end..].chars();
        let longer = match rest.next() {
            Some('.' | '/' | '-') => rest.next().is_some_and(|c| c.is_ascii_digit()),
            Some(c) => c.is_alphanumeric() || c == '_',
            None => false,
        };
        (!longer && starts_mention(&text[..at])).then_some((at..end, date))
    })
}

/// How a workspace names its daily notes. The folder is empty for the workspace root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    /// `<folder>/YYYY/MM/DD.md`
    Nested(String),
    /// `<folder>/YYYY-MM-DD.md`
    Flat(String),
}

impl Default for Layout {
    fn default() -> Self {
        Self::Nested(String::new())
    }
}

fn digits(text: &str, count: usize) -> bool {
    text.len() == count && text.bytes().all(|b| b.is_ascii_digit())
}

fn civil(year: &str, month: &str, day: &str) -> Option<Date> {
    if !(digits(year, 4) && digits(month, 2) && digits(day, 2)) {
        return None;
    }
    Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).ok()
}

impl Layout {
    /// The layout most daily notes among `paths` use.
    pub fn detect<'a>(paths: impl Iterator<Item = &'a str>) -> Self {
        let mut counts: Vec<(Self, usize)> = Vec::new();
        for (layout, _) in paths.filter_map(Self::of) {
            match counts.iter_mut().find(|(known, _)| *known == layout) {
                Some((_, count)) => *count += 1,
                None => counts.push((layout, 1)),
            }
        }
        // Ties go to the layout seen first.
        let mut best: Option<(Self, usize)> = None;
        for (layout, count) in counts {
            if best.as_ref().is_none_or(|(_, most)| count > *most) {
                best = Some((layout, count));
            }
        }
        best.map(|(layout, _)| layout).unwrap_or_default()
    }

    /// The layout `path` is a daily note of, if any, and its day.
    fn of(path: &str) -> Option<(Self, Date)> {
        let stem = path.strip_suffix(".md")?;
        let (folder, name) = stem.rsplit_once('/').unwrap_or(("", stem));
        if let [y, m, d] = name.split('-').collect::<Vec<_>>()[..]
            && let Some(date) = civil(y, m, d)
        {
            return Some((Self::Flat(folder.to_owned()), date));
        }
        let mut parts = stem.rsplitn(4, '/');
        let (d, m, y) = (parts.next()?, parts.next()?, parts.next()?);
        let folder = parts.next().unwrap_or("");
        Some((Self::Nested(folder.to_owned()), civil(y, m, d)?))
    }

    /// The note for `date`, from the workspace root.
    pub fn path(&self, date: Date) -> String {
        let (folder, name) = match self {
            Self::Nested(folder) => (folder, date.strftime("%Y/%m/%d.md").to_string()),
            Self::Flat(folder) => (folder, date.strftime("%Y-%m-%d.md").to_string()),
        };
        if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        }
    }

    /// The day `rel` is the note for, if it is one.
    pub fn date(&self, rel: &str) -> Option<Date> {
        let (layout, date) = Self::of(rel)?;
        (layout == *self).then_some(date)
    }
}

const WORDS: [(&str, i64); 3] = [("Today", 0), ("Yesterday", -1), ("Tomorrow", 1)];
const WEEKDAYS: [(&str, Weekday); 7] = [
    ("Monday", Weekday::Monday),
    ("Tuesday", Weekday::Tuesday),
    ("Wednesday", Weekday::Wednesday),
    ("Thursday", Weekday::Thursday),
    ("Friday", Weekday::Friday),
    ("Saturday", Weekday::Saturday),
    ("Sunday", Weekday::Sunday),
];

fn shift(date: Date, days: i64) -> Option<Date> {
    date.checked_add(Span::new().days(days)).ok()
}

/// The days `query`, the text after `@`, can mean, each with the word that names it. Nothing
/// when it isn't a day being typed, such as the rest of an email address.
fn days(query: &str, today: Date) -> Vec<(&'static str, Date)> {
    let query = query.to_ascii_lowercase();
    let starts = |word: &str| word.to_ascii_lowercase().starts_with(&query);
    let words = WORDS
        .iter()
        .filter(|(word, _)| starts(word))
        .filter_map(|&(word, offset)| Some((word, shift(today, offset)?)));
    if query.is_empty() {
        return words.collect();
    }
    if query.bytes().all(|b| b.is_ascii_alphabetic()) {
        // A weekday is the latest such day, today included.
        let weekdays =
            WEEKDAYS
                .iter()
                .filter(|(word, _)| starts(word))
                .filter_map(|&(word, day)| {
                    let back = (today.weekday().to_monday_zero_offset()
                        - day.to_monday_zero_offset())
                    .rem_euclid(7);
                    Some((word, shift(today, -i64::from(back))?))
                });
        return words.chain(weekdays).collect();
    }
    let separator = |c: char| matches!(c, '.' | '/' | '-');
    if !query.chars().all(|c| c.is_ascii_digit() || separator(c))
        || !query.starts_with(|c: char| c.is_ascii_digit())
    {
        return Vec::new();
    }
    let parts: Vec<&str> = query.split(separator).filter(|p| !p.is_empty()).collect();
    let small = |text: &str| text.parse::<i8>().ok();
    let year = |text: &str| {
        let year = text.parse::<i16>().ok()?;
        match text.len() {
            2 => Some(2000 + year),
            4 => Some(year),
            _ => None,
        }
    };
    let date = match parts[..] {
        [d] => small(d).and_then(|d| Date::new(today.year(), today.month(), d).ok()),
        [m, d] => small(m)
            .zip(small(d))
            .and_then(|(m, d)| Date::new(today.year(), m, d).ok()),
        [y, m, d] => year(y)
            .zip(small(m).zip(small(d)))
            .and_then(|(y, (m, d))| Date::new(y, m, d).ok()),
        _ => None,
    };
    date.map(|date| {
        let day = date.weekday().to_monday_zero_offset() as usize;
        (WEEKDAYS[day].0, date)
    })
    .into_iter()
    .collect()
}

/// What happened to a note over a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Created,
    Modified,
    Deleted,
}

impl Change {
    /// In the order the blocks are written.
    pub const ALL: [Self; 3] = [Self::Created, Self::Modified, Self::Deleted];

    fn marker(self) -> &'static str {
        match self {
            Self::Created => "%% LIST CREATED %%",
            Self::Modified => "%% LIST MODIFIED %%",
            Self::Deleted => "%% LIST DELETED %%",
        }
    }

    /// The name the formatted view shows over a list.
    pub fn title(self) -> &'static str {
        match self {
            Self::Created => "Created",
            Self::Modified => "Modified",
            Self::Deleted => "Deleted",
        }
    }
}

const END: &str = "%% END %%";

/// Whether `rel` belongs in the lists: a Markdown note outside hidden folders that isn't a
/// daily note.
pub fn listed(rel: &str, layout: &Layout) -> bool {
    rel.ends_with(".md")
        && !rel
            .split('/')
            .any(|part| part.starts_with('.') || part == "node_modules")
        && !rel.contains(['\n', '\r'])
        && layout.date(rel).is_none()
}

/// A line of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The note's path without `.md`.
    pub stem: String,
    /// What goes between `[[` and `]]`.
    pub link: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lists {
    pub created: Vec<Entry>,
    pub modified: Vec<Entry>,
    pub deleted: Vec<Entry>,
}

impl Lists {
    pub fn get(&self, kind: Change) -> &[Entry] {
        match kind {
            Change::Created => &self.created,
            Change::Modified => &self.modified,
            Change::Deleted => &self.deleted,
        }
    }

    pub fn is_empty(&self) -> bool {
        Change::ALL.iter().all(|&kind| self.get(kind).is_empty())
    }
}

fn fold(text: &str) -> String {
    text.nfc().collect::<String>().to_lowercase()
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The lists for `changes`. `notes` are the workspace's notes: a changed note is linked by its
/// name if no other has it, else by its path. A deleted note is linked by its path.
pub fn lists(changes: &BTreeMap<String, Change>, notes: &[String], layout: &Layout) -> Lists {
    let mut names: HashMap<String, usize> = HashMap::new();
    for note in notes {
        let stem = note.strip_suffix(".md").unwrap_or(note);
        *names.entry(fold(leaf(stem))).or_default() += 1;
    }
    let exists: std::collections::HashSet<String> = notes.iter().map(|note| fold(note)).collect();
    let mut out = Lists::default();
    for (rel, &kind) in changes {
        if !listed(rel, layout) {
            continue;
        }
        let stem = rel.strip_suffix(".md").unwrap_or(rel);
        let unique = kind != Change::Deleted
            && exists.contains(&fold(rel))
            && names.get(&fold(leaf(stem))) == Some(&1);
        let entry = Entry {
            stem: stem.to_owned(),
            link: if unique { leaf(stem) } else { stem }.to_owned(),
        };
        match kind {
            Change::Created => out.created.push(entry),
            Change::Modified => out.modified.push(entry),
            Change::Deleted => out.deleted.push(entry),
        }
    }
    out
}

/// One list block in a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Change,
    /// The marker line, without its line ending.
    pub open: Range<usize>,
    /// The whole lines between the markers.
    pub body: Range<usize>,
    /// The `%% END %%` line without its line ending. A block without one is left alone.
    pub close: Option<Range<usize>>,
}

impl Block {
    /// Whether the list names nothing.
    pub fn is_empty(&self, text: &str) -> bool {
        text[self.body.clone()].trim().is_empty()
    }
}

struct Scan {
    blocks: Vec<Block>,
    /// The text ends inside a code fence, where nothing added would be read back.
    fenced: bool,
}

/// The backtick or tilde run that opens or closes a code fence on `line`.
fn fence(line: &str) -> Option<(u8, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let mark = *rest.as_bytes().first()?;
    if indent > 3 || !matches!(mark, b'`' | b'~') {
        return None;
    }
    let count = rest.bytes().take_while(|&b| b == mark).count();
    (count >= 3).then(|| (mark, count, &rest[count..]))
}

fn scan(text: &str) -> Scan {
    let mut blocks: Vec<Block> = Vec::new();
    // The index of the block that is waiting for its end.
    let mut open: Option<usize> = None;
    let mut fenced: Option<(u8, usize)> = None;
    let mut frontmatter = false;
    let mut at = 0;
    for (number, raw) in text.split_inclusive('\n').enumerate() {
        let start = at;
        at += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_end();
        let bare = trimmed.trim_start_matches('\u{feff}');
        if number == 0 && bare == "---" {
            frontmatter = true;
            continue;
        }
        if frontmatter {
            frontmatter = !matches!(trimmed, "---" | "...");
            continue;
        }
        if let Some((mark, count, rest)) = fence(line) {
            match fenced {
                Some((open_mark, open_count)) => {
                    if mark == open_mark && count >= open_count && rest.trim().is_empty() {
                        fenced = None;
                    }
                }
                None => fenced = Some((mark, count)),
            }
            continue;
        }
        if fenced.is_some() {
            continue;
        }
        let range = start..start + line.len();
        if trimmed == END {
            if let Some(index) = open.take() {
                let block = &mut blocks[index];
                block.body.end = start;
                block.close = Some(range);
            }
        } else if let Some(kind) = Change::ALL.into_iter().find(|k| trimmed == k.marker()) {
            open = Some(blocks.len());
            blocks.push(Block {
                kind,
                open: range,
                body: at..at,
                close: None,
            });
        }
    }
    Scan {
        blocks,
        // Nor in front matter that never ends, which would be added to again and again.
        fenced: fenced.is_some() || frontmatter,
    }
}

/// Every list block of a note, in order.
pub fn blocks(text: &str) -> Vec<Block> {
    scan(text).blocks
}

/// A replacement of a byte range.
pub type Edit = (Range<usize>, String);

/// `text` with `edits`, which are in order and don't overlap.
pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut out = text.to_owned();
    for (range, insert) in edits.iter().rev() {
        out.replace_range(range.clone(), insert);
    }
    out
}

fn line_ending(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn rows<'a>(entries: impl IntoIterator<Item = &'a Entry>, eol: &str) -> String {
    entries
        .into_iter()
        .map(|entry| format!("- [[{}]]{eol}", entry.link))
        .collect()
}

/// The edits that turn the whole lines of `old`, which start at `offset`, into `new`, leaving
/// lines both have, and so a caret on them, where they are.
fn line_edits(old: &str, new: &str, offset: usize) -> Vec<Edit> {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    if a.len().saturating_mul(b.len()) > 1_000_000 {
        return vec![(offset..offset + old.len(), new.to_owned())];
    }
    // The length of the longest common run of lines from each pair of places on.
    let width = b.len() + 1;
    let mut common = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i * width + j] = if a[i] == b[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let mut edits: Vec<Edit> = Vec::new();
    let (mut i, mut j, mut at) = (0, 0, offset);
    let mut pending: Option<Edit> = None;
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            edits.extend(pending.take());
            at += a[i].len();
            i += 1;
            j += 1;
            continue;
        }
        let edit = pending.get_or_insert((at..at, String::new()));
        if j >= b.len() || (i < a.len() && common[(i + 1) * width + j] >= common[i * width + j + 1])
        {
            at += a[i].len();
            edit.0.end = at;
            i += 1;
        } else {
            edit.1.push_str(b[j]);
            j += 1;
        }
    }
    edits.extend(pending);
    edits
}

/// The first block of each kind.
fn first_of(blocks: &[Block]) -> [Option<&Block>; 3] {
    Change::ALL.map(|kind| blocks.iter().find(|block| block.kind == kind))
}

/// Where the blocks that are wanted but missing go, and their text.
fn missing_blocks(
    text: &str,
    scan: &Scan,
    wanted: impl Fn(Change) -> bool,
    entries: impl Fn(Change) -> String,
) -> Vec<Edit> {
    let eol = line_ending(text);
    let present = first_of(&scan.blocks);
    let block_text = |kind: Change| format!("{}{eol}{}{END}{eol}", kind.marker(), entries(kind));
    if scan.blocks.is_empty() {
        // Nothing to go by: after one blank line, at the end.
        if scan.fenced {
            return Vec::new();
        }
        let added: String = Change::ALL
            .into_iter()
            .filter(|&kind| wanted(kind))
            .map(block_text)
            .collect();
        if added.is_empty() {
            return Vec::new();
        }
        let gap = if text.is_empty() || text.ends_with("\n\n") || text.ends_with("\n\r\n") {
            String::new()
        } else if text.ends_with('\n') {
            eol.to_owned()
        } else {
            format!("{eol}{eol}")
        };
        return vec![(text.len()..text.len(), format!("{gap}{added}"))];
    }
    let mut edits: Vec<Edit> = Vec::new();
    for (index, kind) in Change::ALL.into_iter().enumerate() {
        if present[index].is_some() || !wanted(kind) {
            continue;
        }
        // After the block that comes before it, or else before the one that comes after.
        let before = present[..index]
            .iter()
            .rev()
            .flatten()
            .find_map(|block| block.close.as_ref());
        let (at, lead) = match before {
            Some(close) => match text[close.end..].find('\n') {
                Some(eol_at) => (close.end + eol_at + 1, ""),
                None => (text.len(), eol),
            },
            None => match present[index + 1..].iter().flatten().next() {
                Some(block) => (block.open.start, ""),
                None => continue,
            },
        };
        match edits.iter_mut().find(|(range, _)| range.start == at) {
            Some((_, added)) => added.push_str(&block_text(kind)),
            None => edits.push((at..at, format!("{lead}{}", block_text(kind)))),
        }
    }
    edits
}

fn in_order(mut edits: Vec<Edit>) -> Vec<Edit> {
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    edits
}

/// The edits that make the note's lists say `lists`: today's note. Nothing changed and no
/// lists yet means nothing to write.
pub fn rewrite(text: &str, lists: &Lists) -> Vec<Edit> {
    let scan = scan(text);
    let eol = line_ending(text);
    let mut edits = Vec::new();
    for block in first_of(&scan.blocks).into_iter().flatten() {
        if block.close.is_none() {
            continue;
        }
        let new = rows(lists.get(block.kind), eol);
        let old = &text[block.body.clone()];
        if old != new {
            edits.extend(line_edits(old, &new, block.body.start));
        }
    }
    if !lists.is_empty() {
        edits.extend(missing_blocks(
            text,
            &scan,
            |_| true,
            |kind| rows(lists.get(kind), eol),
        ));
    }
    in_order(edits)
}

/// The note a list line names, as written.
pub fn entry_target(line: &str) -> Option<&str> {
    let item = line
        .trim()
        .strip_prefix(['-', '*', '+'])?
        .strip_prefix(' ')?
        .trim_start();
    let target = if let Some(wiki) = item.strip_prefix("[[") {
        wiki.split_once("]]")?.0.split(['|', '#']).next()?
    } else {
        let (label, rest) = item.strip_prefix('[')?.split_once(']')?;
        match rest.strip_prefix('(') {
            Some(url) => url.split([')', '#']).next()?,
            None => label.split(['|', '#']).next()?,
        }
    };
    let target = target
        .trim()
        .trim_start_matches("./")
        .trim_start_matches('/');
    let target = target.strip_suffix(".md").unwrap_or(target);
    (!target.is_empty()).then_some(target)
}

/// Whether a list naming `target` already names the note `stem`.
pub fn names(target: &str, stem: &str) -> bool {
    let (target, stem) = (fold(target), fold(stem));
    stem.strip_suffix(&target)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
}

/// The edits that add what `lists` has and the note's lists lack, removing nothing: an earlier
/// day's note. A note without lists gets none.
pub fn add_missing(text: &str, lists: &Lists) -> Vec<Edit> {
    let scan = scan(text);
    if scan.blocks.is_empty() {
        return Vec::new();
    }
    let eol = line_ending(text);
    let lacking = |kind: Change| -> Vec<&Entry> {
        let listed: Vec<&str> = scan
            .blocks
            .iter()
            .filter(|block| block.kind == kind)
            .flat_map(|block| text[block.body.clone()].lines())
            .filter_map(entry_target)
            .collect();
        lists
            .get(kind)
            .iter()
            .filter(|entry| !listed.iter().any(|target| names(target, &entry.stem)))
            .collect()
    };
    let mut edits = Vec::new();
    for block in first_of(&scan.blocks).into_iter().flatten() {
        let new = lacking(block.kind);
        if block.close.is_some() && !new.is_empty() {
            edits.push((block.body.end..block.body.end, rows(new, eol)));
        }
    }
    edits.extend(missing_blocks(
        text,
        &scan,
        |kind| !lacking(kind).is_empty(),
        |kind| rows(lacking(kind), eol),
    ));
    in_order(edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn entry(path: &str) -> Entry {
        Entry {
            stem: path.to_owned(),
            link: path.to_owned(),
        }
    }

    fn of(created: &[&str], modified: &[&str], deleted: &[&str]) -> Lists {
        let list = |paths: &[&str]| paths.iter().copied().map(entry).collect();
        Lists {
            created: list(created),
            modified: list(modified),
            deleted: list(deleted),
        }
    }

    fn rewritten(text: &str, lists: &Lists) -> String {
        let out = apply(text, &rewrite(text, lists));
        assert_eq!(rewrite(&out, lists), [], "settles: {text:?}");
        out
    }

    fn added(text: &str, lists: &Lists) -> String {
        let out = apply(text, &add_missing(text, lists));
        assert_eq!(add_missing(&out, lists), [], "settles: {text:?}");
        out
    }

    const EMPTY: &str = "%% LIST CREATED %%\n%% END %%\n%% LIST MODIFIED %%\n%% END %%\n%% LIST DELETED %%\n%% END %%\n";

    #[test]
    fn layouts_are_read_from_the_notes_and_default_to_nested() {
        let nested = ["2026/12/01.md", "2026/12/02.md", "x/2025-01-02.md", "a.md"];
        let layout = Layout::detect(nested.into_iter());
        assert_eq!(layout, Layout::default());
        assert_eq!(layout.path(date(2026, 3, 5)), "2026/03/05.md");
        assert_eq!(Layout::detect([].into_iter()), Layout::default());
        let journal = ["Journal/2026/11/14.md"];
        let layout = Layout::detect(journal.into_iter());
        assert_eq!(layout.path(date(2026, 3, 5)), "Journal/2026/03/05.md");
        assert_eq!(
            layout.date("Journal/2026/11/14.md"),
            Some(date(2026, 11, 14))
        );
        assert_eq!(layout.date("2026/11/14.md"), None);
        assert_eq!(layout.date("Journal/2026/02/30.md"), None);
        let flat = Layout::detect(["Daily/2026-11-14.md"].into_iter());
        assert_eq!(flat.path(date(2026, 3, 5)), "Daily/2026-03-05.md");
        assert_eq!(flat.date("Daily/2026-11-14.md"), Some(date(2026, 11, 14)));
        assert_eq!(Layout::default().date("2026/1/14.md"), None);
    }

    #[test]
    fn queries_name_days() {
        let today = date(2026, 12, 19); // a Saturday
        let first = |q: &str| days(q, today).first().map(|d| d.1);
        assert_eq!(
            days("", today),
            [
                ("Today", today),
                ("Yesterday", date(2026, 12, 18)),
                ("Tomorrow", date(2026, 12, 20))
            ]
        );
        assert_eq!(first("Yes"), Some(date(2026, 12, 18)));
        assert_eq!(first("fri"), Some(date(2026, 12, 18)));
        assert_eq!(first("sat"), Some(today));
        assert_eq!(first("sun"), Some(date(2026, 12, 13)));
        assert_eq!(days("t", today).len(), 4);
        assert_eq!(days("20", today), [("Sunday", date(2026, 12, 20))]);
        assert_eq!(first("12.20"), Some(date(2026, 12, 20)));
        assert_eq!(first("26.12.20"), Some(date(2026, 12, 20)));
        assert_eq!(first("2025.1.2"), Some(date(2025, 1, 2)));
        assert_eq!(first("25/1/2"), Some(date(2025, 1, 2)));
        assert_eq!(first("11."), Some(date(2026, 12, 11)));
        for none in [
            "2.30",
            "300",
            "2026",
            "1.2.3.4",
            ".",
            "gmail",
            "x.com",
            "99999.1.1",
        ] {
            assert_eq!(days(none, today), [], "{none}");
        }
        assert_eq!(label(date(2026, 1, 5)), "2026.01.05");
    }

    #[test]
    fn links_are_names_unless_shared_and_deleted_notes_are_paths() {
        let notes: Vec<String> = [
            "Plan.md",
            "School/Array.md",
            "Array.md",
            "deep/Café bar.md",
            "2026/12/20.md",
            "2026/12/19.md",
        ]
        .map(String::from)
        .into();
        let changes = BTreeMap::from(
            [
                ("Plan.md", Change::Created),
                ("School/Array.md", Change::Modified),
                ("deep/Café bar.md", Change::Modified),
                ("Old/Gone.md", Change::Deleted),
                ("2026/12/19.md", Change::Modified),
                (".trash/a.md", Change::Created),
                ("node_modules/x/readme.md", Change::Created),
                ("image.png", Change::Created),
            ]
            .map(|(path, kind)| (path.to_owned(), kind)),
        );
        let got = lists(&changes, &notes, &Layout::default());
        let links = |entries: &[Entry]| entries.iter().map(|e| e.link.clone()).collect::<Vec<_>>();
        assert_eq!(links(&got.created), ["Plan"]);
        assert_eq!(links(&got.modified), ["School/Array", "Café bar"]);
        assert_eq!(links(&got.deleted), ["Old/Gone"]);
    }

    #[test]
    fn a_note_gets_its_lists_after_one_blank_line_and_nothing_else_changes() {
        let lists = of(&["New"], &[], &["a/Old"]);
        let blocks = "%% LIST CREATED %%\n- [[New]]\n%% END %%\n%% LIST MODIFIED %%\n%% END %%\n%% LIST DELETED %%\n- [[a/Old]]\n%% END %%\n";
        for (before, gap) in [
            ("", ""),
            ("text", "\n\n"),
            ("text\n", "\n"),
            ("text\n\n", ""),
            ("text\n\n\n", ""),
            ("- [item]\n", "\n"),
        ] {
            assert_eq!(
                rewritten(before, &lists),
                format!("{before}{gap}{blocks}"),
                "{before:?}"
            );
        }
        assert_eq!(
            rewritten("a\r\nb\r\n", &lists),
            format!("a\r\nb\r\n\r\n{}", blocks.replace('\n', "\r\n"))
        );
        assert_eq!(rewritten("text\n", &Lists::default()), "text\n");
        assert_eq!(rewritten("", &Lists::default()), "");
        // Added after an open fence they would never be found again.
        assert_eq!(rewritten("```\ncode\n", &lists), "```\ncode\n");
    }

    #[test]
    fn present_blocks_are_replaced_in_place_and_missing_ones_added_beside_them() {
        let before = "intro\n\n%% LIST CREATED %%\n- [Old]\n%% END %%\n%% LIST MODIFIED %%\n- [[Gone]]\n%% END %%\n%% LIST DELETED %%\n%% END %%\n\nwritten after\n";
        let lists = of(&["New"], &[], &["Gone"]);
        assert_eq!(
            rewritten(before, &lists),
            "intro\n\n%% LIST CREATED %%\n- [[New]]\n%% END %%\n%% LIST MODIFIED %%\n%% END %%\n%% LIST DELETED %%\n- [[Gone]]\n%% END %%\n\nwritten after\n"
        );
        // Nothing is left of the day's changes: the lists empty, and stay.
        assert_eq!(
            rewritten(&format!("x\n{}", EMPTY), &Lists::default()),
            format!("x\n{EMPTY}")
        );
        let only = "%% LIST MODIFIED %%\n%% END %%\nafter";
        assert_eq!(
            rewritten(only, &lists),
            "%% LIST CREATED %%\n- [[New]]\n%% END %%\n%% LIST MODIFIED %%\n%% END %%\n%% LIST DELETED %%\n- [[Gone]]\n%% END %%\nafter"
        );
        let last = "%% LIST CREATED %%\n%% END %%";
        assert_eq!(
            rewritten(last, &lists),
            "%% LIST CREATED %%\n- [[New]]\n%% END %%\n%% LIST MODIFIED %%\n%% END %%\n%% LIST DELETED %%\n- [[Gone]]\n%% END %%\n"
        );
        // A block that never ends is someone's text.
        let open = "%% LIST CREATED %%\nnotes\n";
        let out = rewritten(open, &lists);
        assert!(out.starts_with(open) || out.ends_with(open), "{out:?}");
        assert_eq!(out.matches("LIST CREATED").count(), 1);
    }

    #[test]
    fn markers_in_code_and_front_matter_are_text() {
        let code = "```\n%% LIST CREATED %%\n- x\n%% END %%\n```\n";
        let lists = of(&["New"], &[], &[]);
        let out = rewritten(code, &lists);
        assert!(out.starts_with(code));
        assert_eq!(out.matches("- [[New]]").count(), 1);
        assert_eq!(blocks("---\na: |\n  x\n%% LIST CREATED %%\n---\n"), []);
    }

    #[test]
    fn an_edit_leaves_lines_both_lists_have() {
        let before = "%% LIST CREATED %%\n- [[a]]\n- [[c]]\n- [[d]]\n%% END %%\n%% LIST MODIFIED %%\n%% END %%\n%% LIST DELETED %%\n%% END %%\n";
        let edits = rewrite(before, &of(&["a", "b", "c"], &[], &[]));
        let kept = before.find("- [[c]]").unwrap();
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0], (kept..kept, "- [[b]]\n".to_owned()));
        assert!(edits[1].1.is_empty());
    }

    #[test]
    fn an_earlier_day_only_gains_what_it_lacks() {
        let before = "text\n%% LIST CREATED %%\n- [Common App/Essays]\n- [[Kept|alias]]\n%% END %%\n%% LIST MODIFIED %%\n- [[Array]]\n%% END %%\n%% LIST DELETED %%\n%% END %%\nend\n";
        let lists = of(
            &["Common App/Essays", "kept", "New"],
            &["School/Array"],
            &["Gone"],
        );
        assert_eq!(
            added(before, &lists),
            "text\n%% LIST CREATED %%\n- [Common App/Essays]\n- [[Kept|alias]]\n- [[New]]\n%% END %%\n%% LIST MODIFIED %%\n- [[Array]]\n%% END %%\n%% LIST DELETED %%\n- [[Gone]]\n%% END %%\nend\n"
        );
        assert_eq!(added("no lists\n", &lists), "no lists\n");
        assert_eq!(added(EMPTY, &Lists::default()), EMPTY);
    }

    #[test]
    fn entries_of_every_older_form_name_notes() {
        for line in [
            "- [[a/Note]]",
            "- [a/Note]",
            "- [[a/Note|label]]",
            "- [[a/Note#part]]",
            "* [x](a/Note.md)",
        ] {
            assert_eq!(entry_target(line), Some("a/Note"), "{line}");
        }
        assert_eq!(entry_target("- plain"), None);
        assert!(names("Note", "a/Note"));
        assert!(names("a/note", "a/Note"));
        assert!(!names("ote", "a/Note"));
        assert!(!names("b/Note", "a/Note"));
        assert!(names("Cafe\u{301}", "Café"));
    }

    #[test]
    fn mentions_are_whole_days() {
        let text = "on @2026.12.20, (@2026.02.03) @2026.12.21. me@2026.12.20 @2026.12.203 \
                    @2026.12.20.1 @2026.02.30 @26.12.20 “@2026.01.01” é@2026.01.02";
        let found: Vec<_> = mentions(text)
            .map(|(range, day)| {
                assert_eq!(text[range][1..], label(day));
                label(day)
            })
            .collect();
        assert_eq!(
            found,
            ["2026.12.20", "2026.02.03", "2026.12.21", "2026.01.01"]
        );
    }
}
