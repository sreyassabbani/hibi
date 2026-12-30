//! Local, path-scoped snapshots of saved documents, the note's undo tree, and Git file history.
//! Shown in the same list-and-preview overlay primitives as backlinks and workspace search.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::ops::Range;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, PoisonError,
    mpsc::{self, Receiver, TryRecvError},
};
use std::time::{SystemTime, UNIX_EPOCH};

use hibi_lezer_md::Parser;
use hibi_theme::{Colors, metrics, type_scale};
use hibi_workspace::git::{self, FileHistory};
use rune::{
    Cx, El, Family, Key, KeyEvent, Mods, ScrollSpec, Span, TextEdit, TextStyle, Tx, WakeKey, col,
    rich, row, spacer, text,
};
use rune_kit::diff::FileDiff;
use rune_kit::{
    Button, ButtonVariant, Dialog, IconButton, IconButtonVariant, Kit, SegmentedControl,
};

use crate::history_diff;
use crate::history_points as points;
use crate::history_view::{self, Mode};
use crate::palette::{dialog, hint, hint_bar, marked, query_field, search_bar, selection};
use crate::peek;
use crate::sidebar::search::{fold, match_range};
use crate::undo_tree::{Change, Tree};
use crate::{State, UI, color, editing, icons, session::Origin, ui, undo_history};

const LIMIT: usize = 100;
const GIT_LIMIT: usize = 200;
const MAX_TOTAL: u64 = 64 * 1024 * 1024;
const MAX_COPY: u64 = 2 * 1024 * 1024;
const GAP_MS: u128 = 180_000;

const QUERY: &str = "history-query";
const LIST: &str = "history-entries";
const PREVIEW: &str = "history-preview-pane";
const WAKE: WakeKey = WakeKey::new(0x4849_4853);
const ROW_HEIGHT: f32 = 50.0;
/// What a commit made by an automatic backup is listed as, in italics.
const TRANSIENT: &str = "transient vault backup";
const STALE: &str = "The note changed while History was open. Open it again.";

#[derive(Default)]
pub struct History {
    pub folder: Option<PathBuf>,
    panel: Option<Panel>,
    /// What the preview shows, for this and every later version.
    mode: Mode,
    /// Previews show the unchanged lines too, for this and every later version.
    show_unmodified: bool,
    /// Asking before every note's undo steps go.
    confirm_clear: bool,
    /// Writes undo trees off the UI thread.
    pub writer: crate::disk::Writer,
    /// What the kept undo steps take up, shared with the writer's saves.
    sizes: Arc<Mutex<undo_history::Sizes>>,
    /// Milliseconds tests move the clock ahead by.
    pub skew: u64,
}

struct Panel {
    note: usize,
    versions: Vec<Version>,
    git: Option<FileHistory>,
    git_job: Option<Receiver<io::Result<FileHistory>>>,
    git_loading: bool,
    git_cache: HashMap<usize, String>,
    git_preview_job: Option<(usize, Receiver<io::Result<String>>)>,
    git_preview_error: Option<String>,
    all_steps: bool,
    query: TextEdit,
    all_entries: Vec<Entry>,
    /// Indices into `all_entries` matching `query`.
    matches: Vec<usize>,
    /// Index into `matches`.
    selected: Option<usize>,
    diff: history_diff::Diff,
    /// The selected version's own text.
    version: Option<history_view::Version>,
    preview_same: bool,
    preview_stats: Option<(usize, usize)>,
    /// The note as the entries were read.
    revision: u64,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    /// A step taken along undo and redo, from All steps.
    Step(Option<usize>),
    /// A point, returned to as one new edit.
    Point(Option<usize>),
    Version(usize),
    Git(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Local,
    Git,
    Steps,
}

struct Entry {
    target: Target,
    section: Section,
    title: String,
    subtitle: String,
    /// Right-aligned monospace hash or "Current" badge.
    meta: String,
    /// Depth in the tree of steps, from 1.
    level: usize,
    /// Extra text matched by the filter query (full hash, old path).
    search_extra: String,
}

struct Version {
    path: PathBuf,
    time: u128,
    automatic: bool,
    size: u64,
}

fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn entries(dir: &Path) -> io::Result<Vec<Version>> {
    let mut versions = Vec::new();
    let files = match fs::read_dir(dir) {
        Ok(files) => files,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(versions),
        Err(err) => return Err(err),
    };
    for file in files {
        let file = file?;
        let name = file.file_name();
        let Some((time, kind)) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".txt"))
            .and_then(|n| n.split_once('-'))
        else {
            continue;
        };
        let Ok(time) = time.parse() else { continue };
        if !matches!(kind, "auto" | "manual") || !file.file_type()?.is_file() {
            continue;
        }
        versions.push(Version {
            path: file.path(),
            time,
            automatic: kind == "auto",
            size: file.metadata()?.len(),
        });
    }
    versions.sort_by_key(|a| std::cmp::Reverse(a.time));
    Ok(versions)
}

fn read(version: &Version) -> io::Result<String> {
    let mut source = String::new();
    fs::File::open(&version.path)?
        .take(MAX_COPY + 1)
        .read_to_string(&mut source)?;
    if source.len() as u64 > MAX_COPY {
        return Err(io::Error::other("This copy is larger than 2 MiB."));
    }
    Ok(source)
}

impl History {
    fn directory(&self, path: &Path) -> Option<PathBuf> {
        Some(undo_history::directory(self.folder.as_ref()?, path))
    }

    pub fn now(&self) -> u64 {
        clock() + self.skew
    }

    /// Keeps the note's undo tree as of this save, or removes it when that's turned off.
    pub fn save_undo(&mut self, path: &Path, tree: &Tree, enabled: bool) -> io::Result<()> {
        let Some(root) = self.folder.clone() else {
            return Ok(());
        };
        if !enabled {
            self.writer.flush();
            return undo_history::forget(&undo_history::directory(&root, path));
        }
        let (path, tree, sizes) = (path.to_owned(), tree.clone(), self.sizes.clone());
        self.writer
            .run("Couldn’t keep undo history.".into(), move || {
                let mut sizes = sizes.lock().unwrap_or_else(PoisonError::into_inner);
                undo_history::save(&root, &path, &tree, &mut sizes)
            });
        Ok(())
    }

    pub fn load_undo(&self, path: &Path, edit: &mut TextEdit, tree: &mut Tree) {
        self.writer.flush();
        if let Some(dir) = self.directory(path) {
            undo_history::load(&dir, edit, tree);
        }
    }

