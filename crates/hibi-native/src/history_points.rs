//! What the History list shows: points to return to, saved versions, step summaries and the
//! changes returning would make. As `history-points.ts` in Electron.

use std::collections::{HashMap, HashSet};

use crate::undo_tree::{Hunk, LARGE, PAUSE, TYPING, Tree};

/// Points this close together, in UTF-16 units, merge.
const TINY: usize = 20;
const HOUR: u64 = 60 * 60 * 1000;
const DAY: u64 = 24 * HOUR;
const POINTS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Oldest,
    Stopped,
    Branched,
    Paused,
    BeforeLarge,
    Typing,
}

impl Reason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Oldest => "Oldest kept text",
            Self::Stopped => "Before undo",
            Self::Branched => "Where edits branched",
            Self::Paused => "Pause",
            Self::BeforeLarge => "Before a large edit",
            Self::Typing => "While typing",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub step: Option<usize>,
    pub time: u64,
    pub reason: Reason,
}

/// The steps that leave from each state, oldest first. Slot 0 is the oldest state.
pub fn children(tree: &Tree) -> Vec<Vec<usize>> {
    let mut children = vec![Vec::new(); tree.steps.len() + 1];
    for (i, step) in tree.steps.iter().enumerate() {
        children[slot(step.parent)].push(i);
    }
    children
}

pub fn slot(step: Option<usize>) -> usize {
    step.map_or(0, |i| i + 1)
}

fn time_of(tree: &Tree, children: &[Vec<usize>], step: Option<usize>) -> u64 {
    match step {
        Some(i) => tree.steps[i].time,
        None => children[0].first().map_or(0, |&i| tree.steps[i].started),
    }
}

/// Why each state is a point, before points merge.
fn reasons(tree: &Tree, children: &[Vec<usize>]) -> HashMap<Option<usize>, Reason> {
    let mut reasons = HashMap::from([(None, Reason::Oldest)]);
    for i in 0..tree.steps.len() {
        let next = &children[i + 1];
        if next.is_empty() {
            reasons.insert(Some(i), Reason::Stopped);
        } else if next.len() > 1 {
            reasons.insert(Some(i), Reason::Branched);
        } else if tree.steps[next[0]]
            .started
            .saturating_sub(tree.steps[i].time)
            >= PAUSE
        {
            reasons.insert(Some(i), Reason::Paused);
        }
    }
    // The state before a large edit, as a paste or a replace.
    for step in &tree.steps {
        if step.operations == 1 && step.change.units() >= LARGE {
            reasons.entry(step.parent).or_insert(Reason::BeforeLarge);
        }
    }
    // Steady typing gets a point every few minutes.
    let mut last = HashMap::from([(None, time_of(tree, children, None))]);
    for (i, step) in tree.steps.iter().enumerate() {
        let at = Some(i);
        if !reasons.contains_key(&at) && step.time.saturating_sub(last[&step.parent]) >= TYPING {
            reasons.insert(at, Reason::Typing);
        }
        let marked = if reasons.contains_key(&at) {
            step.time
        } else {
            last[&step.parent]
        };
        last.insert(at, marked);
    }
    reasons
}

/// Past a day, the newest an hour; past a week, the newest a day, on the local clock and
/// calendar. Ask newest first.
struct Thinning {
    now: u64,
    taken: HashSet<(i32, i32, i32)>,
}

impl Thinning {
    fn new(now: u64) -> Self {
        Self {
            now,
            taken: HashSet::new(),
        }
    }

    fn keep(&mut self, time: u64) -> bool {
        let age = self.now.saturating_sub(time);
        if age <= DAY {
            return true;
        }
        let date = local(time);
        let hour = if age > 7 * DAY { -1 } else { date.tm_hour };
        self.taken.insert((date.tm_year, date.tm_yday, hour))
    }
}

