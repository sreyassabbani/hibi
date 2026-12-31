//! Version History as one timeline: Now, Git commits, saved versions and undo points merged
//! into rows, with the span each selection compares. No UI and no `State`; see
//! `docs/history-plan.md`.
//!
//! Build a [`Timeline`] whenever the moments or their texts change. Everything that survives a
//! rebuild (selection, expanded days) is held by id, never by row index.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;
use std::sync::Arc;

use hibi_semantics::{TextCount, count_text};

use crate::history_points::{self as points, Reason};
use crate::status;

/// The hour, local time, at which one day of the list ends and the next begins.
const DAY_STARTS: u32 = 4;

/// A date and time on the local clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// Reads milliseconds since 1970 on a local clock. The app passes [`system_zone`].
pub type Zone = fn(u64) -> Civil;

pub fn system_zone(time: u64) -> Civil {
    let t = points::local(time);
    Civil {
        year: t.tm_year + 1900,
        month: t.tm_mon as u32 + 1,
        day: t.tm_mday as u32,
        hour: t.tm_hour as u32,
        minute: t.tm_min as u32,
    }
}

/// Whether a commit's subject is an automatic backup's, `vault backup: 2026-10-12 15:32:16`.
/// Every other commit is a named moment, whoever wrote it.
pub fn is_automatic(subject: &str) -> bool {
    subject.strip_prefix("vault backup: ").is_some_and(|stamp| {
        stamp.len() == 19
            && stamp
                .bytes()
                .zip("0000-00-00 00:00:00".bytes())
                .all(|(b, like)| {
                    if like == b'0' {
                        b.is_ascii_digit()
                    } else {
                        b == like
                    }
                })
    })
}

/// One text the note had.
#[derive(Clone, Debug)]
pub struct Moment<Id> {
    /// Unique among a timeline's moments, and the same when it is rebuilt.
    pub id: Id,
    /// Milliseconds since 1970. In a built timeline a commit's is never later than that of
    /// the commit Git lists above it.
    pub time: u64,
    /// A commit with a message of its own.
    pub named: bool,
    /// A named moment's row label. For others it is only carried, for tooltips and search.
    pub title: String,
    /// Why an undo point is one.
    pub reason: Option<Reason>,
    /// The short hash.
    pub meta: String,
    /// Author, old path, "deleted", and whatever else the tooltip says.
    pub details: String,
    /// Extra text the filter matches: full hash, path, original message.
    pub search: String,
    /// `None` when it can't be read or isn't loaded.
    pub text: Option<Arc<str>>,
    /// Its text can be read but hasn't been. A span stops here all the same, so that it can
    /// be asked for, where one that can't be read is passed over.
    pub pending: bool,
}

impl<Id> Moment<Id> {
    pub fn new(id: Id, time: u64, text: Option<Arc<str>>) -> Self {
        Self {
            id,
            time,
            named: false,
            title: String::new(),
            reason: None,
            meta: String::new(),
            details: String::new(),
            search: String::new(),
            text,
            pending: false,
        }
    }
}

/// What a timeline is built from.
#[derive(Debug)]
pub struct Input<Id> {
    /// The live buffer, unsaved edits included.
    pub now: Arc<str>,
    /// Saved versions and undo points, in any order.
    pub local: Vec<Moment<Id>>,
    /// Commits in Git's own order, newest first.
    pub commits: Vec<Moment<Id>>,
    /// The commit past the list's limit. It is a base only, never a row.
    pub older: Option<Moment<Id>>,
}

/// A row's identity, which holds across rebuilds and expanding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key<Id> {
    Now,
    /// The day row of the run holding this moment.
    Run(Id),
    /// The row of this moment itself.
    Moment(Id),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Now,
    /// A run of two or more.
    Day {
        edits: usize,
        expanded: bool,
    },
    /// A run of one, which has no children.
    Single,
    Named,
    Child,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row<Id> {
    pub key: Key<Id>,
    pub kind: RowKind,
    /// At the left: a day, a time or a message.
    pub label: String,
    /// At the right: a count, a time, a date or a reason. Empty when there is none.
    pub detail: String,
}

