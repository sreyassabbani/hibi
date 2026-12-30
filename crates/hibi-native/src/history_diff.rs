//! The compact, headerless diff History shows beside its list.
//!
//! The diff data is Rune's [`FileDiff`]; only the rendering is local so the preview can keep
//! narrow line-number gutters, tighter rows and small fold buttons. All colors come from the
//! active Hibi colorscheme.

use std::ops::Range;

use hibi_theme::{Colors, type_scale};
use rune::{Color, El, Family, ScrollSpec, TextHighlight, TextStyle, Tx, col, icon, row, text};
use rune_kit::diff::{FileDiff, Line, LineKind, Side};
use rune_kit::{Kit, ScrollBar};

use crate::{SANS, State, color, icons};

const DIFF: &str = "history-diff";
const DIFF_SCROLL: &str = "history-diff/scroll";
const PREVIEW: &str = "history-preview";

const LINE_H: f32 = 18.0;
const GAP_H: f32 = 21.0;
const BAR_W: f32 = 3.0;
const CODE_SIZE: f32 = 12.0;
const NUMBER_SIZE: f32 = 11.0;
const EXPAND_STEP: u32 = 20;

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

#[derive(Default)]
pub struct Diff {
    file: Option<FileDiff>,
    folds: Vec<Fold>,
}

impl Diff {
    pub fn clear(&mut self) {
        self.file = None;
        self.folds.clear();
    }

    pub fn set(&mut self, file: FileDiff) {
        self.folds = vec![Fold::default(); file.hunks.len() + 1];
        self.file = Some(file);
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
) -> El {
    let mut content = col().key(PREVIEW).w_full();
    if let Some(file) = &diff.file {
        let gaps = gaps(file);
        let digits = digits(file);
        let number_w = digits as f32 * 6.1 + 8.0;
        let palette = Palette::new(theme, k);
        for (at, gap) in gaps.iter().enumerate() {
            let fold = diff.folds.get(at).copied().unwrap_or_default();
            let (top, bottom) = if show_all {
                (gap.len, 0)
            } else {
                shown(fold, gap.len)
            };
            let hidden = gap.len.saturating_sub(top.saturating_add(bottom));
            for i in 0..top {
                let old = gap.old.saturating_add(i);
                let new = gap.new.saturating_add(i);
                content = content.child(context_row(file, old, new, number_w, &palette));
            }
            if hidden > 0 {
                content = content.child(fold_row(at, hidden, expand, &palette));
            }
            for i in (gap.len.saturating_sub(bottom))..gap.len {
                let old = gap.old.saturating_add(i);
                let new = gap.new.saturating_add(i);
                content = content.child(context_row(file, old, new, number_w, &palette));
            }
            if let Some(hunk) = file.hunks.get(at) {
                let wrapped = wrapped_changes(&hunk.lines);
                for (line, wrapped) in hunk.lines.iter().zip(&wrapped) {
                    content = content.child(line_row(
                        line.kind,
                        line.old,
                        line.new,
                        &line.text,
                        wrapped.as_deref().unwrap_or(&line.changes),
                        number_w,
                        &palette,
                    ));
                }
            }
        }
    }

    col().key(DIFF).w_full().grow(1.0).min_h(0.0).child(
        col()
            .key(DIFF_SCROLL)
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
fn wrapped_changes(lines: &[Line]) -> Vec<Option<Vec<Range<usize>>>> {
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

fn digits(file: &FileDiff) -> usize {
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
    max.to_string().len().max(1)
}

struct Palette {
    bg: Color,
    ink: Color,
    muted: Color,
    faint: Color,
    added_word: Color,
    added_bar: Color,
    removed_word: Color,
    removed_bar: Color,
    gap: Color,
    code: TextStyle,
    number: TextStyle,
    small: TextStyle,
}

impl Palette {
    fn new(theme: &Colors, k: &Kit) -> Self {
        let dark = k.dark;
        let bg = color(theme.background);
        let added = color(theme.status_success);
        let removed = color(theme.status_danger);
        let mono = Family::Named(type_scale::FONT_MONO);
        Self {
            bg,
            ink: color(theme.ink),
            muted: color(theme.muted),
            faint: color(theme.muted).alpha(0.72),
            added_word: blend(bg, added, if dark { 0.24 } else { 0.18 }),
            added_bar: added,
            removed_word: blend(bg, removed, if dark { 0.24 } else { 0.18 }),
            removed_bar: removed,
            gap: blend(bg, color(theme.ink), 0.04),
            code: TextStyle::new(CODE_SIZE, 400.0).family(mono).lh(LINE_H),
            number: TextStyle::new(NUMBER_SIZE, 400.0).family(mono).lh(LINE_H),
            small: TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(14.0),
        }
    }
}

fn blend(under: Color, top: Color, amount: f32) -> Color {
    let a = top.a * amount;
    let mix = |under: f32, top: f32| under + (top - under) * a;
    Color {
        r: mix(under.r, top.r),
        g: mix(under.g, top.g),
        b: mix(under.b, top.b),
        a: 1.0,
    }
}

fn context_row(file: &FileDiff, old: u32, new: u32, number_w: f32, palette: &Palette) -> El {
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
        number_w,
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
    number_w: f32,
    palette: &Palette,
) -> El {
    let (tag, number) = match kind {
        LineKind::Context => ("context", new.or(old).unwrap_or(0)),
        LineKind::Added => ("added", new.unwrap_or(0)),
        LineKind::Removed => ("removed", old.unwrap_or(0)),
    };
    let id = format!("{tag}-{number}");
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
            old,
            number_w,
            number_color,
            palette,
        ))
        .child(number_cell(
            format!("history-diff-new-{id}"),
            new,
            number_w,
            number_color,
            palette,
        ));

    let (shown, ranges) = expand_tabs(line_text, changes);
    let mut code = text(shown.clone())
        .font(palette.code)
        .color(palette.ink)
        .w_full()
        .wrap_anywhere();
    if let Some(word_fill) = word_fill
        && !ranges.is_empty()
    {
        let highlights = ranges.into_iter().map(|range| {
            TextHighlight::new(range, word_fill)
                .pad(0.0)
                .vpad(0.0)
                .radius(2.0)
        });
        code = code.text_highlights(highlights);
    }
    line_row = line_row.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .self_stretch()
            .pl(6.0)
            .pr(8.0)
            .child(code),
    );
    line_row
}

fn number_cell(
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

fn fold_row(gap: usize, hidden: u32, expand: fn(&mut State, usize), palette: &Palette) -> El {
    let label = if hidden == 1 {
        "1 unmodified line".to_owned()
    } else {
        format!("{hidden} unmodified lines")
    };
    row()
        .key(format!("history-diff-gap-{gap}"))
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
