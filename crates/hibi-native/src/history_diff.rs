//! The compact, headerless diff History shows beside its list.
//!
//! The diff data is Rune's [`FileDiff`]; only the rendering is local so the preview can keep
//! narrow line-number gutters, tighter rows and small fold buttons. All colors come from the
//! active Hibi colorscheme.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use hibi_theme::{Colors, Rgba8, type_scale};
use rune::{Color, El, Family, ScrollSpec, TextHighlight, TextStyle, Tx, col, icon, row, text};
use rune_kit::diff::{FileDiff, Line, LineKind, Side};
use rune_kit::{FindHighlightColors, Kit, ScrollBar};

use crate::history_text::put_back_lines;
use crate::{SANS, State, color, icons};

pub const DIFF: &str = "history-diff";
const DIFF_SCROLL: &str = "history-diff/scroll";
const PREVIEW: &str = "history-preview";

pub(crate) const LINE_H: f32 = 18.0;
const GAP_H: f32 = 21.0;
const BAR_W: f32 = 3.0;
const CODE_SIZE: f32 = 12.0;
const NUMBER_SIZE: f32 = 11.0;
const EXPAND_STEP: u32 = 20;
/// The room left at the end of every line for the button that puts a change back.
const PUT_W: f32 = 28.0;

#[derive(Clone, Copy, Debug, Default)]
struct Fold {
    top: u32,
    bottom: u32,
    expanded: bool,
}

#[derive(Clone, Copy, Debug)]
struct Gap {
    old: u32,
    new: u32,
    len: u32,
}

/// The key of the first marked phrase, which the preview scrolls to.
pub const MATCH: &str = "history-match";

/// One run of removed lines, added lines or both, as line numbers on each side. A side with
/// none is the empty range before the line that follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub old: Range<u32>,
    pub new: Range<u32>,
}

/// The changed blocks of `file`, top to bottom. `file` must have context around its changes.
pub fn blocks(file: &FileDiff) -> Vec<Block> {
    let mut out = Vec::new();
    for hunk in &file.hunks {
        // A hunk that opens on a change is at the top of both texts.
        let start = hunk.lines.iter().find(|l| l.kind == LineKind::Context);
        let changed_before = |number: fn(&Line) -> Option<u32>| {
            hunk.lines
                .iter()
                .take_while(|l| l.kind != LineKind::Context)
                .filter(|l| number(l).is_some())
                .count() as u32
        };
        let (mut old, mut new) = match start {
            Some(line) => (
                line.old.unwrap_or(1) - changed_before(|l| l.old),
                line.new.unwrap_or(1) - changed_before(|l| l.new),
            ),
            None => (1, 1),
        };
        let mut open: Option<Block> = None;
        for line in &hunk.lines {
            if line.kind == LineKind::Context {
                out.extend(open.take());
            } else {
                let block = open.get_or_insert(Block {
                    old: old..old,
                    new: new..new,
                });
                block.old.end += u32::from(line.old.is_some());
                block.new.end += u32::from(line.new.is_some());
            }
            old = line.old.map_or(old, |n| n + 1);
            new = line.new.map_or(new, |n| n + 1);
        }
        out.extend(open);
    }
    out
}

/// The edit that puts a block's older side into the note: the bytes of the note to replace, and
/// what with.
pub type Edit = (Range<usize>, String);

/// A changed block, and its [`Edit`] once the pointer or the keyboard has asked for it: finding
/// it reads the whole note, too much to do for every block of a long diff. `Some(None)` when
/// that part of the note changed again since.
#[derive(Debug)]
struct Change {
    block: Block,
    edit: Option<Option<Edit>>,
}

/// Presses the button of one change, by its place among them.
pub type PutBack = fn(&mut State, usize, &mut Tx);
/// Notes that the pointer or the keyboard is on one change.
pub type PointAt = fn(&mut State, usize);

/// Phrases to mark, by line number on each side, as ranges within the line.
#[derive(Debug, Default)]
pub struct Marks {
    old: HashMap<u32, Vec<Range<usize>>>,
    new: HashMap<u32, Vec<Range<usize>>>,
}