/// Runs that show their children, by any moment in them.
pub type Expanded<Id> = HashSet<Id>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    ThisEdit,
    SinceThen,
}

/// One end of a span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum At<Id> {
    Now,
    Moment(Id),
}

/// What the preview compares: `(base, shown]`, `base` being the older text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span<Id> {
    /// `None` when there is nothing readable before `shown`: compare with an empty text.
    pub base: Option<At<Id>>,
    /// Check [`Timeline::text`]: it is `None` when this row can only show its message.
    pub shown: At<Id>,
}

/// A moment with its place among the others.
struct Entry<Id> {
    moment: Moment<Id>,
    civil: Civil,
    /// The base-only commit.
    hidden: bool,
    /// Index into `groups`. Unused when hidden.
    group: usize,
    words: OnceCell<usize>,
}

/// A named moment, or a run.
struct Group {
    /// Indices into `entries`, newest first. Never empty.
    members: Vec<usize>,
    named: bool,
    day: i64,
}

/// What a key stands for now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stand {
    Now,
    One(usize),
    Run(usize),
}

pub struct Timeline<Id> {
    now: Arc<str>,
    now_words: OnceCell<usize>,
    /// Today's day and year.
    today: (i64, i32),
    /// Newest first, identical neighbors merged. An entry's position is its index plus one;
    /// Now is position 0.
    entries: Vec<Entry<Id>>,
    groups: Vec<Group>,
    /// Entry index by id, merged-away ids pointing at the entry they became.
    ids: HashMap<Id, usize>,
    /// For each entry, the first readable one from it down; one more `None` at the end.
    below: Vec<Option<usize>>,
}