    /// Removes every note's kept undo steps.
    pub fn clear_undo(&self) -> io::Result<()> {
        self.writer.flush();
        self.folder
            .as_deref()
            .map_or(Ok(()), undo_history::clear_all)
    }

    pub fn moved(&mut self, from: PathBuf, to: PathBuf) {
        if let Some(root) = self.folder.clone() {
            let sizes = self.sizes.clone();
            self.writer
                .run("Couldn’t move undo history.".into(), move || {
                    let moved = undo_history::relocate(&root, &from, &to);
                    sizes.lock().unwrap_or_else(PoisonError::into_inner).reset();
                    moved
                });
        }
    }

    pub fn trashed(&mut self, path: PathBuf) {
        if let Some(root) = self.folder.clone() {
            self.writer
                .run("Couldn’t remove undo history.".into(), move || {
                    undo_history::trashed(&root, &path)
                });
        }
    }

    pub fn prune_missing(&mut self) {
        if let Some(root) = self.folder.clone() {
            let now = self.now();
            self.writer
                .run("Couldn’t tidy undo history.".into(), move || {
                    undo_history::prune_missing(&root, now)
                });
        }
    }

    /// Keeps a moved file's saved versions and undo with it.
    pub fn relocate(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (Some(old), Some(new)) = (self.directory(from), self.directory(to)) else {
            return Ok(());
        };
        if !old.is_dir() {
            return Ok(());
        }
        self.sizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reset();
        if !new.exists() {
            return fs::rename(old, new);
        }
        // Versions of an earlier file at this path stay beside the moved ones.
        for entry in fs::read_dir(&old)? {
            let entry = entry?;
            fs::rename(entry.path(), new.join(entry.file_name()))?;
        }
        fs::remove_dir(old)
    }

    /// Whether a History dialog is up.
    pub fn open(&self) -> bool {
        self.panel.is_some() || self.confirm_clear
    }

    pub fn ask_clear(&mut self) {
        self.confirm_clear = true;
    }

    /// Record the old bytes before replacing a file. Returns when the version holding them
    /// was kept.
    pub fn before(&self, path: &Path, source: &str) -> io::Result<Option<u64>> {
        self.keep(path, source, true, true)
    }

    pub fn after(&self, path: &Path, source: &str, automatic: bool) -> io::Result<Option<u64>> {
        self.keep(path, source, automatic, false)
    }

    fn keep(
        &self,
        path: &Path,
        source: &str,
        automatic: bool,
        before: bool,
    ) -> io::Result<Option<u64>> {
        let Some(dir) = self.directory(path) else {
            return Ok(None);
        };
        if source.len() as u64 > MAX_COPY {
            return Ok(None);
        }
        let mut versions = entries(&dir)?;
        let time = u128::from(self.now());
        if let Some(last) = versions.first() {
            if last.size == source.len() as u64 && read(last)? == source {
                // A manual save promotes a matching autosave so it survives automatic pruning.
                if !automatic && last.automatic {
                    fs::rename(&last.path, dir.join(format!("{}-manual.txt", last.time)))?;
                }
                return Ok(Some(last.time as u64));
            }
            if !before && automatic && time.saturating_sub(last.time) < GAP_MS {
                return Ok(None);
            }
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        let time = versions.first().map_or(time, |v| time.max(v.time + 1));
        let kind = if automatic { "auto" } else { "manual" };
        hibi_workspace::write_atomic(&dir.join(format!("{time}-{kind}.txt")), source)?;
        let mut intervals = HashSet::new();
        if automatic {
            intervals.insert(interval(time, time));
        }
        let mut i = 0;
        while i < versions.len() {
            let version = &versions[i];
            if version.automatic && !intervals.insert(interval(time, version.time)) {
                fs::remove_file(&version.path)?;
                versions.remove(i);
            } else {
                i += 1;
            }
        }
        let mut size = versions.iter().map(|v| v.size).sum::<u64>() + source.len() as u64;
        while versions.len() >= LIMIT || size > MAX_TOTAL {
            let old = versions
                .iter()
                .rposition(|v| v.automatic)
                .unwrap_or(versions.len() - 1);
            let old = versions.remove(old);
            fs::remove_file(old.path)?;
            size -= old.size;
        }
        Ok(Some(time as u64))
    }
}

fn interval(now: u128, time: u128) -> (u128, u128) {
    const HOUR: u128 = 60 * 60 * 1000;
    const DAY: u128 = 24 * HOUR;
    let age = now.saturating_sub(time);
    let width = if age >= 7 * DAY {
        DAY
    } else if age >= DAY {
        HOUR
    } else {
        GAP_MS
    };
    (width, time / width)
}

/// The steps as a tree, oldest first. A step undo replaced sits one level in, under the step
/// it left from.
fn step_entries(tree: &Tree, now: u64) -> Vec<Entry> {
    if tree.steps.is_empty() {
        return Vec::new();
    }
    let children = points::children(tree);
    let current = |step| {
        if step == tree.current {
            "Current".to_owned()
        } else {
            String::new()
        }
    };
    let mut entries = vec![Entry {
        target: Target::Step(None),
        section: Section::Steps,
        title: points::Reason::Oldest.label().to_owned(),
        subtitle: String::new(),
        meta: current(None),
        level: 1,
        search_extra: String::new(),
    }];
    // Depth first without recursion: a line of steps can be long.
    let top = &children[0];
    let mut walk: Vec<(usize, usize)> = top
        .iter()
        .rev()
        .map(|&i| (i, if Some(&i) == top.last() { 2 } else { 3 }))
        .collect();
    while let Some((i, level)) = walk.pop() {
        let step = &tree.steps[i];
        entries.push(Entry {
            target: Target::Step(Some(i)),
            section: Section::Steps,
            title: points::summary(tree, step.parent, Some(i)),
            subtitle: points::step_time(step.time, now),
            meta: current(Some(i)),
            level,
            search_extra: String::new(),
        });
        let next = &children[i + 1];
        walk.extend(next.iter().rev().map(|&child| {
            let branch = usize::from(Some(&child) != next.last());
            (child, level + branch)
        }));
    }
    entries
}

/// Local points and saved versions, newest first, followed by Git commits, newest first.
fn point_entries(
    tree: &Tree,
    versions: &[Version],
    git: Option<&FileHistory>,
    now: u64,
) -> Vec<Entry> {
    let oldest = versions.last().map_or(u64::MAX, |v| v.time as u64);
    let found = points::points(tree, now, oldest);
    let listed: HashSet<Option<usize>> = found.iter().map(|p| p.step).collect();
    // A point's summary covers the edits since the point before it.
    let previous = |step: usize| {
        let mut parent = tree.steps[step].parent;
        while let Some(i) = parent.filter(|_| !listed.contains(&parent)) {
            parent = tree.steps[i].parent;
        }
        parent
    };
    let mut local: Vec<(u64, Entry)> = found
        .iter()
        .map(|point| {
            let mut title = point.reason.label().to_owned();
            if let Some(i) = point.step {
                title = format!(
                    "{title} · {}",
                    points::summary(tree, previous(i), point.step)
                );
            }
            let entry = Entry {
                target: Target::Point(point.step),
                section: Section::Local,
                title,
                subtitle: points::date_time(point.time),
                meta: String::new(),
                level: 1,
                search_extra: String::new(),
            };
            (point.time, entry)
        })
        .collect();
    let saved: Vec<points::Saved> = versions
        .iter()
        .map(|v| points::Saved {
            time: v.time as u64,
            automatic: v.automatic,
        })
        .collect();
    let times: Vec<u64> = found.iter().map(|p| p.time).collect();
    for (i, show) in points::shown(&saved, now, tree, &times)
        .into_iter()
        .enumerate()
    {
        if show {
            let time = saved[i].time;
            let entry = Entry {
                target: Target::Version(i),
                section: Section::Local,
                title: "Saved version".to_owned(),
                subtitle: points::date_time(time),
                meta: String::new(),
                level: 1,
                search_extra: String::new(),
            };
            local.push((time, entry));
        }
    }
    local.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    let mut out: Vec<Entry> = local.into_iter().map(|(_, entry)| entry).collect();

    if let Some(history) = git {
        for (i, commit) in history.commits.iter().enumerate() {
            let mut subtitle = points::date_time(commit.time_ms);
            if !commit.author.is_empty() {
                subtitle = format!("{subtitle} · {}", commit.author);
            }
            if commit.deleted {
                subtitle.push_str(" · deleted");
            } else if commit.path != history.current_path {
                subtitle = format!("{subtitle} · {}", commit.path);
            }
            out.push(Entry {
                target: Target::Git(i),
                section: Section::Git,
                title: commit_title(&commit.subject),
                subtitle,
                meta: commit.short_hash.clone(),
                level: 1,
                search_extra: format!("{} {} {}", commit.hash, commit.path, commit.subject),
            });
        }
    }
    out
}

fn commit_title(subject: &str) -> String {
    // `vault backup: 2026-10-12 15:32:16` only repeats the date shown under it.
    let stamped = subject.strip_prefix("vault backup: ").is_some_and(|stamp| {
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
    });
    match subject {
        _ if stamped => TRANSIENT.to_owned(),
        "" => "(no message)".to_owned(),
        _ => subject.to_owned(),
    }
}

/// [`marked`] in italics.
fn marked_italic(
    label: &str,
    marks: &[Range<usize>],
    style: TextStyle,
    ink: rune::Color,
    accent: rune::Color,
) -> El {
    let mut spans = Vec::new();
    let mut at = 0;
    for mark in marks {
        if at < mark.start {
            spans.push(Span::new(at, mark.start).italic());
        }
        let mut span = Span::new(mark.start, mark.end).italic().weight(600.0);
        span.color = Some(accent);
        spans.push(span);
        at = mark.end;
    }
    if at < label.len() {
        spans.push(Span::new(at, label.len()).italic());
    }
    rich(label.to_owned(), spans)
        .font(style)
        .color(ink)
        .truncate()
}

fn words(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_owned).collect()
}

