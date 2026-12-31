//! Where the formatted view marks what a span changed: byte ranges of the shown text, worked out
//! from the same [`FileDiff`] as the line diff, so the two always agree. No UI.

use std::ops::Range;

use rune_kit::diff::{FileDiff, LineKind};

use crate::history_diff::{self, wrapped_changes};
use crate::history_text::{line_range, line_starts};

/// The most of a removal its tooltip repeats, in characters.
const SHORT: usize = 80;

/// Text taken out at one place of the shown text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    /// Where it was, as a byte of the shown text.
    pub at: usize,
    /// What was there.
    pub text: String,
    /// The bytes of the older text it covers, from the first to the last.
    pub old: Range<usize>,
    /// The changed block it belongs to, by place among [`history_diff::blocks`].
    pub block: usize,
}

impl Removal {
    /// What the mark's tooltip says.
    pub fn tip(&self) -> String {
        let words = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        match words.char_indices().nth(SHORT) {
            Some((end, _)) => format!("Removed: {}…", words[..end].trim_end()),
            None => format!("Removed: {words}"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// Bytes of the shown text that are new, each within one line, in order.
    pub added: Vec<Range<usize>>,
    /// What was taken out, in order of place, one for each place.
    pub removed: Vec<Removal>,
    /// The shown bytes of each changed block, by place among [`history_diff::blocks`]. Empty
    /// where the block only removed lines.
    pub blocks: Vec<Range<usize>>,
}

impl Marks {
    /// Moves everything in the shown text along, for text set in front of it.
    pub fn shift(&mut self, by: usize) {
        let moved = |range: &mut Range<usize>| *range = range.start + by..range.end + by;
        self.added.iter_mut().for_each(moved);
        self.blocks.iter_mut().for_each(moved);
        self.removed.iter_mut().for_each(|removal| removal.at += by);
    }
}

/// The marks of the diff `file`, whose newer side is `shown`. `older` is the other side.
pub fn marks(file: &FileDiff, older: &str, shown: &str) -> Marks {
    let (old_starts, new_starts) = (line_starts(older), line_starts(shown));
    let start_of = |starts: &[usize], line: u32| {
        let at = (line as usize).saturating_sub(1);
        starts[at.min(starts.len() - 1)]
    };
    let blocks = history_diff::blocks(file);
    let mut out = Marks {
        blocks: blocks
            .iter()
            .map(|b| line_range(shown, b.new.clone()).unwrap_or(0..0))
            .collect(),
        ..Marks::default()
    };
    let mut block = 0;
    for hunk in &file.hunks {
        let wrapped = wrapped_changes(&hunk.lines);
        let changes = |i: usize| -> &[Range<usize>] {
            wrapped[i].as_deref().unwrap_or(&hunk.lines[i].changes)
        };
        let mut at = 0;
        while at < hunk.lines.len() {
            if hunk.lines[at].kind == LineKind::Context {
                at += 1;
                continue;
            }
            let end = at
                + hunk.lines[at..]
                    .iter()
                    .take_while(|l| l.kind != LineKind::Context)
                    .count();
            let Some(found) = blocks.get(block) else {
                return out;
            };
            // Where a whole removed line goes: before the next line that has a partner, else
            // on the line after the last partner, else where the block's new lines start.
            let partner = |i: usize| {
                hunk.lines[i]
                    .pair
                    .filter(|&j| j < hunk.lines.len())
                    .and_then(|j| hunk.lines[j].new.map(|n| (j, n)))
            };
            let mut after = start_of(&new_starts, found.new.start);
            for i in at..end {
                let line = &hunk.lines[i];
                let pair = partner(i);
                match (line.kind, line.new, line.old) {
                    (LineKind::Added, Some(new), _) => {
                        let from = start_of(&new_starts, new);
                        let text = line.text.trim_end_matches('\r');
                        let ranges = match line.pair {
                            None => vec![0..text.len()],
                            Some(j) => {
                                let other = &hunk.lines[j].text;
                                if changes(i).is_empty() && changes(j).is_empty() {
                                    // Rune compares no words in a very long line.
                                    between(other.trim_end_matches('\r'), text).1
                                } else {
                                    changes(i).to_vec()
                                }
                            }
                        };
                        out.added.extend(
                            ranges
                                .into_iter()
                                .map(|r| {
                                    from + r.start.min(text.len())..from + r.end.min(text.len())
                                })
                                .filter(|r| !r.is_empty()),
                        );
                    }
                    (LineKind::Removed, _, Some(old)) => {
                        let from = start_of(&old_starts, old);
                        let text = line.text.trim_end_matches('\r');
                        let Some((j, new)) = pair else {
                            // The next removed line with a partner stands after this one.
                            let next = (i + 1..end)
                                .filter(|&k| hunk.lines[k].kind == LineKind::Removed)
                                .find_map(partner);
                            let place = next.map_or(after, |(_, n)| start_of(&new_starts, n));
                            push(
                                &mut out.removed,
                                place,
                                text,
                                from..from + text.len(),
                                block,
                            );
                            continue;
                        };
                        let other = hunk.lines[j].text.trim_end_matches('\r');
                        let new_from = start_of(&new_starts, new);
                        let (olds, news) = if changes(i).is_empty() && changes(j).is_empty() {
                            between(text, other)
                        } else {
                            (changes(i).to_vec(), changes(j).to_vec())
                        };
                        let mut gone = 0;
                        for (k, range) in olds.iter().enumerate() {
                            let Some(removed) = text.get(range.clone()) else {
                                continue;
                            };
                            // Where new text took its place, before it; else where the text
                            // around it closed up.
                            let mut place = match news.get(k).or_else(|| news.last()) {
                                Some(new) => new.start,
                                None => range.start.saturating_sub(gone),
                            }
                            .min(other.len());
                            while !other.is_char_boundary(place) {
                                place -= 1;
                            }
                            gone += removed.len();
                            let old = from + range.start..from + range.end;
                            push(&mut out.removed, new_from + place, removed, old, block);
                        }
                        after = shown[new_from..]
                            .find('\n')
                            .map_or(shown.len(), |end| new_from + end + 1);
                    }
                    _ => {}
                }
            }
            block += 1;
            at = end;
        }
    }
    out.added.sort_by_key(|r| r.start);
    // A stable sort keeps what was removed at one place in the order it stood.
    out.removed.sort_by_key(|r| r.at);
    out.removed.dedup_by(|next, first| {
        let same = next.at == first.at;
        if same {
            first.text.push('\n');
            first.text.push_str(&next.text);
            first.old.end = first.old.end.max(next.old.end);
            first.old.start = first.old.start.min(next.old.start);
        }
        same
    });
    out
}

fn push(removed: &mut Vec<Removal>, at: usize, text: &str, old: Range<usize>, block: usize) {
    // Blank lines and spaces taken out leave nothing to name.
    if !text.trim().is_empty() {
        removed.push(Removal {
            at,
            text: text.to_owned(),
            old,
            block,
        });
    }
}

/// What differs between two lines, between the start and the end they share.
fn between(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let head: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let tail: usize = old[head..]
        .chars()
        .rev()
        .zip(new[head..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let side = |len: usize| {
        let range = head..len - tail;
        (!range.is_empty()).then_some(range).into_iter().collect()
    };
    (side(old.len()), side(new.len()))
}

#[cfg(test)]
#[path = "history_marks_tests.rs"]
mod tests;