impl<Id: Copy + Eq + Hash> Timeline<Id> {
    pub fn new(input: Input<Id>, clock: u64, zone: Zone) -> Self {
        let today = civil_day(zone(clock));
        let today = (today, date_of(today).0);
        let (sorted, hidden) = sort(input.local, input.commits, input.older);
        let (kept, absorbed) = merge(sorted, hidden);

        let mut entries: Vec<Entry<Id>> = Vec::with_capacity(kept.len());
        let mut groups: Vec<Group> = Vec::new();
        for (moment, hidden) in kept {
            let civil = zone(moment.time);
            let day = civil_day(civil);
            let index = entries.len();
            if !hidden {
                match groups.last_mut() {
                    Some(run) if !moment.named && !run.named && run.day == day => {
                        run.members.push(index);
                    }
                    _ => groups.push(Group {
                        members: vec![index],
                        named: moment.named,
                        day,
                    }),
                }
            }
            entries.push(Entry {
                group: groups.len().saturating_sub(1),
                moment,
                civil,
                hidden,
                words: OnceCell::new(),
            });
        }

        let mut ids: HashMap<Id, usize> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.moment.id, i))
            .collect();
        for (gone, into) in absorbed {
            if let Some(&i) = ids.get(&into) {
                ids.insert(gone, i);
            }
        }

        let mut below = vec![None; entries.len() + 1];
        let mut readable = None;
        for (i, entry) in entries.iter().enumerate().rev() {
            if entry.moment.text.is_some() || entry.moment.pending {
                readable = Some(i);
            }
            below[i] = readable;
        }

        Self {
            now: input.now,
            now_words: OnceCell::new(),
            today,
            entries,
            groups,
            ids,
            below,
        }
    }

    /// The rows to show, Now first.
    pub fn rows(&self, expanded: &Expanded<Id>) -> Vec<Row<Id>> {
        let open: HashSet<usize> = expanded
            .iter()
            .filter_map(|id| self.index(*id))
            .filter(|&i| !self.entries[i].hidden)
            .map(|i| self.entries[i].group)
            .collect();
        let mut rows = vec![Row {
            key: Key::Now,
            kind: RowKind::Now,
            label: "Now".to_owned(),
            detail: String::new(),
        }];
        for (g, group) in self.groups.iter().enumerate() {
            let first = &self.entries[group.members[0]];
            if group.named {
                rows.push(Row {
                    key: Key::Moment(first.moment.id),
                    kind: RowKind::Named,
                    label: first.moment.title.clone(),
                    detail: self.short_date(group.day),
                });
            } else if group.members.len() == 1 {
                rows.push(Row {
                    key: Key::Moment(first.moment.id),
                    kind: RowKind::Single,
                    label: self.day_label(group.day),
                    detail: time_of_day(first.civil),
                });
            } else {
                let edits = group.members.len();
                let expanded = open.contains(&g);
                // The oldest, which new moments are least likely to merge away.
                let anchor = self.entries[group.members[edits - 1]].moment.id;
                rows.push(Row {
                    key: Key::Run(anchor),
                    kind: RowKind::Day { edits, expanded },
                    label: self.day_label(group.day),
                    detail: format!("{edits} edits"),
                });
                if expanded {
                    rows.extend(group.members.iter().map(|&i| {
                        let entry = &self.entries[i];
                        Row {
                            key: Key::Moment(entry.moment.id),
                            kind: RowKind::Child,
                            label: time_of_day(entry.civil),
                            detail: entry
                                .moment
                                .reason
                                .map_or_else(String::new, |r| r.label().to_owned()),
                        }
                    }));
                }
            }
        }
        rows
    }

    /// The row showing `key`. A moment inside a collapsed run is shown by its day row.
    pub fn find(&self, rows: &[Row<Id>], key: Key<Id>) -> Option<usize> {
        let wanted = self.stand(key)?;
        let at = |stand| rows.iter().position(|r| self.stand(r.key) == Some(stand));
        at(wanted).or_else(|| match wanted {
            Stand::One(i) => at(Stand::Run(self.entries[i].group)),
            _ => None,
        })
    }

    /// What is selected on opening: the newest row below Now, or Now alone.
    pub fn opening(&self) -> Key<Id> {
        match self.groups.first() {
            None => Key::Now,
            Some(group) => {
                let oldest = self.entries[group.members[group.members.len() - 1]]
                    .moment
                    .id;
                if group.members.len() == 1 {
                    Key::Moment(oldest)
                } else {
                    Key::Run(oldest)
                }
            }
        }
    }

    /// Expands or collapses the run `key` is, or is in.
    pub fn set_expanded(&self, expanded: &mut Expanded<Id>, key: Key<Id>, open: bool) {
        let (Key::Run(id) | Key::Moment(id)) = key else {
            return;
        };
        let Some(i) = self.index(id).filter(|&i| !self.entries[i].hidden) else {
            return;
        };
        let group = self.entries[i].group;
        if self.groups[group].members.len() < 2 {
            return;
        }
        expanded.retain(|&held| {
            self.index(held)
                .is_none_or(|i| self.entries[i].hidden || self.entries[i].group != group)
        });
        if open {
            let members = &self.groups[group].members;
            expanded.insert(self.entries[members[members.len() - 1]].moment.id);
        }
    }

    /// Expands whatever hides the selected moment, as after new moments joined its day.
    pub fn reveal(&self, expanded: &mut Expanded<Id>, key: Key<Id>) {
        if let Key::Moment(_) = key {
            self.set_expanded(expanded, key, true);
        }
    }

    /// The day row a child row is under, where ← goes.
    pub fn parent(&self, key: Key<Id>) -> Option<Key<Id>> {
        let Stand::One(i) = self.stand(key)? else {
            return None;
        };
        let members = &self.groups[self.entries[i].group].members;
        (members.len() > 1).then(|| Key::Run(self.entries[members[members.len() - 1]].moment.id))
    }

    /// The moment Restore puts back: the row's own, or a day's last. None for Now. It can't
    /// be restored while [`Self::text`] has nothing for it.
    pub fn restore(&self, key: Key<Id>) -> Option<Id> {
        let (newest, _) = self.ends(self.stand(key)?)?;
        Some(self.entries[newest].moment.id)
    }

    /// When the version Restore puts back is from, as its button says it, and in full for the
    /// button's name. A version among several of a day is told apart by its time.
    pub fn restore_dates(&self, key: Key<Id>) -> Option<(String, String)> {
        let stand = self.stand(key)?;
        let (newest, _) = self.ends(stand)?;
        let entry = &self.entries[newest];
        let group = &self.groups[entry.group];
        let date = self.short_date(group.day);
        let full = format!("{date}, {}", time_of_day(entry.civil));
        let child = matches!(stand, Stand::One(_)) && group.members.len() > 1;
        Some((if child { full.clone() } else { date }, full))
    }

    /// The longest of what [`Self::restore_dates`] can show, give or take its digits, so room
    /// can be kept for it.
    pub fn restore_date_shapes(&self) -> impl Iterator<Item = String> {
        self.groups.iter().map(|group| {
            let date = self.short_date(group.day);
            if group.members.len() > 1 {
                format!("{date}, 00:00 PM")
            } else {
                date
            }
        })
    }

    /// What the preview compares. With a `second` row, those two texts whatever the mode;
    /// otherwise `selected` under `mode`. `None` is no span: Now under Since then.
    pub fn span(&self, mode: Mode, selected: Key<Id>, second: Option<Key<Id>>) -> Option<Span<Id>> {
        let first = self.stand(selected)?;
        if let Some(other) = second.and_then(|key| self.stand(key))
            && other != first
        {
            // By position, Now being newest: a day row stands for its last moment.
            let position = |stand| self.ends(stand).map_or(0, |(newest, _)| newest + 1);
            let (a, b) = (position(first), position(other));
            let (newer, older) = (a.min(b), a.max(b));
            return Some(Span {
                base: self.readable_from(older).map(|at| self.at(at)),
                shown: self.at(newer),
            });
        }
        match (mode, self.ends(first)) {
            // The newest readable moment below Now.
            (Mode::ThisEdit, None) => Some(Span {
                base: self.readable_from(1).map(|at| self.at(at)),
                shown: At::Now,
            }),
            (Mode::SinceThen, None) => None,
            (Mode::ThisEdit, Some((newest, oldest))) => Some(Span {
                base: self.readable_from(oldest + 2).map(|at| self.at(at)),
                shown: self.at(newest + 1),
            }),
            (Mode::SinceThen, Some((newest, _))) => Some(Span {
                base: self.readable_from(newest + 1).map(|at| self.at(at)),
                shown: At::Now,
            }),
        }
    }

    /// The visible rows the rail runs beside. Comparing two, it joins them. Otherwise it
    /// covers the rows whose edits the span holds, with any day row between them.
    pub fn rail(
        &self,
        rows: &[Row<Id>],
        mode: Mode,
        selected: Key<Id>,
        second: Option<Key<Id>>,
    ) -> Option<Range<usize>> {
        if let Some(second) = second
            && self.stand(second).is_some()
            && self.stand(second) != self.stand(selected)
        {
            let (a, b) = (self.find(rows, selected)?, self.find(rows, second)?);
            return Some(a.min(b)..a.max(b) + 1);
        }
        let span = self.span(mode, selected, None)?;
        // Positions, newest first: from the shown text down to just above the base.
        let from = self.position(span.shown)?;
        let to = span
            .base
            .and_then(|at| self.position(at))
            .unwrap_or(usize::MAX);
        let held = |i: usize| (from..to).contains(&(i + 1));
        let covered = |row: &Row<Id>| match self.stand(row.key) {
            Some(Stand::Now) => from == 0 && to > 0,
            Some(Stand::One(i)) => held(i),
            Some(Stand::Run(g)) => {
                let mut members = self.groups[g].members.iter();
                if matches!(row.kind, RowKind::Day { expanded: true, .. }) {
                    members.all(|&i| held(i))
                } else {
                    members.any(|&i| held(i))
                }
            }
            None => false,
        };
        let first = rows.iter().position(covered)?;
        let last = rows.iter().rposition(covered)?;
        Some(first..last + 1)
    }

    /// `Oct 12, 3:32 PM → Oct 13, 11:29 PM · 601 words`, the words being the shown text's.
    pub fn caption(&self, span: Span<Id>) -> String {
        let base = span.base.map(|at| self.stamp(at));
        caption(
            base.as_deref(),
            &self.stamp(span.shown),
            self.words(span.shown),
        )
    }

    /// A moment's date and time, as the caption and the filtered list name it.
    pub fn stamp(&self, at: At<Id>) -> String {
        let At::Moment(id) = at else {
            return "Now".to_owned();
        };
        let Some(i) = self.index(id) else {
            return String::new();
        };
        date_and_time(self.entries[i].civil, self.today.1)
    }

    /// `Sun, Mar 2, 2025, 10:00 AM`: a moment's date in full, as tooltips give it.
    pub fn full_date(&self, id: Id) -> String {
        self.index(id).map_or_else(String::new, |i| {
            let civil = self.entries[i].civil;
            // Its own date, also before 4 AM.
            let day = civil_day(Civil { hour: 12, ..civil });
            format!(
                "{}, {} {}, {}, {}",
                weekday(day),
                month(civil.month),
                civil.day,
                civil.year,
                time_of_day(civil)
            )
        })
    }

    /// For a day row, the day in full and the first and last times in it.
    pub fn day_span(&self, key: Key<Id>) -> Option<(String, String)> {
        let Stand::Run(g) = self.stand(key)? else {
            return None;
        };
        let group = &self.groups[g];
        let (year, m, d) = date_of(group.day);
        let day = format!("{}, {} {d}, {year}", weekday(group.day), month(m));
        let (newest, oldest) = self.ends(Stand::Run(g))?;
        let hours = format!(
            "{} – {}",
            time_of_day(self.entries[oldest].civil),
            time_of_day(self.entries[newest].civil)
        );
        Some((day, hours))
    }

    pub fn text(&self, at: At<Id>) -> Option<&Arc<str>> {
        match at {
            At::Now => Some(&self.now),
            At::Moment(id) => self.entries[self.index(id)?].moment.text.as_ref(),
        }
    }

    /// The moment `id` is, or was merged into.
    pub fn moment(&self, id: Id) -> Option<&Moment<Id>> {
        Some(&self.entries[self.index(id)?].moment)
    }

    /// Every moment, newest first, and whether it is only a base and never a row.
    pub fn every(&self) -> impl Iterator<Item = (&Moment<Id>, bool)> {
        self.entries.iter().map(|e| (&e.moment, e.hidden))
    }

    /// Every listed moment, newest first, as a flat (filtered) list shows them.
    pub fn moments(&self) -> impl Iterator<Item = &Moment<Id>> {
        self.entries.iter().filter(|e| !e.hidden).map(|e| &e.moment)
    }

    /// The readable moment before `id`, which its text is compared with.
    pub fn before(&self, id: Id) -> Option<&Moment<Id>> {
        let i = self.index(id)?;
        self.below[i + 1].map(|i| &self.entries[i].moment)
    }

    fn index(&self, id: Id) -> Option<usize> {
        self.ids.get(&id).copied()
    }

    fn position(&self, at: At<Id>) -> Option<usize> {
        match at {
            At::Now => Some(0),
            At::Moment(id) => self.index(id).map(|i| i + 1),
        }
    }

    fn at(&self, position: usize) -> At<Id> {
        match position.checked_sub(1) {
            None => At::Now,
            Some(i) => At::Moment(self.entries[i].moment.id),
        }
    }

    /// The position of the first readable text at `position` or older.
    fn readable_from(&self, position: usize) -> Option<usize> {
        match position.checked_sub(1) {
            None => Some(0),
            Some(i) => self.below.get(i).copied().flatten().map(|i| i + 1),
        }
    }

    fn stand(&self, key: Key<Id>) -> Option<Stand> {
        let listed = |id| self.index(id).filter(|&i| !self.entries[i].hidden);
        match key {
            Key::Now => Some(Stand::Now),
            Key::Moment(id) => listed(id).map(Stand::One),
            Key::Run(id) => listed(id).map(|i| {
                let group = self.entries[i].group;
                if self.groups[group].members.len() > 1 {
                    Stand::Run(group)
                } else {
                    Stand::One(i)
                }
            }),
        }
    }

    /// The newest and oldest entries a row stands for. None for Now.
    fn ends(&self, stand: Stand) -> Option<(usize, usize)> {
        match stand {
            Stand::Now => None,
            Stand::One(i) => Some((i, i)),
            Stand::Run(g) => {
                let members = &self.groups[g].members;
                Some((members[0], members[members.len() - 1]))
            }
        }
    }

    fn words(&self, at: At<Id>) -> Option<usize> {
        let (text, cache) = match at {
            At::Now => (&self.now, &self.now_words),
            At::Moment(id) => {
                let entry = &self.entries[self.index(id)?];
                (entry.moment.text.as_ref()?, &entry.words)
            }
        };
        Some(*cache.get_or_init(|| count_text(text).words))
    }

    fn year(&self, year: i32) -> String {
        year_suffix(year, self.today.1)
    }

    fn day_label(&self, day: i64) -> String {
        match self.today.0 - day {
            0 => "Today".to_owned(),
            1 => "Yesterday".to_owned(),
            _ => {
                let (year, m, d) = date_of(day);
                format!("{}, {} {d}{}", weekday(day), month(m), self.year(year))
            }
        }
    }

    fn short_date(&self, day: i64) -> String {
        match self.today.0 - day {
            0 => "Today".to_owned(),
            1 => "Yesterday".to_owned(),
            _ => {
                let (year, m, d) = date_of(day);
                format!("{} {d}{}", month(m), self.year(year))
            }
        }
    }
}