fn marks(text: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut lower = String::new();
    let mut found: Vec<Range<usize>> = words
        .iter()
        .filter_map(|word| match_range(text, word, &mut lower))
        .collect();
    found.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in found {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

fn apply_filter(panel: &mut Panel) {
    let words = words(&panel.query.text);
    let mut lower = String::new();
    panel.matches = (0..panel.all_entries.len())
        .filter(|&i| {
            let entry = &panel.all_entries[i];
            words.iter().all(|word| {
                match_range(&entry.title, word, &mut lower).is_some()
                    || match_range(&entry.subtitle, word, &mut lower).is_some()
                    || match_range(&entry.meta, word, &mut lower).is_some()
                    || match_range(&entry.search_extra, word, &mut lower).is_some()
            })
        })
        .collect();
}

fn clear_preview(panel: &mut Panel) {
    panel.diff.clear();
    panel.version = None;
    panel.preview_same = false;
    panel.preview_stats = None;
    panel.git_preview_error = None;
    panel.git_preview_job = None;
}

fn set_diff(panel: &mut Panel, parser: &Parser, path: &str, current: &str, target: &str) {
    panel.version = Some(history_view::Version::new(target, parser));
    if current == target {
        panel.diff.clear();
        panel.preview_same = true;
        panel.preview_stats = None;
        return;
    }
    let file = FileDiff::from_texts_with_context(path, current, target, 2);
    panel.preview_stats = Some((file.additions(), file.deletions()));
    panel.preview_same = false;
    panel.diff.set(file);
}

/// Rebuilds the entry list for `all_steps` and keeps `preferred` selected when still listed.
fn list(s: &mut State, all_steps: bool, preferred: Option<Target>, tx: Option<&mut Tx>) {
    let now = s.history.now();
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let tree = &s.notes[panel.note].tree;
    let current = tree.current;
    panel.all_steps = all_steps;
    panel.selected = None;
    clear_preview(panel);
    panel.revision = tree.revision;
    panel.all_entries = if all_steps {
        step_entries(tree, now)
    } else {
        point_entries(tree, &panel.versions, panel.git.as_ref(), now)
    };
    apply_filter(panel);
    let wanted = preferred.or_else(|| all_steps.then_some(Target::Step(current)));
    let at = wanted
        .and_then(|target| {
            panel
                .matches
                .iter()
                .position(|&i| panel.all_entries[i].target == target)
        })
        .or_else(|| (!panel.matches.is_empty()).then_some(0));
    if let Some(at) = at {
        select(s, at, tx);
    }
}

fn new_panel(s: &State, index: usize) -> Panel {
    let mut panel = Panel {
        note: index,
        versions: Vec::new(),
        git: None,
        git_job: None,
        git_loading: false,
        git_cache: HashMap::new(),
        git_preview_job: None,
        git_preview_error: None,
        all_steps: false,
        query: TextEdit::new(""),
        all_entries: Vec::new(),
        matches: Vec::new(),
        selected: None,
        diff: history_diff::Diff::default(),
        version: None,
        preview_same: false,
        preview_stats: None,
        revision: 0,
        error: None,
    };
    if let Origin::File(path) = &s.notes[index].origin
        && let Some(dir) = s.history.directory(path)
    {
        match entries(&dir) {
            Ok(versions) => panel.versions = versions,
            Err(err) => panel.error = Some(format!("Couldn’t read history. {err}")),
        }
    }
    panel
}

fn start_git(s: &mut State, index: usize, tx: &mut Tx) {
    let Origin::File(path) = &s.notes[index].origin else {
        return;
    };
    let path = path.clone();
    if !git::might_have_repo(&path) {
        return;
    }
    let wake = s.waker.clone();
    let (send, recv) = mpsc::channel();
    std::thread::spawn(move || {
        let result = git::file_history(&path, GIT_LIMIT).and_then(|found| match found {
            Some(history) => Ok(history),
            None => Ok(FileHistory {
                root: PathBuf::new(),
                current_path: String::new(),
                commits: Vec::new(),
            }),
        });
        if send.send(result).is_ok()
            && let Some(wake) = wake
        {
            wake();
        }
    });
    if let Some(panel) = &mut s.history.panel {
        panel.git_job = Some(recv);
        panel.git_loading = true;
    }
    tx.wake_at_key(WAKE, tx.clock() + 1.0 / 60.0);
}

pub fn show(s: &mut State, tx: &mut Tx) {
    let Some(index) = s.active_note() else { return };
    show_for(s, index, tx);
}

/// Opens Version History for an already-loaded note, activating its tab first.
pub fn show_note(s: &mut State, index: usize, tx: &mut Tx) {
    if index >= s.notes.len() {
        return;
    }
    if s.active_note() != Some(index) {
        s.open_note(index);
        s.focus_active(tx);
    }
    show_for(s, index, tx);
}

/// Opens Version History for a workspace file, opening its tab first if needed.
pub fn show_entry(s: &mut State, path: &str, tx: &mut Tx) {
    if s.workspace.is_none() || s.is_folder(path) {
        return;
    }
    s.open_workspace_file(path, tx);
    if s.active_relative().as_deref() == Some(path)
        && let Some(index) = s.active_note()
    {
        show_for(s, index, tx);
    }
}

fn show_for(s: &mut State, index: usize, tx: &mut Tx) {
    let panel = new_panel(s, index);
    s.history.panel = Some(panel);
    start_git(s, index, tx);
    list(s, false, None, Some(tx));
    tx.focus_when_shown(QUERY, false);
}

pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(panel) = &mut s.history.panel else {
        return false;
    };
    let mut updated = false;
    let mut loaded_git = false;
    if let Some(job) = &panel.git_job {
        match job.try_recv() {
            Err(TryRecvError::Empty) => {}
            Ok(Ok(history)) => {
                panel.git_job = None;
                panel.git_loading = false;
                if !history.commits.is_empty() {
                    panel.git = Some(history);
                    loaded_git = true;
                }
                updated = true;
            }
            Ok(Err(err)) => {
                panel.git_job = None;
                panel.git_loading = false;
                panel.error = Some(format!("Couldn’t read Git history. {err}"));
                updated = true;
            }
            Err(TryRecvError::Disconnected) => {
                panel.git_job = None;
                panel.git_loading = false;
                updated = true;
            }
        }
    }
    let mut preview_ready = None;
    if let Some((at, job)) = &panel.git_preview_job {
        let at = *at;
        match job.try_recv() {
            Err(TryRecvError::Empty) => {}
            Ok(Ok(source)) => {
                panel.git_preview_job = None;
                panel.git_cache.insert(at, source);
                preview_ready = Some(at);
                updated = true;
            }
            Ok(Err(err)) => {
                panel.git_preview_job = None;
                let selected_is_this = panel
                    .selected
                    .and_then(|sel| panel.matches.get(sel))
                    .is_some_and(|&i| panel.all_entries[i].target == Target::Git(at));
                if selected_is_this {
                    panel.git_preview_error = Some(format!("Couldn’t read this revision. {err}"));
                }
                updated = true;
            }
            Err(TryRecvError::Disconnected) => {
                panel.git_preview_job = None;
                let selected_is_this = panel
                    .selected
                    .and_then(|sel| panel.matches.get(sel))
                    .is_some_and(|&i| panel.all_entries[i].target == Target::Git(at));
                if selected_is_this {
                    panel.git_preview_error = Some("Couldn’t read this revision.".into());
                }
                updated = true;
            }
        }
    }

    if loaded_git {
        let (all_steps, preferred) = s.history.panel.as_ref().map_or((false, None), |panel| {
            let preferred = panel
                .selected
                .and_then(|sel| panel.matches.get(sel))
                .map(|&i| panel.all_entries[i].target);
            (panel.all_steps, preferred)
        });
        if !all_steps {
            list(s, false, preferred, Some(tx));
        }
    } else if let Some(at) = preview_ready {
        let selection = s.history.panel.as_ref().and_then(|panel| {
            let sel = panel.selected?;
            let idx = *panel.matches.get(sel)?;
            (panel.all_entries[idx].target == Target::Git(at)).then_some(sel)
        });
        if let Some(sel) = selection {
            select(s, sel, Some(tx));
        }
    }

    let busy = s
        .history
        .panel
        .as_ref()
        .is_some_and(|panel| panel.git_job.is_some() || panel.git_preview_job.is_some());
    if busy {
        tx.wake_at_key(WAKE, now + 1.0 / 60.0);
    } else {
        tx.cancel_wake(WAKE);
    }
    updated
}

/// A capture of History over a note with an abandoned branch.
pub fn points_scene(s: &mut State) {
    s.samples();
    let edit = |s: &mut State, seconds: u64, change: fn(&mut TextEdit)| {
        s.history.skew += seconds * 1000;
        let now = s.history.now();
        let note = &mut s.notes[0];
        change(&mut note.edit);
        note.tree.observe(&note.edit, now);
        note.reparse(&s.parser);
    };
    edit(s, 0, |e| {
        e.set_caret(e.text.len());
        e.undo_group(|e| e.insert("\nThe first thought of the morning, kept.\n"));
    });
    edit(s, 20, |e| {
        e.undo_group(|e| e.insert("Then a second thought, which was taken back.\n"));
    });
    edit(s, 20, TextEdit::undo);
    edit(s, 30, |e| {
        e.undo_group(|e| e.insert("A different direction altogether.\n"));
    });
    s.history.panel = Some(new_panel(s, 0));
    list(s, false, None, None);
    select(s, 0, None);
}

pub fn steps_scene(s: &mut State) {
    points_scene(s);
    list(s, true, None, None);
    select(s, 2, None);
}

/// [`git_scene`] showing the version itself, rendered.
pub fn rendered_scene(s: &mut State) {
    git_scene(s);
    s.history.mode = Mode::Rendered;
}

/// [`git_scene`] showing the version's source.
pub fn source_scene(s: &mut State) {
    git_scene(s);
    s.history.mode = Mode::Source;
}

/// [`git_scene`] with the unmodified lines showing.
pub fn unfolded_scene(s: &mut State) {
    git_scene(s);
    s.history.show_unmodified = true;
}

/// A capture of History over a temporary Git repository with scattered edits across commits.
pub fn git_scene(s: &mut State) {
    let dir = std::env::temp_dir().join(format!("hibi-history-scene-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    let git_cmd = |date: &str, args: &[&str]| {
        let _ = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .args([
                "-c",
                "user.name=Sreyas",
                "-c",
                "user.email=sreyas@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status();
    };
    git_cmd("2026-10-12T15:32:16-04:00", &["init", "-q"]);
    let file = dir.join("YouTube.md");
    let v1 = "# Complex Analysis\n\nI rip through the Amazon packaging a week later.\n\nHave I ever felt a joy greater than holding this textbook?\n\nGeometry proofs, waves, celestial mechanics.\n\nJunior year (2025). I practice Quizbowl.\n\nSo I find Dr. Jorge S. Diaz's YouTube channel. They made and lost relationships, as wars came and passed.\n";
    let v2 = "# Complex Analysis\n\nI rip through the Amazon packaging a week later.\n\n*Have I ever felt a joy greater than holding this textbook?*\n\nGeometry proofs, waves, celestial mechanics.\n\nJunior year (2025). I practice Quizbowl.\n\nSo I find Dr. Jorge S. Diaz's YouTube channel. They made and lost relationships, as wars came and passed.\n";
    let v3 = "# Complex Analysis\n\nI rip through the Amazon packaging a week later.\n\n*Have I ever felt a joy greater than holding this textbook?*\n\nGeometry proofs, waves, celestial mechanics.\n\nJunior year (2025). I practice Quizbowl.\n\nSo I find Dr. Jorge S. Diaz's YouTube channel. They made and lost friends, as they split atoms and the world.\n";
    for (date, body, msg) in [
        (
            "2026-10-12T15:32:16-04:00",
            v1,
            "vault backup: 2026-10-12 15:32:16",
        ),
        (
            "2026-10-13T22:59:34-04:00",
            v2,
            "vault backup: 2026-10-13 22:59:34",
        ),
        (
            "2026-10-14T19:11:26-04:00",
            v3,
            "vault backup: 2026-10-14 19:11:26",
        ),
    ] {
        let _ = fs::write(&file, body);
        git_cmd(date, &["add", "YouTube.md"]);
        git_cmd(date, &["commit", "-q", "-m", msg]);
    }
    let _ = s.open_workspace(&dir);
    let _ = s.open_file(&file);
    s.sidebar = false;
    let Some(index) = s.active_note() else { return };
    let mut panel = new_panel(s, index);
    if let Ok(Some(history)) = git::file_history(&file, GIT_LIMIT) {
        for (i, commit) in history.commits.iter().enumerate() {
            if let Ok(text) = git::show_file_at(&history.root, &commit.hash, &commit.path, MAX_COPY)
            {
                panel.git_cache.insert(i, text);
            }
        }
        panel.git = Some(history);
    }
    s.history.panel = Some(panel);
    list(s, false, None, None);
    select(s, 2, None);
}

fn close(s: &mut State, tx: &mut Tx) {
    s.history.panel = None;
    tx.cancel_wake(WAKE);
    s.focus_active(tx);
}

fn select(s: &mut State, at: usize, tx: Option<&mut Tx>) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let note = &s.notes[panel.note];
    let Some(&entry_idx) = panel.matches.get(at) else {
        return;
    };
    let target = panel.all_entries[entry_idx].target;
    // The entries name steps by place, which an edit or a reload since may have moved.
    if panel.revision != note.tree.revision {
        panel.selected = None;
        clear_preview(panel);
        panel.error = Some(STALE.into());
        return;
    }
    let current = &note.edit.text;
    let file_name = &note.title;
    panel.selected = Some(at);
    clear_preview(panel);
    panel.error = None;

    match target {
        Target::Step(step) | Target::Point(step) => match note.tree.text_of(step) {
            Some(target_text) => set_diff(panel, &s.parser, file_name, current, &target_text),
            None => panel.error = Some(STALE.into()),
        },
        Target::Version(ver_idx) => match read(&panel.versions[ver_idx]) {
            Ok(version) => set_diff(panel, &s.parser, file_name, current, &version),
            Err(err) => {
                panel.selected = None;
                clear_preview(panel);
                panel.error = Some(format!("Couldn’t open this version. {err}"));
            }
        },
        Target::Git(commit_idx) => {
            let Some(history) = &panel.git else {
                return;
            };
            let Some(commit) = history.commits.get(commit_idx) else {
                return;
            };
            if commit.deleted {
                panel.git_preview_error = Some("This file was deleted in this commit.".into());
                return;
            }
            if let Some(version) = panel.git_cache.get(&commit_idx).cloned() {
                let path = commit.path.clone();
                set_diff(panel, &s.parser, &path, current, &version);
                return;
            }
            let (root, hash, path) = (
                history.root.clone(),
                commit.hash.clone(),
                commit.path.clone(),
            );
            let wake = s.waker.clone();
            let (send, recv) = mpsc::channel();
            std::thread::spawn(move || {
                let result = git::show_file_at(&root, &hash, &path, MAX_COPY);
                if send.send(result).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            });
            panel.git_preview_job = Some((commit_idx, recv));
            if let Some(tx) = tx {
                tx.wake_at_key(WAKE, tx.clock() + 1.0 / 60.0);
            }
        }
    }
}

fn filter(s: &mut State, tx: &mut Tx) {
    let preferred = s.history.panel.as_mut().and_then(|panel| {
        let old = panel
            .selected
            .and_then(|sel| panel.matches.get(sel))
            .map(|&i| panel.all_entries[i].target);
        apply_filter(panel);
        panel.selected = None;
        clear_preview(panel);
        old
    });
    let at = s.history.panel.as_ref().and_then(|panel| {
        preferred
            .and_then(|target| {
                panel
                    .matches
                    .iter()
                    .position(|&i| panel.all_entries[i].target == target)
            })
            .or_else(|| (!panel.matches.is_empty()).then_some(0))
    });
    if let Some(at) = at {
        select(s, at, Some(tx));
    }
    tx.scroll_to_instant(LIST, 0.0, 0.0);
}

fn selected_entry(panel: &Panel) -> Option<&Entry> {
    let sel = panel.selected?;
    panel.all_entries.get(*panel.matches.get(sel)?)
}

fn can_act(s: &State, panel: &Panel) -> bool {
    let Some(entry) = selected_entry(panel) else {
        return false;
    };
    match entry.target {
        Target::Step(step) => step != s.notes[panel.note].tree.current,
        Target::Point(_) | Target::Version(_) => true,
        Target::Git(idx) => {
            panel.git_cache.contains_key(&idx)
                && !panel.preview_same
                && panel.git_preview_error.is_none()
        }
    }
}

/// Takes the note back to the chosen entry.
fn act(s: &mut State, tx: &mut Tx) {
    let Some(panel) = &s.history.panel else {
        return;
    };
    if !can_act(s, panel) {
        return;
    }
    let Some(target) = selected_entry(panel).map(|e| e.target) else {
        return;
    };
    let index = panel.note;
    let note = &mut s.notes[index];
    // Offsets and steps read before an edit made since would change other text.
    let stale = panel.revision != note.tree.revision;
    let done = !stale
        && match target {
            Target::Step(step) => note.tree.go(&mut note.edit, step),
            Target::Point(step) => {
                let mut hunks = note.tree.hunks(note.tree.current, step);
                hunks.retain(|h| note.edit.text.get(h.from..h.to) != Some(&h.insert));
                // Later changes first, so earlier offsets stay as they are.
                note.edit.undo_group(|edit| {
                    for h in hunks.iter().rev() {
                        editing::replace(edit, h.from..h.to, &h.insert);
                    }
                });
                true
            }
            Target::Version(at) => match read(&panel.versions[at]) {
                Ok(source) => {
                    if let Some(c) = Change::between(&note.edit.text, &source) {
                        editing::replace(&mut note.edit, c.at..c.at + c.removed.len(), &c.inserted);
                    }
                    true
                }
                Err(err) => {
                    let message = format!("Couldn’t open this version. {err}");
                    if let Some(panel) = &mut s.history.panel {
                        panel.error = Some(message);
                    }
                    return;
                }
            },
            Target::Git(at) => {
                let Some(source) = panel.git_cache.get(&at) else {
                    return;
                };
                if let Some(c) = Change::between(&note.edit.text, source) {
                    editing::replace(&mut note.edit, c.at..c.at + c.removed.len(), &c.inserted);
                }
                true
            }
        };
    if !done {
        if let Some(panel) = &mut s.history.panel {
            panel.error = Some(STALE.into());
        }
        return;
    }
    s.history.panel = None;
    tx.cancel_wake(WAKE);
    s.edited(index, tx);
    s.focus_active(tx);
}

fn keep_history(s: &mut State, _: &mut Tx) {
    s.history.confirm_clear = false;
}

/// Forgets open notes' undo steps and every note's kept ones.
fn clear_history(s: &mut State, _: &mut Tx) {
    s.history.confirm_clear = false;
    for note in &mut s.notes {
        note.edit.clear_history();
        note.tree = Tree::new(&note.edit.text);
    }
    if let Err(err) = s.history.clear_undo() {
        s.ui.error = Some(format!("Couldn’t remove saved undo history. {err}"));
    }
}

fn confirm_clear(k: &Kit, overlays: &mut Vec<El>) {
    let actions = row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new("Cancel")
                .on_press(keep_history)
                .build(k)
                .key("cancel-clear-undo-history"),
        )
        .child(
            crate::ui::danger_button(k, "Clear")
                .on_press(clear_history)
                .build(k)
                .key("confirm-clear-undo-history"),
        );
    Dialog::alert("clear-undo", "Clear undo history?")
        .description("Open and closed notes lose their undo steps. You can’t undo this.")
        .open(true)
        .width(400.0)
        .fit()
        .close_button(false)
        .on_close_tx(keep_history)
        .child(actions)
        .build(k, overlays);
}

/// Arrows, Home, End, Page Up/Down, Return and Escape while the History panel is open.
pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.history.confirm_clear {
        return false;
    }
    let Some(panel) = &s.history.panel else {
        return false;
    };
    if event.mods == Mods::CMD
        && let Some(mode) = Mode::ALL
            .into_iter()
            .find(|mode| event.key == Key::Command(mode.button().3))
    {
        if mode != Mode::Rendered || s.notes[panel.note].is_formatted() {
            s.history.mode = mode;
        }
        return true;
    }
    if event.key == Key::Escape {
        close(s, tx);
        return true;
    }
    if panel.matches.is_empty() {
        return false;
    }
    let last = panel.matches.len() - 1;
    let at = panel.selected;
    let in_list = tx.focus_within(LIST);
    let level = |sel: usize| panel.all_entries[panel.matches[sel]].level;
    let next = match event.key {
        Key::Down => Some(at.map_or(0, |i| (i + 1).min(last))),
        Key::Up => Some(at.map_or(0, |i| i.saturating_sub(1))),
        Key::Home => Some(0),
        Key::End => Some(last),
        Key::PageDown | Key::PageUp => {
            let scroller = shown_mode(s, panel).scroller();
            tx.scroll_page(scroller, if event.key == Key::PageDown { 1 } else { -1 });
            return true;
        }
        // As in a tree, Left goes to the item holding this one, Right to the first it holds.
        Key::Left if panel.all_steps && in_list => {
            at.and_then(|i| (0..i).rev().find(|&j| level(j) < level(i)))
        }
        Key::Right if panel.all_steps && in_list => at
            .filter(|&i| i < last && level(i + 1) > level(i))
            .map(|i| i + 1),
        Key::Enter => {
            act(s, tx);
            return true;
        }
        _ => return false,
    };
    if let Some(next) = next {
        select(s, next, Some(tx));
        if next == 0 {
            tx.scroll_to_instant(LIST, 0.0, 0.0);
        } else {
            tx.scroll_into_view_in(LIST, entry_key(s, next));
        }
    }
    true
}

/// The element key of filtered entry `at`.
fn entry_key(s: &State, at: usize) -> String {
    let Some(panel) = &s.history.panel else {
        return String::new();
    };
    let Some(&idx) = panel.matches.get(at) else {
        return String::new();
    };
    target_key(panel.all_entries[idx].target)
}

fn target_key(target: Target) -> String {
    match target {
        Target::Step(step) => format!("history-step-{}", step.map_or(-1, |i| i as isize)),
        Target::Point(step) => format!("history-point-{}", step.map_or(-1, |i| i as isize)),
        Target::Version(at) => format!("history-version-{at}"),
        Target::Git(at) => format!("history-git-{at}"),
    }
}

fn entry_row(
    entry: &Entry,
    at: usize,
    selected: bool,
    is_current: bool,
    words: &[String],
    theme: &Colors,
) -> El {
    let (ink, muted, accent) = (color(theme.ink), color(theme.muted), color(theme.accent));
    let title_style = TextStyle {
        weight: if is_current { 600.0 } else { 500.0 },
        ..UI
    }
    .lh(18.0);
    let indent = (entry.level.saturating_sub(1)).min(8) as f32 * metrics::SPACE_3;
    let title = if matches!(entry.target, Target::Git(_)) && entry.title == TRANSIENT {
        marked_italic
    } else {
        marked
    };
    let mut top = row().w_full().gap(metrics::SPACE_2).center_y().child(
        title(
            &entry.title,
            &marks(&entry.title, words),
            title_style,
            ink,
            accent,
        )
        .grow(1.0)
        .min_w(0.0),
    );
    if !entry.meta.is_empty() {
        let meta = if matches!(entry.target, Target::Git(_)) {
            ui::path(
                text(entry.meta.clone()).font(peek::small()),
                0..entry.meta.len(),
                theme,
            )
        } else {
            text(entry.meta.clone()).font(peek::small()).color(muted)
        };
        top = top.child(meta);
    }
    let mut copy = col().grow(1.0).min_w(0.0).child(top);
    if !entry.subtitle.is_empty() {
        copy = copy.child(marked(
            &entry.subtitle,
            &marks(&entry.subtitle, words),
            peek::small(),
            muted,
            accent,
        ));
    }
    row()
        .key(target_key(entry.target))
        .role("option")
        .label(if entry.subtitle.is_empty() {
            entry.title.clone()
        } else {
            format!("{}, {}", entry.title, entry.subtitle)
        })
        .a11y_selected(selected)
        .w_full()
        .h(ROW_HEIGHT)
        .pl(10.0 + indent)
        .pr(10.0)
        .center_y()
        .radius(metrics::RADIUS_CONTROL)
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            select(s, at, Some(tx));
        })
        .child(copy)
}