/// The points a note's history can go back to, newest first. States saved since
/// `versions_since`, the oldest saved version still kept, are listed as those versions.
pub fn points(tree: &Tree, now: u64, versions_since: u64) -> Vec<Point> {
    if tree.steps.is_empty() {
        return Vec::new();
    }
    let children = children(tree);
    let saved: HashSet<Option<usize>> = std::iter::once((None, tree.root_saved))
        .chain(
            tree.steps
                .iter()
                .enumerate()
                .map(|(i, s)| (Some(i), s.saved)),
        )
        .filter(|(_, time)| time.is_some_and(|t| t >= versions_since))
        .map(|(step, _)| step)
        .collect();
    let reasons = reasons(tree, &children);
    // From the newest, a point a few characters from the one after it merges into it.
    let mut kept = HashSet::new();
    for at in (0..=tree.steps.len()).rev() {
        let step = at.checked_sub(1);
        if saved.contains(&step) {
            kept.insert(step);
        }
        if !reasons.contains_key(&step) || kept.contains(&step) {
            continue;
        }
        // An undone tip a few characters from the point before it merges into it.
        if step != tree.current && children[at].is_empty() {
            let mut units = 0;
            let mut from = step;
            while let Some(i) = from {
                units += tree.steps[i].change.units();
                from = tree.steps[i].parent;
                if reasons.contains_key(&from) || saved.contains(&from) {
                    break;
                }
            }
            if units < TINY {
                continue;
            }
        }
        let (mut after, mut distance) = (0, 0);
        let mut walk = vec![(step, 0)];
        while let Some((from, units)) = walk.pop() {
            for &child in &children[slot(from)] {
                let total = units + tree.steps[child].change.units();
                if kept.contains(&Some(child)) {
                    after += 1;
                    distance = total;
                } else {
                    walk.push((Some(child), total));
                }
            }
        }
        if after != 1 || distance >= TINY {
            kept.insert(step);
        }
    }
    // An empty start holds no text to go back to. All steps still reaches it.
    let empty = tree.text_of(None).is_some_and(|text| text.is_empty());
    let mut points: Vec<Point> = kept
        .into_iter()
        .filter(|&s| s != tree.current && !saved.contains(&s) && !(s.is_none() && empty))
        .map(|step| Point {
            step,
            time: time_of(tree, &children, step),
            reason: reasons[&step],
        })
        .collect();
    points.sort_by(|a, b| b.time.cmp(&a.time).then(slot(b.step).cmp(&slot(a.step))));
    let mut thinning = Thinning::new(now);
    points.retain(|p| thinning.keep(p.time));
    points.truncate(POINTS);
    points
}

/// A saved version as the list chooses among them.
#[derive(Clone, Copy, Debug)]
pub struct Saved {
    pub time: u64,
    pub automatic: bool,
}

/// Which of `versions`, newest first, the list shows beside `points`. Every save the user
/// asked for, the newest version and the oldest one show; other autosaved versions thin as
/// points do.
pub fn shown(versions: &[Saved], now: u64, tree: &Tree, points: &[u64]) -> Vec<bool> {
    let mut holding = vec![false; versions.len()];
    if let Some(last) = versions.len().checked_sub(1) {
        holding[0] = true;
        holding[last] = true;
    }
    if !tree.steps.is_empty() {
        let children = children(tree);
        let reasons = reasons(tree, &children);
        for (i, step) in tree.steps.iter().enumerate() {
            if let Some(time) = step.saved
                && reasons.contains_key(&Some(i))
                && let Some(at) = versions.iter().position(|v| v.time <= time)
            {
                holding[at] = true;
            }
        }
    }
    let mut listed: Vec<u64> = points.to_vec();
    listed.extend(
        versions
            .iter()
            .zip(&holding)
            .filter(|(v, held)| !v.automatic || **held)
            .map(|(v, _)| v.time),
    );
    let mut thinning = Thinning::new(now);
    let mut shown = Vec::with_capacity(versions.len());
    for (i, version) in versions.iter().enumerate() {
        let show = if !version.automatic {
            true
        } else if holding[i] {
            thinning.keep(version.time)
        } else if now.saturating_sub(version.time) <= DAY {
            let crowded = listed.iter().any(|t| t.abs_diff(version.time) < TYPING);
            if !crowded {
                listed.push(version.time);
            }
            !crowded && thinning.keep(version.time)
        } else {
            let merges = i > 0 && versions[i - 1].time.saturating_sub(version.time) < PAUSE;
            !merges && thinning.keep(version.time)
        };
        // The oldest text is always there to go back to.
        shown.push(show || i + 1 == versions.len());
    }
    shown
}