/// `Oct 12, 3:32 PM`, with the year when it isn't `today`'s.
fn date_and_time(civil: Civil, this_year: i32) -> String {
    let year = year_suffix(civil.year, this_year);
    format!(
        "{} {}{year}, {}",
        month(civil.month),
        civil.day,
        time_of_day(civil)
    )
}

/// [`Timeline::stamp`] for a time that is no moment's, as an undo step's.
pub fn stamp_of(time: u64, clock: u64, zone: Zone) -> String {
    date_and_time(zone(time), zone(clock).year)
}

/// `base → shown · N words`, `base` being `None` where there is nothing older.
pub fn caption(base: Option<&str>, shown: &str, words: Option<usize>) -> String {
    let span = format!("{} → {shown}", base.unwrap_or("Nothing"));
    describe(&span, words)
}

/// `what · N words`.
pub fn describe(what: &str, words: Option<usize>) -> String {
    match words {
        Some(words) => format!("{what} · {}", word_label(words)),
        None => what.to_owned(),
    }
}

/// `, 2025`, or nothing for this year.
fn year_suffix(year: i32, this_year: i32) -> String {
    if year == this_year {
        String::new()
    } else {
        format!(", {year}")
    }
}

/// `1,234 words`, as the status bar words it.
fn word_label(words: usize) -> String {
    let label = status::label(TextCount {
        words,
        characters: 0,
    });
    label.split(" · ").next().unwrap_or_default().to_owned()
}