fn entry_list(s: &State, panel: &Panel, theme: &Colors) -> El {
    let words = words(&panel.query.text);
    let current = s.notes[panel.note].tree.current;
    let git_path = panel.git.as_ref().map(|g| g.current_path.as_str());
    let mut list = col().w_full().padding(metrics::MENU_PADDING);
    let mut y = metrics::MENU_PADDING;
    let mut before: Option<Section> = None;
    let lower = s.ui.prefs.lowercase_ui;
    let heading_style = TextStyle {
        weight: 500.0,
        ..UI
    };
    for (at, &idx) in panel.matches.iter().enumerate() {
        let entry = &panel.all_entries[idx];
        if !panel.all_steps && before != Some(entry.section) {
            let gap = if before.is_some() {
                peek::NOTE_GAP
            } else {
                0.0
            };
            before = Some(entry.section);
            let (label, detail) = match entry.section {
                Section::Local => ("Local snapshots", None),
                Section::Git => ("Git commits", git_path),
                Section::Steps => ("Undo tree", None),
            };
            list = list.child(
                peek::section_heading(
                    text(ui::case(lower, label))
                        .font(heading_style)
                        .color(color(theme.ink)),
                    detail,
                    theme,
                )
                .mt(gap),
            );
            y += gap + peek::HEADING_HEIGHT;
        }
        if panel.selected == Some(at) {
            list = list.child(selection(y, ROW_HEIGHT, theme));
        }
        y += ROW_HEIGHT;
        let is_current = entry.target == Target::Step(current);
        list = list.child(entry_row(
            entry,
            at,
            panel.selected == Some(at),
            is_current,
            &words,
            theme,
        ));
    }
    list
}