fn words(text: &str) -> usize {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .count()
}

/// Words the steps from one state to another added and removed, and the first line changed.
pub fn summary(tree: &Tree, from: Option<usize>, to: Option<usize>) -> String {
    let (undo, redo) = tree.route(from, to);
    let (mut added, mut removed) = (0, 0);
    let mut line = "";
    let changes = undo
        .iter()
        .map(|&i| {
            let c = &tree.steps[i].change;
            (&c.removed, &c.inserted)
        })
        .chain(redo.iter().map(|&i| {
            let c = &tree.steps[i].change;
            (&c.inserted, &c.removed)
        }));
    for (inserted, deleted) in changes {
        added += words(inserted);
        removed += words(deleted);
        if line.is_empty() {
            line = inserted.trim().lines().next().unwrap_or("").trim();
        }
    }
    let count = |n: usize, verb: &str| {
        let s = if n == 1 { "" } else { "s" };
        format!("{n} word{s} {verb}")
    };
    match (added, removed) {
        (0, 0) if line.is_empty() => "Spacing or punctuation".into(),
        (0, 0) => format!("Changed “{}”", line.chars().take(60).collect::<String>()),
        (a, 0) => count(a, "added"),
        (0, r) => count(r, "removed"),
        (a, r) => format!("{}, {}", count(a, "added"), count(r, "removed")),
    }
}

/// A change with the text around it.
#[derive(Debug, PartialEq, Eq)]
pub struct Lines {
    pub before: String,
    pub removed: String,
    pub added: String,
    pub after: String,
}

fn floor(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn shown_part(part: &str) -> String {
    if part.len() > 10_000 {
        format!("{}…", &part[..floor(part, 10_000)])
    } else {
        part.to_owned()
    }
}

/// Each change with the line before it and after it, 300 bytes of each at most.
pub fn change_lines(text: &str, hunks: &[Hunk]) -> Vec<Lines> {
    let start = |at: usize| text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = |at: usize| text[at..].find('\n').map_or(text.len(), |i| at + i);
    hunks
        .iter()
        .filter_map(|h| {
            let removed = text.get(h.from..h.to)?;
            // Two branches that made the same edit replace a span with itself.
            if removed == h.insert {
                return None;
            }
            let before = start(start(h.from).saturating_sub(1));
            let after = end((end(h.to) + 1).min(text.len()));
            Some(Lines {
                before: if h.from - before > 300 {
                    format!("…{}", &text[floor(text, h.from - 300)..h.from])
                } else {
                    text[before..h.from].to_owned()
                },
                removed: shown_part(removed),
                added: shown_part(&h.insert),
                after: if after - h.to > 300 {
                    format!("{}…", &text[h.to..floor(text, h.to + 300)])
                } else {
                    text[h.to..after].to_owned()
                },
            })
        })
        .collect()
}

fn local(time: u64) -> libc::tm {
    let seconds = (time / 1000) as libc::time_t;
    let mut out: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call, and localtime_r keeps neither.
    unsafe { libc::localtime_r(&seconds, &mut out) };
    out
}

fn clock(t: &libc::tm) -> String {
    let hour = match t.tm_hour % 12 {
        0 => 12,
        hour => hour,
    };
    let half = if t.tm_hour < 12 { "AM" } else { "PM" };
    format!("{hour}:{:02}:{:02} {half}", t.tm_min, t.tm_sec)
}

/// A date and time, as `toLocaleString` writes them in US English.
pub fn date_time(time: u64) -> String {
    let t = local(time);
    format!(
        "{}/{}/{}, {}",
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_year + 1900,
        clock(&t)
    )
}

/// A step's time, with its date when it isn't today's.
pub fn step_time(time: u64, now: u64) -> String {
    let (t, today) = (local(time), local(now));
    if (t.tm_year, t.tm_yday) == (today.tm_year, today.tm_yday) {
        clock(&t)
    } else {
        date_time(time)
    }
}