/// Local moments and commits as one list, newest first, and which one is the base only.
fn sort<Id: Copy + Eq>(
    mut local: Vec<Moment<Id>>,
    mut commits: Vec<Moment<Id>>,
    older: Option<Moment<Id>>,
) -> (Vec<Moment<Id>>, Option<Id>) {
    let hidden = older.as_ref().map(|m| m.id);
    commits.extend(older);
    let mut latest = u64::MAX;
    for commit in &mut commits {
        latest = latest.min(commit.time);
        commit.time = latest;
    }
    local.sort_by_key(|m| std::cmp::Reverse(m.time));

    let mut out = Vec::with_capacity(local.len() + commits.len());
    let mut local = local.into_iter().peekable();
    for commit in commits {
        // A commit holds what was saved before it, so it is the newer of two at one time.
        while let Some(saved) = local.next_if(|m| m.time > commit.time) {
            out.push(saved);
        }
        out.push(commit);
    }
    out.extend(local);
    (out, hidden)
}

type Kept<Id> = (Vec<(Moment<Id>, bool)>, Vec<(Id, Id)>);

/// Merges neighbors with identical texts. Named ones stay; without any, the oldest does.
/// Also returns each merged-away id with the one that stands for it.
fn merge<Id: Copy + Eq>(sorted: Vec<Moment<Id>>, hidden: Option<Id>) -> Kept<Id> {
    let is_hidden = |m: &Moment<Id>| Some(m.id) == hidden;
    let mut kept = Vec::with_capacity(sorted.len());
    let mut absorbed = Vec::new();
    let mut rest = sorted.into_iter().peekable();
    while let Some(first) = rest.next() {
        if is_hidden(&first) {
            kept.push((first, true));
            continue;
        }
        let text = first.text.clone();
        let mut same = vec![first];
        if text.is_some() {
            while let Some(next) = rest.next_if(|m| !is_hidden(m) && m.text == text) {
                same.push(next);
            }
        }
        let survivor = same
            .iter()
            .rev()
            .find(|m| m.named)
            .or(same.last())
            .map(|m| m.id);
        let named = same.iter().any(|m| m.named);
        for moment in same {
            if Some(moment.id) == survivor || (named && moment.named) {
                kept.push((moment, false));
            } else if let Some(survivor) = survivor {
                absorbed.push((moment.id, survivor));
            }
        }
    }
    (kept, absorbed)
}