fn diff_counts(stats: Option<(usize, usize)>, theme: &Colors) -> Option<El> {
    let (adds, dels) = stats?;
    if adds == 0 && dels == 0 {
        return None;
    }
    let mono = TextStyle::new(type_scale::XS, 500.0).family(Family::Named(type_scale::FONT_MONO));
    Some(
        row()
            .gap(metrics::SPACE_2)
            .center_y()
            .children((adds > 0).then(|| {
                text(format!("+{adds}"))
                    .font(mono)
                    .color(color(theme.status_success))
            }))
            .children((dels > 0).then(|| {
                text(format!("−{dels}"))
                    .font(mono)
                    .color(color(theme.status_danger))
            })),
    )
}

fn expand_gap(s: &mut State, gap: usize) {
    if let Some(panel) = &mut s.history.panel {
        panel.diff.expand(gap);
    }
}

/// The chosen mode, or source for a note that has nothing to render.
fn shown_mode(s: &State, panel: &Panel) -> Mode {
    match s.history.mode {
        Mode::Rendered if !s.notes[panel.note].is_formatted() => Mode::Source,
        mode => mode,
    }
}

fn preview_pane(s: &State, panel: &Panel, theme: &Colors, k: &Kit) -> El {
    let muted = color(theme.muted);
    let loading = panel.git_preview_job.is_some();
    let message = |copy: String| {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(metrics::SPACE_4)
            .py(metrics::SPACE_4)
            .child(
                text(copy)
                    .key("history-preview")
                    .font(UI)
                    .color(muted)
                    .wrap(),
            )
    };
    let body = if loading {
        message("Loading revision…".into())
    } else if let Some(msg) = &panel.git_preview_error {
        message(msg.clone())
    } else if panel.selected.is_none() {
        message("Choose a version to see what returning to it changes.".into())
    } else if let Some(version) = &panel.version
        && shown_mode(s, panel) != Mode::Changes
    {
        history_view::page(s, panel.note, version, shown_mode(s, panel), theme, k)
    } else if panel.preview_same {
        message("The text is the same as now.".into())
    } else {
        history_diff::view(&panel.diff, s.history.show_unmodified, theme, k, expand_gap)
    };
    col()
        .key(PREVIEW)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .border_sides([0.0, 0.0, 0.0, 1.0], color(theme.border))
        .children(panel.error.as_ref().map(|error| {
            text(error.clone())
                .key("history-error")
                .font(UI)
                .color(color(theme.status_danger))
                .px(metrics::SPACE_4)
                .pt(metrics::SPACE_3)
                .wrap()
        }))
        .child(body)
}

