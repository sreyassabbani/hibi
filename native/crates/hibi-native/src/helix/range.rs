//! Helix's selections: ranges between grapheme boundaries whose cursor is a character, not a gap
//! between two (`helix-core/src/selection.rs`).
use rune::{Caret, TextEdit};

use crate::modes::{next_grapheme, prev_grapheme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub anchor: usize,
    pub head: usize,
}

impl Range {
    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    pub fn point(at: usize) -> Self {
        Self::new(at, at)
    }

    pub fn from(self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn to(self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn forward(self) -> bool {
        self.head >= self.anchor
    }

    /// The same text, with the cursor at its end if `forward`.
    pub fn directed(self, forward: bool) -> Self {
        if forward {
            Self::new(self.from(), self.to())
        } else {
            Self::new(self.to(), self.from())
        }
    }

    /// The start of the character the cursor is on.
    pub fn cursor(self, text: &str) -> usize {
        if self.head > self.anchor {
            prev_grapheme(text, self.head)
        } else {
            self.head
        }
    }

    /// A range covers at least a character, except at the very end.
    pub fn widen(self, text: &str) -> Self {
        if self.anchor == self.head {
            Self::new(self.anchor, next_grapheme(text, self.head))
        } else {
            self
        }
    }

    /// Moves the cursor onto the character at `at`, keeping the anchor's character selected
    /// when `extend`ing.
    pub fn put_cursor(self, text: &str, at: usize, extend: bool) -> Self {
        if !extend {
            return Self::point(at);
        }
        let anchor = if self.head >= self.anchor && at < self.anchor {
            next_grapheme(text, self.anchor)
        } else if self.head < self.anchor && at >= self.anchor {
            prev_grapheme(text, self.anchor)
        } else {
            self.anchor
        };
        if anchor <= at {
            Self::new(anchor, next_grapheme(text, at))
        } else {
            Self::new(anchor, at)
        }
    }
}

/// Every selection in document order, and which is the primary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub ranges: Vec<Range>,
    pub primary: usize,
}

impl Selection {
    pub fn single(range: Range) -> Self {
        Self {
            ranges: vec![range],
            primary: 0,
        }
    }

    /// Sorts, and merges the ranges that overlap.
    pub fn new(ranges: Vec<Range>, primary: usize) -> Self {
        let mut ordered: Vec<(Range, bool)> = ranges
            .into_iter()
            .enumerate()
            .map(|(i, r)| (r, i == primary))
            .collect();
        ordered.sort_by_key(|(r, _)| (r.from(), r.to()));
        let mut merged: Vec<(Range, bool)> = Vec::with_capacity(ordered.len());
        for (range, primary) in ordered {
            match merged.last_mut() {
                Some((last, was))
                    if range.from() == last.from()
                        || (last.to() > range.from() && range.to() > last.from()) =>
                {
                    let forward = if primary { range } else { *last }.forward();
                    let to = last.to().max(range.to());
                    *last = Range::new(last.from(), to).directed(forward);
                    *was |= primary;
                }
                _ => merged.push((range, primary)),
            }
        }
        let primary = merged.iter().position(|(_, p)| *p).unwrap_or(0);
        Self {
            ranges: merged.into_iter().map(|(r, _)| r).collect(),
            primary,
        }
    }

    pub fn read(edit: &TextEdit) -> Self {
        let ranges = edit
            .carets()
            .into_iter()
            .map(|c| Range::new(c.anchor, c.focus).widen(&edit.text))
            .collect();
        Self::new(ranges, 0)
    }

    pub fn write(&self, edit: &mut TextEdit) {
        let caret = |r: &Range| Caret::selection(r.anchor, r.head);
        let others = self
            .ranges
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != self.primary)
            .map(|(_, r)| caret(r));
        edit.set_carets(caret(&self.ranges[self.primary]), others);
    }

    pub fn primary(&self) -> Range {
        self.ranges[self.primary]
    }

    /// Changes each range, then widens and merges them.
    pub fn map(&self, text: &str, mut change: impl FnMut(Range) -> Range) -> Self {
        let ranges = self
            .ranges
            .iter()
            .map(|&r| change(r).widen(text))
            .collect();
        Self::new(ranges, self.primary)
    }
}