/// The day a time is listed under: its date, or the one before it until 4 AM.
fn civil_day(civil: Civil) -> i64 {
    // Days from 1970 of a date in the proleptic Gregorian calendar, counting years from March.
    let year = i64::from(civil.year) - i64::from(civil.month <= 2);
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let month = i64::from((civil.month + 9) % 12);
    let of_year = (153 * month + 2) / 5 + i64::from(civil.day) - 1;
    let of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era - 719_468 - i64::from(civil.hour < DAY_STARTS)
}

/// The year, month and day of a day counted from 1970.
fn date_of(day: i64) -> (i32, u32, u32) {
    let day = day + 719_468;
    let era = day.div_euclid(146_097);
    let of_era = day - era * 146_097;
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let date = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    (year as i32, month as u32, date as u32)
}

/// The weekday of a day counted from 1970.
fn weekday(day: i64) -> &'static str {
    // 1 January 1970 was a Thursday.
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

pub(crate) fn month(month: u32) -> &'static str {
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(month as usize).saturating_sub(1) % 12]
}

/// `7:11 PM`.
pub(crate) fn time_of_day(civil: Civil) -> String {
    let hour = match civil.hour % 12 {
        0 => 12,
        hour => hour,
    };
    let half = if civil.hour < 12 { "AM" } else { "PM" };
    format!("{hour}:{:02} {half}", civil.minute)
}

#[cfg(test)]
#[path = "history_timeline_tests.rs"]
mod tests;