fn empty(s: &State, panel: &Panel, height: f32, theme: &Colors) -> El {
    let (title, detail) = if panel.git_loading && !panel.all_steps {
        ("Looking for history…", "")
    } else if !panel.all_entries.is_empty() {
        (
            "No matching history",
            "Clear the filter to see all entries.",
        )
    } else if panel.all_steps {
        (
            "No undo history yet",
            "Your edits and undo branches appear here as you edit this note.",
        )
    } else {
        (
            "No versions yet",
            "Saved versions, Git commits, and edit checkpoints appear here as you edit and save this note.",
        )
    };
    peek::empty_panel(
        &icons::HISTORY,
        title,
        detail,
        Some("history-empty"),
        height,
        s.ui.prefs.lowercase_ui,
        theme,
    )
}

fn mode_buttons(s: &State, panel: &Panel, k: &Kit) -> El {
    let shown = shown_mode(s, panel);
    let formatted = s.notes[panel.note].is_formatted();
    row().key("history-show").gap(2.0).center_y().children(
        Mode::ALL
            .into_iter()
            .filter(|&mode| formatted || mode != Mode::Rendered)
            .map(|mode| {
                let (key, name, glyph, digit) = mode.button();
                let label = format!("{} (⌘{digit})", ui::case(s.ui.prefs.lowercase_ui, name));
                ui::tool(key, &label, glyph, shown == mode, k)
                    .preserve_focus_on_press(true)
                    .on_press(move |s: &mut State, _tx: &mut Tx| s.history.mode = mode)
            }),
    )
}

pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    if s.history.confirm_clear {
        return confirm_clear(k, overlays);
    }
    let Some(panel) = &s.history.panel else {
        return;
    };
    let lower = s.ui.prefs.lowercase_ui;
    let muted = color(theme.muted);
    let field = query_field(
        &panel.query,
        "Filter history",
        ui::case(lower, "Filter history…"),
        theme,
    )
    .key(QUERY)
    .on_edit(|s: &mut State| &mut s.history.panel.as_mut().expect("history panel").query)
    .on_input_change(filter)
    .on_input_key(on_key)
    .on_submit(act);

    let (matching, all) = (panel.matches.len(), panel.all_entries.len());
    let count = (all > 0).then(|| {
        let label = if matching == all {
            all.to_string()
        } else {
            format!("{matching} of {all}")
        };
        text(label)
            .key("history-count")
            .role("status")
            .font(peek::small())
            .color(muted)
    });
    let mode_labels = [ui::case(lower, "Versions"), ui::case(lower, "Undo tree")];
    let mode_refs = [mode_labels[0].as_str(), mode_labels[1].as_str()];
    let modes = SegmentedControl::new(&mode_refs, Some(usize::from(panel.all_steps)))
        .label(ui::case(lower, "History view"))
        .fit()
        .segment_key(0, "history-versions")
        .segment_key(1, "history-undo-tree")
        .on_pick(|s: &mut State, i: usize, tx: &mut Tx| {
            list(s, i == 1, None, Some(tx));
            tx.scroll_to_instant(LIST, 0.0, 0.0);
            tx.focus(QUERY, false);
        })
        .build(k)
        .key("history-mode");
    let controls = row()
        .gap(metrics::SPACE_3)
        .center_y()
        .children(count)
        .child(modes);
    let search = search_bar(field, Some(controls), "Close history", close, theme, k);

    let height = peek::panel_height(cx.window_size().1);
    let width = (cx.window_size().0 - 32.0).min(peek::WIDTH);
    let body = if panel.matches.is_empty() {
        empty(s, panel, height, theme)
    } else {
        let rows = col()
            .key(LIST)
            .w((width * peek::LIST_SHARE).round())
            .h_full()
            .scroll(ScrollSpec::default())
            .role("listbox")
            .label("History")
            .child(entry_list(s, panel, theme));
        row()
            .w_full()
            .h(height)
            .min_h(0.0)
            .child(rows)
            .child(preview_pane(s, panel, theme, k))
    };

    let hint = |keys: &[&str], label: &str| hint(s, keys, label, theme, k);
    let action_label = if panel.all_steps {
        "Jump here"
    } else {
        "Restore"
    };
    let footer = if panel.matches.is_empty() {
        let name = ui::display_name(&s.notes[panel.note].title, s.ui.prefs.hide_md_extensions);
        hint_bar(theme)
            .child(peek::scope_badge(&icons::FILE_TEXT, name, theme))
            .child(spacer())
            .child(hint(&["esc"], "Close"))
    } else {
        let usable = can_act(s, panel);
        hint_bar(theme)
            .child(hint(&["↑", "↓"], "Navigate"))
            .child(spacer())
            .children(
                diff_counts(panel.preview_stats, theme)
                    .map(|counts| counts.key("history-diff-counts")),
            )
            .children((shown_mode(s, panel) == Mode::Changes).then(|| {
                IconButton::new(&icons::CHEVRONS_UP_DOWN)
                    .help(ui::case(
                        lower,
                        if s.history.show_unmodified {
                            "Hide unmodified lines"
                        } else {
                            "Show unmodified lines"
                        },
                    ))
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(rune_kit::ControlSize::Small)
                    .pressed(s.history.show_unmodified)
                    .on_press(|s: &mut State, _tx: &mut Tx| {
                        s.history.show_unmodified = !s.history.show_unmodified;
                    })
                    .build(k)
                    .key("history-unmodified")
            }))
            .child(mode_buttons(s, panel, k))
            .child(
                Button::new(ui::case(lower, action_label))
                    .variant(ButtonVariant::Submit)
                    .control_size(rune_kit::ControlSize::Small)
                    .disabled(!usable)
                    .on_press(act)
                    .build(k)
                    .key(if panel.all_steps {
                        "history-jump"
                    } else {
                        "history-restore"
                    }),
            )
            .child(hint(&["esc"], "Close"))
    };
    dialog(
        "History",
        peek::WIDTH,
        [search, body, footer],
        close,
        cx,
        theme,
        k,
        overlays,
    );
}