impl Marks {
    /// `in_old` and `in_new` are byte ranges of the two texts.
    pub fn new(old: &str, in_old: &[Range<usize>], new: &str, in_new: &[Range<usize>]) -> Self {
        Self {
            old: by_line(old, in_old),
            new: by_line(new, in_new),
        }
    }

    /// The first marked line of the diff, by the key its row ends with.
    fn first(&self, file: &FileDiff) -> Option<String> {
        let shown = self.new.keys().min().map(|&n| (n, false));
        let removed = self.old.keys().min().map(|&n| (n, true));
        let (number, old) = shown.or(removed)?;
        let tag = file
            .hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .find(|line| {
                if old {
                    line.old == Some(number)
                } else {
                    line.new == Some(number)
                }
            })
            .map_or("context", |line| tag(line.kind));
        Some(format!("{tag}-{number}"))
    }

    fn of(&self, kind: LineKind, old: Option<u32>, new: Option<u32>) -> &[Range<usize>] {
        let found = match kind {
            LineKind::Removed => old.and_then(|n| self.old.get(&n)),
            _ => new.and_then(|n| self.new.get(&n)),
        };
        found.map_or(&[], Vec::as_slice)
    }
}

fn by_line(text: &str, ranges: &[Range<usize>]) -> HashMap<u32, Vec<Range<usize>>> {
    let mut out: HashMap<u32, Vec<Range<usize>>> = HashMap::new();
    let mut ranges = ranges.iter().peekable();
    let mut start = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        let end = start + line.trim_end_matches(['\n', '\r']).len();
        while let Some(range) = ranges.peek() {
            if range.start >= start + line.len() {
                break;
            }
            let (from, to) = (range.start.max(start), range.end.min(end));
            if from < to {
                out.entry(i as u32 + 1)
                    .or_default()
                    .push(from - start..to - start);
            }
            // One that runs on into the next line is met again there.
            if range.end > start + line.len() {
                break;
            }
            ranges.next();
        }
        start += line.len();
    }
    out
}

fn tag(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Context => "context",
        LineKind::Added => "added",
        LineKind::Removed => "removed",
    }
}

#[derive(Default)]
pub struct Diff {
    file: Option<FileDiff>,
    folds: Vec<Fold>,
    marks: Marks,
    changes: Vec<Change>,
    /// The two texts compared and the note's, which edits are worked out from.
    sides: [Arc<str>; 3],
    /// The block last pointed at, worked out again when the diff is.
    pointed: Option<Block>,
    /// Old lines shown inside a gap, so that a change put back leaves nothing out of sight.
    kept: HashSet<u32>,
    /// How many lines come before what is compared, on each side, when it is only a passage.
    above: [u32; 2],
}

impl Diff {
    /// Shows `file`. The same diff as before keeps the gaps opened in it.
    pub fn set(&mut self, file: FileDiff) {
        if self.file.as_ref() != Some(&file) {
            self.folds = vec![Fold::default(); file.hunks.len() + 1];
            self.kept = HashSet::new();
            self.file = Some(file);
        }
        self.marks = Marks::default();
        self.changes = Vec::new();
    }

    /// Numbers the lines from where the compared texts start in their notes.
    pub fn number_from(&mut self, above: [u32; 2]) {
        self.above = above;
    }

    /// Takes the texts of the diff just set, `base` and `shown`, and the note's text `now`.
    pub fn compare(&mut self, base: &str, shown: &str, now: Arc<str>) {
        let blocks = self.file.as_ref().map(blocks).unwrap_or_default();
        self.changes = blocks
            .into_iter()
            .map(|block| Change { block, edit: None })
            .collect();
        self.sides = [base.into(), shown.into(), now];
        let under = self.pointed.as_ref();
        if let Some(at) = self.changes.iter().position(|c| under == Some(&c.block)) {
            self.point_at(at);
        }
    }

