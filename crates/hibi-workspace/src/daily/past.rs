//! The change lists of finished days, from Git history: what the app writes when it opens and at
//! midnight, and `hibi-backup` before it backs up, for the days nobody was there to see.
//!
//! The latest earlier day that has lists gains what they lack. Every finished day after it, up to
//! yesterday, gets its lists if anything changed that day. A workspace without any starts with
//! yesterday.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path};

use jiff::Span;
use jiff::tz::TimeZone;

use crate::git::Git;

use super::{
    Change, Date, Day, Edit, Layout, Lists, Zoned, add_missing, apply, blocks, lists, rewrite,
};

/// How many days back lists are written for.
const BOUND: i64 = 60;
const MAX_SETTINGS: u64 = 64 * 1024;

/// Whether the workspace's own settings ask for a daily log.
pub fn logs(root: &Path) -> bool {
    let folder = root.join(".hibi");
    let file = folder.join("workspace.json");
    // Links are refused, as the app does: a cloned folder must not point at files elsewhere.
    let plain = fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir())
        && fs::symlink_metadata(&file)
            .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_SETTINGS);
    let settings = plain
        .then(|| fs::read_to_string(&file).ok())
        .flatten()
        .and_then(|text| {
            serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).ok()
        });
    settings.is_some_and(|settings| {
        ["dailyNotes", "dailyLog"]
            .iter()
            .all(|&key| settings[key] == true)
    })
}

/// The edits that give an earlier day's note its lists: what is missing from those it has, or
/// all three if it has none.
pub fn backfill(text: &str, lists: &Lists) -> Vec<Edit> {
    if blocks(text).is_empty() {
        rewrite(text, lists)
    } else {
        add_missing(text, lists)
    }
}

fn shift(date: Date, days: i64) -> io::Result<Date> {
    date.checked_add(Span::new().days(days))
        .map_err(io::Error::other)
}

/// What the commits made on each day from `first` to `last` did to the notes: each note as it
/// was before the first of them against how the last left it. Commit by commit, so that another
/// computer's work merged in later counts on the day it was done. A repository's first commit
/// brings files in rather than saying what happened that day, so it doesn't count.
fn history(
    git: &Git,
    first: Date,
    now: &Zoned,
) -> io::Result<BTreeMap<Date, BTreeMap<String, Change>>> {
    let zone = now.time_zone().clone();
    let start = first.to_zoned(zone.clone()).map_err(io::Error::other)?;
    let since = format!("--since=@{} +0000", start.timestamp().as_second());
    let head = git
        .command()
        .args(["rev-parse", "--verify", "-q", "HEAD"])
        .status()?;
    if !head.success() {
        return Ok(BTreeMap::new());
    }
    let out = git.output(&[
        "log",
        "--date-order",
        "--reverse",
        "--min-parents=1",
        &since,
        "--format=%x01%ct",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=all",
        "--relative",
        "-z",
        "HEAD",
        "--",
        ".",
    ])?;
    // Per day and note, the blob before and the blob after.
    let mut days: BTreeMap<Date, HashMap<String, (String, String)>> = BTreeMap::new();
    let mut day = None;
    let mut fields = out
        .split(|&b| b == 0)
        .map(|field| field.trim_ascii_start())
        .filter(|field| !field.is_empty());
    while let Some(field) = fields.next() {
        if let Some(time) = field.strip_prefix(b"\x01") {
            day = std::str::from_utf8(time)
                .ok()
                .and_then(|time| time.trim().parse().ok())
                .and_then(|time| jiff::Timestamp::from_second(time).ok())
                .map(|time| time.to_zoned(zone.clone()).date());
            continue;
        }
        let Some(path) = fields.next() else { break };
        let (Some(day), Ok(info), Ok(path)) =
            (day, std::str::from_utf8(field), std::str::from_utf8(path))
        else {
            continue;
        };
        let mut parts = info.split(' ').skip(2);
        let (Some(old), Some(new)) = (parts.next(), parts.next()) else {
            continue;
        };
        days.entry(day)
            .or_default()
            .entry(path.to_owned())
            .and_modify(|blobs| new.clone_into(&mut blobs.1))
            .or_insert_with(|| (old.to_owned(), new.to_owned()));
    }
    let none = |blob: &str| blob.bytes().all(|b| b == b'0');
    Ok(days
        .into_iter()
        .map(|(day, notes)| {
            let changes = notes
                .into_iter()
                .filter(|(_, (old, new))| old != new)
                .map(|(path, (old, new))| {
                    let change = match (none(&old), none(&new)) {
                        (true, _) => Change::Created,
                        (_, true) => Change::Deleted,
                        _ => Change::Modified,
                    };
                    (path, change)
                })
                .collect();
            (day, changes)
        })
        .collect())
}

