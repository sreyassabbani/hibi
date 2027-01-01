//! Finding lost text: the moments where a typed phrase appeared or vanished, and where to mark
//! it in the diff. A moment's text is folded once, the first time it is searched.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use rune_kit::diff::FileDiff;

use super::Target;
use crate::history_diff;
use crate::history_text::{self, Folded, Needle};
use crate::history_timeline::{At, Timeline};

/// Shorter queries only filter what the rows say.
const LEAST: usize = 3;

/// What happened to the phrase in a moment: its count rose or fell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Added,
    Removed,
}

impl Hit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
        }
    }
}

/// What one query found.
#[derive(Default)]
pub struct Found {
    pub needle: Needle,
    pub hits: HashMap<At<Target>, Hit>,
    /// Moments with no text to search.
    pub left_out: usize,
}

#[derive(Default)]
pub(super) struct Find {
    /// Folded texts by moment, with the text each was made of.
    folded: HashMap<At<Target>, (Arc<str>, Folded)>,
    pub(super) found: Found,
}

impl Find {
    fn folded(&mut self, at: At<Target>, text: &Arc<str>) -> &Folded {
        let kept = self
            .folded
            .entry(at)
            .or_insert_with(|| (text.clone(), Folded::new(text)));
        // Now, and a step the undo tree has renumbered, can come to hold another text.
        if !Arc::ptr_eq(&kept.0, text) {
            *kept = (text.clone(), Folded::new(text));
        }
        &kept.1
    }

    /// Finds the moments whose count of the phrase differs from that of the moment before.
    /// `skipped` are the moments with no text there ever was, such as a deletion.
    pub(super) fn search(
        &mut self,
        timeline: &Timeline<Target>,
        query: &str,
        skipped: &HashSet<Target>,
    ) {
        let needle = if query.trim().chars().count() < LEAST {
            Needle::default()
        } else {
            Needle::new(query)
        };
        let mut found = Found {
            needle: needle.clone(),
            ..Found::default()
        };
        if !needle.is_empty() {
            let mut counts: HashMap<At<Target>, usize> = HashMap::new();
            let mut count = |find: &mut Self, at: At<Target>| -> Option<usize> {
                if let Some(&n) = counts.get(&at) {
                    return Some(n);
                }
                let n = find.folded(at, timeline.text(at)?).count(&needle);
                counts.insert(at, n);
                Some(n)
            };
            // Now is compared with the newest text below it.
            let newest = timeline.newest();
            let mut compare =
                |find: &mut Self, at: At<Target>, before: Option<At<Target>>, found: &mut Found| {
                    let was = match before {
                        None => Some(0),
                        Some(before) => count(find, before),
                    };
                    let (Some(is), Some(was)) = (count(find, at), was) else {
                        found.left_out += 1;
                        return;
                    };
                    if is > was {
                        found.hits.insert(at, Hit::Added);
                    } else if is < was {
                        found.hits.insert(at, Hit::Removed);
                    }
                };
            if newest.is_some() {
                compare(self, At::Now, newest, &mut found);
            }
            for moment in timeline.moments() {
                if skipped.contains(&moment.id) {
                    continue;
                }
                let before = timeline.before(moment.id).map(|m| At::Moment(m.id));
                compare(self, At::Moment(moment.id), before, &mut found);
            }
        }
        self.found = found;
    }

    /// Where the phrase is in the text `at`, as byte ranges.
    pub(super) fn ranges(&mut self, at: At<Target>, text: &Arc<str>) -> Vec<Range<usize>> {
        let needle = self.found.needle.clone();
        self.folded(at, text).ranges(&needle).collect()
    }

    /// Where to mark the phrase in the diff of `base` to `shown`, as byte ranges of each: on
    /// the side of a changed block that gained or lost it, as `hit` says, and failing that
    /// wherever it is in what is shown.
    pub(super) fn places(
        &mut self,
        file: &FileDiff,
        base: (Option<At<Target>>, &Arc<str>),
        shown: (At<Target>, &Arc<str>),
        hit: Hit,
    ) -> [Vec<Range<usize>>; 2] {
        let needle = self.found.needle.clone();
        let mut ranges = |at: Option<At<Target>>, text: &Arc<str>| -> Vec<Range<usize>> {
            match at {
                Some(at) => self.folded(at, text).ranges(&needle).collect(),
                None => Vec::new(),
            }
        };
        let (old, new) = (ranges(base.0, base.1), ranges(Some(shown.0), shown.1));
        let overlapping = |all: &[Range<usize>], block: &Range<usize>| -> Vec<Range<usize>> {
            all.iter()
                .filter(|r| r.start < block.end && r.end > block.start)
                .cloned()
                .collect()
        };
        let blocks: Vec<(Range<usize>, Range<usize>)> = history_diff::blocks(file)
            .into_iter()
            .filter_map(|b| history_text::block_ranges(base.1, shown.1, b.old, b.new))
            .collect();
        let (mut in_old, mut in_new) = (Vec::new(), Vec::new());
        for (old_block, new_block) in &blocks {
            let (o, n) = (overlapping(&old, old_block), overlapping(&new, new_block));
            match hit {
                Hit::Added if n.len() > o.len() => in_new.extend(n),
                Hit::Removed if o.len() > n.len() => in_old.extend(o),
                _ => {}
            }
        }
        if in_old.is_empty() && in_new.is_empty() {
            if new.is_empty() {
                in_old = old;
            } else {
                in_new = new;
            }
        }
        [in_old, in_new]
    }
}