    /// Takes changes found some other way than by the diff's lines, between the same texts
    /// as [`Self::compare`].
    pub fn compare_blocks(&mut self, blocks: Vec<Block>, base: &str, shown: &str, now: Arc<str>) {
        self.changes = blocks
            .into_iter()
            .map(|block| Change { block, edit: None })
            .collect();
        self.sides = [base.into(), shown.into(), now];
        let under = self.pointed.as_ref();
        if let Some(at) = self.changes.iter().position(|c| under == Some(&c.block)) {
            self.point_at(at);
        }
    }

    /// Works out the edit of change `at`, for the pointer or the keyboard on it. Returns it
    /// with its block, if there is one.
    pub fn point_at(&mut self, at: usize) -> Option<(Block, Edit)> {
        let [base, shown, now] = &self.sides;
        let change = self.changes.get_mut(at)?;
        self.pointed = Some(change.block.clone());
        let edit = change.edit.get_or_insert_with(|| {
            let (old, new) = (change.block.old.clone(), change.block.new.clone());
            put_back_lines(base, shown, old, new, now)
        });
        Some((change.block.clone(), edit.clone()?))
    }

    /// The button that puts back change `at`, which is on line `line`. `None` when there is no
    /// such change to put back.
    pub fn button(&self, at: usize, put: PutBack, point: PointAt, k: &Kit) -> Option<El> {
        let change = self.changes.get(at)?;
        let line = change.block.new.start + self.above[1];
        Some(put_button(at, change, line, put, point, k))
    }

    /// Whether the shown diff still has `block`.
    pub fn has(&self, block: &Block) -> bool {
        self.changes.iter().any(|change| change.block == *block)
    }

    /// The old line numbers in sight.
    pub fn visible(&self) -> HashSet<u32> {
        let Some(file) = &self.file else {
            return HashSet::new();
        };
        let lines = file.hunks.iter().flat_map(|hunk| &hunk.lines);
        let mut seen = self.kept.clone();
        seen.extend(lines.filter_map(|line| line.old));
        for (gap, fold) in gaps(file).iter().zip(&self.folds) {
            let (top, bottom) = shown(*fold, gap.len);
            seen.extend(gap.old..gap.old + top);
            seen.extend(gap.old + gap.len - bottom..gap.old + gap.len);
        }
        seen
    }

    /// Keeps the lines of `seen` in sight, in a diff against the same old text.
    pub fn keep_visible(&mut self, seen: HashSet<u32>) {
        self.kept = seen;
    }