/// Lists a note that has been renamed since under the name it has now. The links already written
/// followed the rename, so under its old name it would look missing and be added again, leading
/// nowhere.
fn follow_renames(
    git: &Git,
    notes: &[String],
    zone: &TimeZone,
    days: &mut BTreeMap<Date, BTreeMap<String, Change>>,
) -> io::Result<()> {
    let there: HashSet<&str> = notes.iter().map(String::as_str).collect();
    let gone = |path: &str, change: Change| change != Change::Deleted && !there.contains(path);
    let Some(&first) = days
        .iter()
        .find(|(_, changes)| changes.iter().any(|(path, change)| gone(path, *change)))
        .map(|(day, _)| day)
    else {
        return Ok(());
    };
    let second = |day: Date| {
        day.to_zoned(zone.clone())
            .map(|day| day.timestamp().as_second())
            .map_err(io::Error::other)
    };
    let since = format!("--since=@{} +0000", second(first)?);
    let out = git.output(&[
        "log",
        "--date-order",
        "--reverse",
        "--min-parents=1",
        &since,
        "--format=%x01%ct",
        "--raw",
        "--find-renames",
        "--diff-filter=R",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=all",
        "--relative",
        "-z",
        "HEAD",
        "--",
        ".",
    ])?;
    // Every rename, oldest first.
    let mut renames: Vec<(i64, &str, &str)> = Vec::new();
    let mut time = 0;
    let mut fields = out
        .split(|&b| b == 0)
        .map(|field| field.trim_ascii_start())
        .filter(|field| !field.is_empty());
    while let Some(field) = fields.next() {
        if let Some(at) = field.strip_prefix(b"\x01") {
            time = std::str::from_utf8(at)
                .ok()
                .and_then(|at| at.trim().parse().ok())
                .unwrap_or(0);
            continue;
        }
        let (Some(old), Some(new)) = (fields.next(), fields.next()) else {
            break;
        };
        if let (Ok(old), Ok(new)) = (std::str::from_utf8(old), std::str::from_utf8(new)) {
            renames.push((time, old, new));
        }
    }
    for (&day, changes) in days.range_mut(first..) {
        let after = second(day)?;
        let moved: Vec<(String, String)> = changes
            .iter()
            .filter(|(path, change)| gone(path, **change))
            .filter_map(|(path, _)| {
                let now = renames.iter().filter(|(time, ..)| *time >= after).fold(
                    path.as_str(),
                    |name, &(_, old, new)| {
                        if name == old { new } else { name }
                    },
                );
                there.contains(now).then(|| (path.clone(), now.to_owned()))
            })
            .collect();
        for (old, new) in moved {
            if let Some(change) = changes.remove(&old) {
                changes.entry(new).or_insert(change);
            }
        }
    }
    Ok(())
}

/// The earlier days whose notes may lack something, oldest first, which is the order to write
/// them in: a day after one that couldn't be written would hide it from the next look.
pub(super) fn days(
    git: &Git,
    root: &Path,
    notes: &[String],
    layout: &Layout,
    now: &Zoned,
) -> io::Result<Vec<Day>> {
    let today = now.date();
    let mut earlier: Vec<(Date, &String)> = notes
        .iter()
        .filter_map(|path| Some((layout.date(path)?, path)))
        .filter(|(day, _)| *day < today)
        .collect();
    earlier.sort_by(|a, b| b.cmp(a));
    let logged = earlier.into_iter().find(|(_, path)| {
        fs::read_to_string(root.join(path)).is_ok_and(|text| !blocks(&text).is_empty())
    });
    let yesterday = shift(today, -1)?;
    let first = match logged {
        Some((that, _)) => shift(that, 1)?.max(shift(today, -BOUND)?),
        None => yesterday,
    };
    let from = logged.map_or(first, |(that, _)| that.min(first));
    let mut history = history(git, from, now)?;
    follow_renames(git, notes, now.time_zone(), &mut history)?;
    let mut out = Vec::new();
    let mut add = |day: Date, path: String| {
        if let Some(changes) = history.remove(&day) {
            let lists = lists(&changes, notes, layout);
            if !lists.is_empty() {
                out.push(Day { path, lists });
            }
        }
    };
    if let Some((that, path)) = logged {
        add(that, path.clone());
    }
    let mut day = first;
    while day <= yesterday {
        add(day, layout.path(day));
        day = shift(day, 1)?;
    }
    Ok(out)
}

/// Whether `path` below `root` goes through a link, which writing would replace or follow out of
/// the folder.
fn linked(root: &Path, path: &str) -> bool {
    let mut at = root.to_owned();
    Path::new(path).components().any(|part| {
        !matches!(part, Component::Normal(_)) || {
            at.push(part);
            fs::symlink_metadata(&at).is_ok_and(|meta| meta.is_symlink())
        }
    })
}

/// Gives one earlier day's note on disk its lists, replacing the file only if it is still what
/// was read. `false` if there is nothing to write.
pub fn write_day(root: &Path, day: &Day) -> io::Result<bool> {
    if linked(root, &day.path) {
        return Ok(false);
    }
    let path = root.join(&day.path);
    let before = match fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let text = before.as_deref().unwrap_or("");
    let edits = backfill(text, &day.lists);
    if edits.is_empty() {
        return Ok(false);
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    if !crate::write_atomic_if_unchanged(&path, &apply(text, &edits), before.as_deref())? {
        return Err(io::Error::other(format!(
            "{} changed while being written.",
            day.path
        )));
    }
    Ok(true)
}

/// Writes what finished days' lists lack. Returns the notes written, from `root`. Stops at the
/// first that can't be, so that it is tried again.
pub fn write_past(root: &Path, now: &Zoned) -> io::Result<Vec<String>> {
    let Some(git) = Git::open(root) else {
        return Ok(Vec::new());
    };
    let notes = super::changes::notes(root)?;
    let layout = Layout::detect(notes.iter().map(String::as_str));
    let mut written = Vec::new();
    for day in days(&git, root, &notes, &layout, now)? {
        if write_day(root, &day)? {
            written.push(day.path);
        }
    }
    Ok(written)
}

#[cfg(test)]
#[path = "past_tests.rs"]
mod tests;