    #[cfg(test)]
    pub fn marked(&self) -> (Vec<String>, Vec<String>) {
        let Some(file) = &self.file else {
            return Default::default();
        };
        let lines = file.hunks.iter().flat_map(|hunk| &hunk.lines);
        let line = |side, n| {
            let shown = lines.clone().find(|l| {
                if side == Side::Old {
                    l.old == Some(n)
                } else {
                    l.new == Some(n)
                }
            });
            let text = shown.map(|l| l.text.to_string());
            text.or_else(|| file.side_text_line(side, n).map(str::to_owned))
                .unwrap_or_default()
        };
        let phrases = |side, marks: &HashMap<u32, Vec<Range<usize>>>| {
            let mut numbers: Vec<&u32> = marks.keys().collect();
            numbers.sort();
            numbers
                .into_iter()
                .flat_map(|&n| {
                    let text = line(side, n);
                    marks[&n]
                        .iter()
                        .map(|r| text[r.clone()].to_owned())
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        (
            phrases(Side::Old, &self.marks.old),
            phrases(Side::New, &self.marks.new),
        )
    }

    pub fn file(&self) -> Option<&FileDiff> {
        self.file.as_ref()
    }

    /// Marks phrases, opening the gaps that hide them. Returns the row of the first one.
    pub fn mark(&mut self, marks: Marks) -> Option<String> {
        let file = self.file.as_ref()?;
        for (at, gap) in gaps(file).iter().enumerate() {
            if (gap.new..gap.new + gap.len).any(|n| marks.new.contains_key(&n)) {
                self.folds[at] = Fold {
                    top: gap.len,
                    bottom: 0,
                    expanded: true,
                };
            }
        }
        let first = marks.first(file);
        self.marks = marks;
        first.map(|id| format!("history-diff-text-{id}"))
    }

    pub fn expand(&mut self, index: usize) {
        let Some(file) = &self.file else {
            return;
        };
        let gaps = gaps(file);
        let Some(gap) = gaps.get(index).copied() else {
            return;
        };
        let Some(fold) = self.folds.get_mut(index) else {
            return;
        };
        let len = gap.len;
        // Lines kept in the middle split the gap, which then opens whole.
        if (gap.old..gap.old + len).any(|n| self.kept.contains(&n)) {
            *fold = Fold {
                top: len,
                bottom: 0,
                expanded: true,
            };
            return;
        }
        let (mut top, mut bottom) = shown(*fold, len);
        let hidden = len.saturating_sub(top.saturating_add(bottom));
        if hidden == 0 {
            fold.expanded = true;
            fold.top = len;
            fold.bottom = 0;
            return;
        }
        let step = hidden.min(EXPAND_STEP);
        if index == 0 {
            bottom = bottom.saturating_add(step);
        } else if index + 1 == gaps.len() {
            top = top.saturating_add(step);
        } else if hidden <= 2 * EXPAND_STEP {
            fold.expanded = true;
            fold.top = len;
            fold.bottom = 0;
            return;
        } else {
            top = top.saturating_add(EXPAND_STEP);
            bottom = bottom.saturating_add(EXPAND_STEP);
        }
        if top.saturating_add(bottom) >= len {
            fold.expanded = true;
            fold.top = len;
            fold.bottom = 0;
        } else {
            fold.top = top;
            fold.bottom = bottom;
        }
    }
}

/// Builds the History preview diff view. `show_all` leaves no lines folded. `expand` is the
/// History overlay's handler for a pressed fold row.
pub fn view(
    diff: &Diff,
    show_all: bool,
    theme: &Colors,
    k: &Kit,
    expand: fn(&mut State, usize),
    put: PutBack,
    point: PointAt,
) -> El {
    let mut content = col().key(PREVIEW).w_full();
    if let Some(file) = &diff.file {
        let gaps = gaps(file);
        let above = diff.above;
        let digits = digits(file, above);
        let number_w = digits as f32 * 6.1 + 8.0;
        let palette = Palette::new(theme, k);
        let marks = &diff.marks;
        // The first mark, which is scrolled to, is named.
        let mut first = marks.first(file);
        let mut changes = diff.changes.iter().enumerate();
        for (at, gap) in gaps.iter().enumerate() {
            let fold = diff.folds.get(at).copied().unwrap_or_default();
            let (top, bottom) = if show_all {
                (gap.len, 0)
            } else {
                shown(fold, gap.len)
            };
            let mut hidden = 0;
            let mut folds = 0;
            for i in 0..gap.len {
                let old = gap.old.saturating_add(i);
                let new = gap.new.saturating_add(i);
                if i >= top && i < gap.len.saturating_sub(bottom) && !diff.kept.contains(&old) {
                    hidden += 1;
                    continue;
                }
                if hidden > 0 {
                    content = content.child(fold_row(at, folds, hidden, expand, &palette));
                    (hidden, folds) = (0, folds + 1);
                }
                content = content.child(context_row(
                    file, old, new, above, number_w, marks, &mut first, &palette,
                ));
            }
            if hidden > 0 {
                content = content.child(fold_row(at, folds, hidden, expand, &palette));
            }
            if let Some(hunk) = file.hunks.get(at) {
                let wrapped = wrapped_changes(&hunk.lines);
                let mut lines = hunk.lines.iter().zip(&wrapped).peekable();
                while let Some(&(line, _)) = lines.peek() {
                    let changed = line.kind != LineKind::Context;
                    let mut rows = Vec::new();
                    while let Some((line, wrapped)) =
                        lines.next_if(|(l, _)| (l.kind != LineKind::Context) == changed)
                    {
                        rows.push(line_row(
                            line.kind,
                            line.old,
                            line.new,
                            &line.text,
                            wrapped.as_deref().unwrap_or(&line.changes),
                            above,
                            number_w,
                            marks.of(line.kind, line.old, line.new),
                            &mut first,
                            &palette,
                        ));
                        if !changed {
                            break;
                        }
                    }
                    match changed.then(|| changes.next()).flatten() {
                        Some((index, change)) => {
                            let number = line.new.map(|n| n + above[1]);
                            let number = number.or(line.old.map(|n| n + above[0])).unwrap_or(0);
                            content = content.child(
                                col()
                                    .key(format!("history-block-{}", change.block.old.start))
                                    .w_full()
                                    .hover_group()
                                    .on_hover_change(move |s: &mut State, inside, _| {
                                        if inside {
                                            point(s, index);
                                        }
                                    })
                                    .children(rows)
                                    .child(put_button(index, change, number, put, point, k)),
                            );
                        }
                        None => content = content.children(rows),
                    }
                }
            }
        }
    }

    col().key(DIFF).w_full().grow(1.0).min_h(0.0).child(
        col()
            .key(DIFF_SCROLL)
            .on_scroll_offset_state(crate::history::tip_scrolled(1))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(content)
            .scroll_bar(k),
    )
}

/// Narrows the highlight where a line was only wrapped or unwrapped, as when `*` is put around a
/// sentence: the word diff marks all of it, though nothing inside changed. `None` keeps Rune's
/// ranges.
pub(crate) fn wrapped_changes(lines: &[Line]) -> Vec<Option<Vec<Range<usize>>>> {
    let mut out = vec![None; lines.len()];
    let run =
        |from: usize, kind: LineKind| lines[from..].iter().take_while(|l| l.kind == kind).count();
    let mut at = 0;
    while at < lines.len() {
        let removed = run(at, LineKind::Removed);
        let added = run(at + removed, LineKind::Added);
        for i in 0..removed.min(added) {
            let (old, new) = (at + i, at + removed + i);
            if let Some([a, b]) = wrapping(&lines[old].text, &lines[new].text) {
                out[old] = Some(a);
                out[new] = Some(b);
            }
        }
        at += (removed + added).max(1);
    }
    out
}

/// The ranges of `old` and `new` outside the text they share, when one holds all of the other and
/// that is most of it.
fn wrapping(old: &str, new: &str) -> Option<[Vec<Range<usize>>; 2]> {
    let (short, long) = if old.len() < new.len() {
        (old, new)
    } else {
        (new, old)
    };
    if short.trim().is_empty() || short.len() * 2 < long.len() {
        return None;
    }
    let start = long.find(short)?;
    let mut outside = vec![0..start, start + short.len()..long.len()];
    outside.retain(|range| !range.is_empty());
    Some(if old.len() < new.len() {
        [Vec::new(), outside]
    } else {
        [outside, Vec::new()]
    })
}

fn gaps(file: &FileDiff) -> Vec<Gap> {
    let max_end = file.old_len().map(|n| u64::from(n) + 1);
    let clamp = |v: u64| v.min(u64::from(u32::MAX)) as u32;
    let (mut old, mut new) = (1u64, 1u64);
    let mut out = Vec::with_capacity(file.hunks.len() + 1);
    for hunk in &file.hunks {
        let first = hunk.first_u64(Side::Old);
        let target = max_end.map_or(first, |limit| first.min(limit));
        out.push(Gap {
            old: clamp(old),
            new: clamp(new),
            len: clamp(target.saturating_sub(old)),
        });
        old = hunk.end_u64(Side::Old);
        new = hunk.end_u64(Side::New);
    }
    let tail = max_end.map(|limit| clamp(limit.saturating_sub(old)));
    out.push(Gap {
        old: clamp(old),
        new: clamp(new),
        len: if file.hunks.is_empty() {
            0
        } else {
            tail.unwrap_or(0)
        },
    });
    out
}

fn shown(fold: Fold, len: u32) -> (u32, u32) {
    if fold.expanded || fold.top.saturating_add(fold.bottom) >= len {
        (len, 0)
    } else {
        (fold.top, fold.bottom)
    }
}

fn digits(file: &FileDiff, above: [u32; 2]) -> usize {
    let mut max = file.old_len().unwrap_or(0).max(file.new_len().unwrap_or(0));
    for hunk in &file.hunks {
        for line in &hunk.lines {
            if let Some(n) = line.old {
                max = max.max(n);
            }
            if let Some(n) = line.new {
                max = max.max(n);
            }
        }
    }
    (max + above[0].max(above[1])).to_string().len().max(1)
}

/// As the editor's find marks its current match.
pub(crate) fn find_colors(k: &Kit) -> FindHighlightColors {
    let mut find = k.find_highlight_colors();
    find.current_bg = k.c.bg_accent.alpha(0.32);
    find.current_ring = Some((k.c.bg_accent, 1.0));
    find
}

/// The fill behind an added word, here and in the formatted view.
pub(crate) fn added_tint(theme: &Colors, dark: bool) -> Color {
    word_tint(theme, theme.status_success, dark)
}

fn word_tint(theme: &Colors, status: Rgba8, dark: bool) -> Color {
    // Colors blend in linear light, which turns a pale tint on a light background grey.
    // Light themes mix in sRGB instead, where the hue holds.
    if dark {
        blend(color(theme.background), color(status), 0.24)
    } else {
        color(mix_srgb(theme.background, status, 0.24))
    }
}

pub(crate) struct Palette {
    pub(crate) ink: Color,
    muted: Color,
    pub(crate) faint: Color,
    added_word: Color,
    added_bar: Color,
    removed_word: Color,
    removed_bar: Color,
    gap: Color,
    pub(crate) find: FindHighlightColors,
    pub(crate) code: TextStyle,
    number: TextStyle,
    small: TextStyle,
}

impl Palette {
    pub(crate) fn new(theme: &Colors, k: &Kit) -> Self {
        let dark = k.dark;
        let bg = color(theme.background);
        let added = color(theme.status_success);
        let removed = color(theme.status_danger);
        let mono = Family::Named(type_scale::FONT_MONO);
        Self {
            ink: color(theme.ink),
            muted: color(theme.muted),
            faint: color(theme.muted).alpha(0.72),
            added_word: added_tint(theme, dark),
            added_bar: added,
            removed_word: word_tint(theme, theme.status_danger, dark),
            removed_bar: removed,
            gap: blend(bg, color(theme.ink), 0.04),
            find: find_colors(k),
            code: TextStyle::new(CODE_SIZE, 400.0).family(mono).lh(LINE_H),
            number: TextStyle::new(NUMBER_SIZE, 400.0).family(mono).lh(LINE_H),
            small: TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(14.0),
        }
    }
}

fn mix_srgb(under: Rgba8, top: Rgba8, amount: f32) -> Rgba8 {
    let a = f32::from(top.a) / 255.0 * amount;
    let mix = |under: u8, top: u8| {
        (f32::from(under) + (f32::from(top) - f32::from(under)) * a).round() as u8
    };
    Rgba8 {
        r: mix(under.r, top.r),
        g: mix(under.g, top.g),
        b: mix(under.b, top.b),
        a: 255,
    }
}

pub(crate) fn blend(under: Color, top: Color, amount: f32) -> Color {
    let a = top.a * amount;
    let mix = |under: f32, top: f32| under + (top - under) * a;
    Color {
        r: mix(under.r, top.r),
        g: mix(under.g, top.g),
        b: mix(under.b, top.b),
        a: 1.0,
    }
}

fn context_row(
    file: &FileDiff,
    old: u32,
    new: u32,
    above: [u32; 2],
    number_w: f32,
    marks: &Marks,
    first: &mut Option<String>,
    palette: &Palette,
) -> El {
    let text = file
        .context_line(old, new)
        .or_else(|| file.side_text_line(Side::Old, old))
        .or_else(|| file.side_text_line(Side::New, new))
        .unwrap_or("");
    line_row(
        LineKind::Context,
        Some(old),
        Some(new),
        text,
        &[],
        above,
        number_w,
        marks.of(LineKind::Context, Some(old), Some(new)),
        first,
        palette,
    )
}

#[allow(clippy::too_many_arguments)]
fn line_row(
    kind: LineKind,
    old: Option<u32>,
    new: Option<u32>,
    line_text: &str,
    changes: &[Range<usize>],
    above: [u32; 2],
    number_w: f32,
    marked: &[Range<usize>],
    first: &mut Option<String>,
    palette: &Palette,
) -> El {
    let number = match kind {
        LineKind::Context => new.or(old),
        LineKind::Added => new,
        LineKind::Removed => old,
    };
    let id = format!("{}-{}", tag(kind), number.unwrap_or(0));
    let (word_fill, bar_fill, number_color) = match kind {
        LineKind::Context => (None, None, palette.faint),
        LineKind::Added => (
            Some(palette.added_word),
            Some(palette.added_bar),
            palette.added_bar,
        ),
        LineKind::Removed => (
            Some(palette.removed_word),
            Some(palette.removed_bar),
            palette.removed_bar,
        ),
    };
    let bar = col().w(BAR_W).self_stretch().a11y_hidden();
    let bar = match bar_fill {
        Some(fill) => bar.fill(fill),
        None => bar,
    };
    let mut line_row = row()
        .key(format!("history-diff-line-{id}"))
        .role("listitem")
        .w_full()
        .min_h(LINE_H)
        .items_stretch()
        .child(bar)
        .child(number_cell(
            format!("history-diff-old-{id}"),
            old.map(|n| n + above[0]),
            number_w,
            number_color,
            palette,
        ))
        .child(number_cell(
            format!("history-diff-new-{id}"),
            new.map(|n| n + above[1]),
            number_w,
            number_color,
            palette,
        ));

    let (shown, ranges) = expand_tabs(line_text, changes);
    let (_, marked) = expand_tabs(line_text, marked);
    let named = first.as_ref() == Some(&id);
    if named {
        *first = None;
    }
    let mut code = text(shown.clone())
        .key(format!("history-diff-text-{id}"))
        .font(palette.code)
        .color(palette.ink)
        .w_full()
        .wrap_anywhere();
    let mut highlights = Vec::new();
    if let Some(word_fill) = word_fill {
        highlights.extend(ranges.into_iter().map(|range| {
            TextHighlight::new(range, word_fill)
                .pad(0.0)
                .vpad(0.0)
                .radius(2.0)
        }));
    }
    // A found phrase is ringed over the word tints.
    for (i, range) in marked.into_iter().enumerate() {
        let highlight = palette.find.highlight(range, true).pad(0.0);
        highlights.push(if named && i == 0 {
            highlight.key(MATCH)
        } else {
            highlight
        });
    }
    if !highlights.is_empty() {
        code = code.text_highlights(highlights);
    }
    line_row = line_row.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .self_stretch()
            .pl(6.0)
            .pr(PUT_W)
            .child(code),
    );
    line_row
}

/// The button on a changed block, shown while the pointer or the keyboard is on it.
fn put_button(
    index: usize,
    change: &Change,
    line: u32,
    put: PutBack,
    point: PointAt,
    k: &Kit,
) -> El {
    let usable = !matches!(change.edit, Some(None));
    let help = if usable {
        "Put this back"
    } else {
        "This part changed again since"
    };
    let button = row()
        .key(format!(
            "history-put-back-{}-{}",
            change.block.old.start, change.block.new.start
        ))
        .role("button")
        .label(format!("Put this back, line {line}"))
        .focusable(true)
        .press_on_return()
        .size(20.0, LINE_H)
        .pin(None, Some(0.0), Some(4.0), None)
        .center()
        .radius(4.0)
        .group_opacity(0.0, 1.0)
        .help(help)
        .on_focus_within_change(move |s: &mut State, inside, _| {
            if inside {
                point(s, index);
            }
        })
        .child(
            icon(&icons::UNDO_2, 13.0)
                .color(if usable {
                    k.c.icon_base
                } else {
                    k.c.icon_base.alpha(0.35)
                })
                .a11y_hidden(),
        );
    if usable {
        button
            .hover(k.c.hover)
            .press_fill(k.c.pressed)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut State, tx: &mut Tx| put(s, index, tx))
    } else {
        // It still takes Return, which would otherwise go to the panel's default button.
        button.aria_disabled(true).on_press(|_: &mut State| {})
    }
}

pub(crate) fn number_cell(
    key: String,
    number: Option<u32>,
    width: f32,
    color: Color,
    palette: &Palette,
) -> El {
    let mut cell = row()
        .key(key)
        .w(width)
        .min_h(LINE_H)
        .self_stretch()
        .justify_end()
        .pr(3.0)
        .a11y_hidden();
    if let Some(n) = number {
        cell = cell.child(text(n.to_string()).font(palette.number).color(color));
    }
    cell
}

/// The row standing for `hidden` lines of `gap`, the `nth` such row in it.
fn fold_row(
    gap: usize,
    nth: usize,
    hidden: u32,
    expand: fn(&mut State, usize),
    palette: &Palette,
) -> El {
    let label = if hidden == 1 {
        "1 unmodified line".to_owned()
    } else {
        format!("{hidden} unmodified lines")
    };
    row()
        .key(match nth {
            0 => format!("history-diff-gap-{gap}"),
            n => format!("history-diff-gap-{gap}-{n}"),
        })
        .role("button")
        .label(format!("Show {label}"))
        .w_full()
        .h(GAP_H)
        .fill(palette.gap)
        .gap(5.0)
        .pl(10.0)
        .center_y()
        .on_press(move |s: &mut State, _tx: &mut Tx| expand(s, gap))
        .child(icon(&icons::CHEVRONS_UP_DOWN, 12.0).color(palette.muted))
        .child(text(label).font(palette.small).color(palette.muted))
}

fn expand_tabs(text: &str, changes: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    if text.contains('\t') {
        let mut shown = String::with_capacity(text.len() + 8);
        let mut shifts: Vec<Shift> = Vec::new();
        let mut col = 0usize;
        for (i, ch) in text.char_indices() {
            shown.push(ch);
            col += 1;
            let start = shown.len();
            let mut is_tab = false;
            if ch == '\t' {
                let pad = 3 - (col - 1) % 4;
                shown.extend(std::iter::repeat_n(' ', pad));
                col += pad;
                is_tab = true;
            }
            if shown.len() > start {
                let prev_total = shifts.last().map_or(0, |s| s.total);
                shifts.push(Shift {
                    raw_after: i + ch.len_utf8(),
                    prev_total,
                    total: prev_total + shown.len() - start,
                    include_at_end: is_tab,
                });
            }
        }
        let shift_start = |b: usize| {
            let n = shifts.partition_point(|s| s.raw_after <= b);
            if n == 0 { b } else { b + shifts[n - 1].total }
        };
        let shift_end = |b: usize| {
            let n = shifts.partition_point(|s| s.raw_after <= b);
            if n == 0 {
                b
            } else {
                let s = &shifts[n - 1];
                let added = if s.raw_after == b && !s.include_at_end {
                    s.prev_total
                } else {
                    s.total
                };
                b + added
            }
        };
        let mapped = changes
            .iter()
            .filter_map(|range| clamp_range(text, range.clone()))
            .filter_map(|range| {
                let mapped = shift_start(range.start)..shift_end(range.end);
                clamp_range(&shown, mapped)
            })
            .collect();
        return (shown, mapped);
    }
    let mapped = changes
        .iter()
        .filter_map(|range| clamp_range(text, range.clone()))
        .collect();
    (text.to_owned(), mapped)
}

struct Shift {
    raw_after: usize,
    prev_total: usize,
    total: usize,
    include_at_end: bool,
}

fn clamp_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    if range.start >= range.end || range.start >= text.len() {
        return None;
    }
    let mut start = range.start.min(text.len());
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = range.end.min(text.len());
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    (start < end).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::wrapping;

    #[test]
    fn a_wrapped_line_marks_only_what_wraps_it() {
        assert_eq!(
            wrapping("*A joy?*", "A joy?"),
            Some([vec![0..1, 7..8], vec![]])
        );
        assert_eq!(wrapping("title", "## title"), Some([vec![], vec![0..3]]));
        assert_eq!(wrapping("made friends", "made wars"), None);
        assert_eq!(wrapping("a", "a whole new sentence"), None);
    }
}
