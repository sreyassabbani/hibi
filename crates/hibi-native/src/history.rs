//! Local, path-scoped snapshots of saved documents, the note's undo tree, and Git file history.
//! Shown in the same list-and-preview overlay primitives as backlinks and workspace search.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, PoisonError,
    mpsc::{Receiver, TryRecvError},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hibi_theme::{Colors, metrics, type_scale};
use hibi_workspace::git;
use rune::{
    Cx, El, Family, Key, KeyEvent, Mods, ScrollSpec, TextEdit, TextStyle, Tx, WakeKey, col, el,
    row, spacer, text,
};
use rune_kit::{Button, Dialog, IconButton, IconButtonVariant, Kit, ScrollBar, SegmentedControl};

#[path = "history_apply.rs"]
mod apply;
#[path = "history_compare.rs"]
mod compare;
#[path = "history_controls.rs"]
mod controls;
#[path = "history_find.rs"]
mod find;
#[path = "history_load.rs"]
mod load;
#[path = "history_preview.rs"]
mod preview;
#[path = "history_restore.rs"]
mod restore;
#[path = "history_scenes.rs"]
mod scenes;
#[path = "history_selection.rs"]
mod selection;
#[path = "history_tips.rs"]
mod tips;

pub(crate) use compare::pick_second;
pub(crate) use find::Hit;
use preview::refresh;
pub use scenes::{
    blocks_scene, code_scene, code_source_scene, compare_rendered_scene, compare_scene, day_scene,
    git_scene, kinds_scene, passage_rendered_scene, passage_scene, points_scene, put_back_scene,
    rendered_scene, search_scene, source_scene, steps_scene, timeline_scene, unfolded_scene,
    words_scene, words_source_scene,
};
pub(crate) use selection::{menu as selection_menu, selected};
pub(crate) use tips::scrolled as tip_scrolled;

use load::{
    Loaded, Reads, Repo, commit_moment, keep_git, keep_texts, load_git, local_moments,
    read_commits, read_moments, read_versions, spawn, take_versions,
};

use crate::history_diff;
use crate::history_list::{self as list, Item, LIST};
use crate::history_source;
use crate::history_timeline::{
    self as timeline, Expanded, Input, Moment, Row, Timeline, system_zone,
};
use crate::history_view::{self, Show};
use crate::palette::{hint, hint_bar, query_field, search_bar, tall_dialog};
use crate::peek;
use crate::undo_tree::Tree;
use crate::{State, UI, color, icons, session::Origin, ui, undo_history};

const LIMIT: usize = 100;
const GIT_LIMIT: usize = 200;
const MAX_TOTAL: u64 = 64 * 1024 * 1024;
const MAX_COPY: u64 = 2 * 1024 * 1024;
/// How much commit text is read when History opens. Older commits are read when looked at.
const TEXT_CAP: u64 = 32 * 1024 * 1024;
const GAP_MS: u128 = 180_000;
/// How long opening waits for the saved versions, so a small note's list appears whole. A
/// slower read carries on behind the panel.
#[cfg(not(test))]
const LOCAL_WAIT: Duration = Duration::from_millis(12);

const QUERY: &str = "history-query";
const PREVIEW: &str = "history-preview-pane";
const WAKE: WakeKey = WakeKey::new(0x4849_4853);
/// The panel's width at most, and its height as a share of the window's.
const WIDTH: f32 = 1240.0;
const HEIGHT_SHARE: f32 = 0.85;
/// The list's width, and its share of a panel too narrow for that.
const LIST_WIDTH: f32 = 224.0;
const LIST_SHARE: f32 = 0.38;
const NARROW: f32 = 590.0;
const FOOTER_HEIGHT: f32 = 44.0;
/// The footer's caption is cut short, then dropped, as the panel narrows. The Escape hint and
/// the counts follow.
const CAPTION_WIDTH: f32 = 640.0;
const COUNTS_WIDTH: f32 = 420.0;
const HINT_WIDTH: f32 = 520.0;
/// Below this Restore doesn't say which version.
const DATED_WIDTH: f32 = 720.0;
/// What a button adds around its words.
const BUTTON_PADDING: f32 = 26.0;
const DELETED: &str = "This file was deleted in this commit.";
const STALE: &str = "The note changed while History was open. Open it again.";

#[derive(Default)]
pub struct History {
    pub folder: Option<PathBuf>,
    panel: Option<Panel>,
    /// How the preview shows a version, for this and every later one.
    show: Show,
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
    /// Stands in for [`TEXT_CAP`] in tests.
    #[cfg(test)]
    pub text_cap: Option<u64>,
    /// Stands in for [`GIT_LIMIT`] in tests.
    #[cfg(test)]
    pub git_limit: Option<usize>,
    /// Stands in for [`LOCAL_WAIT`] in tests, which otherwise wait for every version.
    #[cfg(test)]
    pub local_wait: Option<Duration>,
}

struct Panel {
    note: usize,
    /// Whether the note's display math is Typst's.
    typst: bool,
    /// The note as the panel read it: its revision, its text, and the saved versions and
    /// undo points listed.
    revision: u64,
    now: Arc<str>,
    /// The undo points listed, and which of `versions` are.
    points: Vec<Moment<Target>>,
    shown: Vec<bool>,
    versions: Vec<Version>,
    /// The texts of saved versions and commits, as far as they are read.
    texts: HashMap<Target, Arc<str>>,
    /// Why a moment's text can't be shown.
    unreadable: HashMap<Target, String>,
    repo: Option<Repo>,
    /// The saved versions, being read.
    local_job: Option<Receiver<(usize, io::Result<String>)>>,
    git_job: Option<Receiver<io::Result<Option<Loaded>>>>,
    /// Commits the first read left out, being read now.
    load_job: Option<(Vec<usize>, Receiver<Reads>)>,
    all_steps: bool,
    query: TextEdit,
    timeline: Timeline<Target>,
    rows: Vec<Row<Target>>,
    /// The days that are open.
    expanded: Expanded<Target>,
    /// What the list shows: the rows, the filter's matches or the undo tree.
    items: Vec<Item>,
    /// Entries there are to list, before filtering.
    total: usize,
    selected: Option<timeline::Key<Target>>,
    /// The other row being compared with `selected`, if two are.
    second: Option<timeline::Key<Target>>,
    /// The row the person chose, which `selected` returns to when a filter that hid it lets it
    /// be seen again. Until they choose one, `selected` follows what Git brings.
    pinned: Option<timeline::Key<Target>>,
    shows: Shows,
    /// Whether the preview shows what changed between two texts, rather than one.
    compared: bool,
    /// Set until Git's commits come, when History is to open on the note against its last backup.
    against_backup: bool,
    diff: history_diff::Diff,
    /// The changes of the formatted page.
    page: history_diff::Diff,
    /// Whether the formatted page is wanted, and the colors it is read with.
    rendered: bool,
    colors: Colors,
    /// The version's source, when it is shown alone.
    plain: Option<history_source::Plain>,
    /// What the filter found in the versions' texts.
    find: find::Find,
    /// The diff row holding the first marked phrase, and the last one scrolled to.
    found_row: Option<String>,
    jumped: Option<(
        Option<timeline::Key<Target>>,
        Option<timeline::Key<Target>>,
        Show,
        String,
    )>,
    /// The selected version's own text.
    version: Option<history_view::Version>,
    stats: Option<(usize, usize)>,
    /// What the footer says of the preview.
    caption: String,
    /// The passage the timeline is of, rather than the whole note.
    scope: Option<selection::Scope>,
    error: Option<String>,
    tips: tips::Tips,
    /// What a capture gives the keyboard once it's drawn.
    scene_focus: Option<&'static str>,
}

/// What the preview pane has for the selected row.
#[derive(Default)]
enum Shows {
    #[default]
    Nothing,
    Loading,
    Message(String),
    /// The two compared don't differ: said alone over the lines, and above the formatted text.
    Same(String),
    /// What changed between two.
    Text,
    /// One version.
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    /// A step taken along undo and redo, from All steps.
    Step(Option<usize>),
    /// A point, returned to as one new edit.
    Point(Option<usize>),
    Version(usize),
    /// By place in [`Repo::commits`].
    Git(usize),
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

fn read(path: &Path) -> io::Result<String> {
    let mut source = String::new();
    fs::File::open(path)?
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

    /// Whether the open panel is still reading what it lists.
    #[cfg(test)]
    pub fn loading(&self) -> bool {
        self.panel.as_ref().is_some_and(|panel| {
            panel.local_job.is_some()
                || panel.git_job.is_some()
                || panel.load_job.is_some()
                || panel
                    .scope
                    .as_ref()
                    .is_some_and(|scope| scope.busy() || scope.reading())
        })
    }

    /// Where the passage History is narrowed to stands in its note.
    #[cfg(test)]
    pub fn passage_now(&self) -> Option<std::ops::Range<usize>> {
        let scope = self.panel.as_ref()?.scope.as_ref();
        scope.map(selection::Scope::range)
    }

    /// The phrases marked in the preview: in a diff's removed lines, then in the rest.
    #[cfg(test)]
    pub fn marked(&self) -> (Vec<String>, Vec<String>) {
        self.panel
            .as_ref()
            .map_or_else(Default::default, |panel| match &panel.plain {
                Some(plain) => (Vec::new(), plain.marked()),
                None => panel.diff.marked(),
            })
    }

    /// Whether a History dialog is up.
    /// The formatted page `id`, while it is the one shown.
    pub(crate) fn page(&mut self, id: u64) -> Option<&mut history_view::Version> {
        let version = self.panel.as_mut()?.version.as_mut()?;
        version.is(id).then_some(version)
    }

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
            if last.size == source.len() as u64 && read(&last.path)? == source {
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

/// Merges what the panel holds into one timeline. Only for when moments or texts change.
/// `wait` is how long the passage of a selection may take before it is left to the poll.
fn rebuild(panel: &mut Panel, now: u64, wait: Duration, wake: Option<rune::Waker>) {
    let (mut commits, mut older) = (Vec::new(), None);
    if let Some(repo) = &panel.repo {
        commits = (0..repo.listed)
            .map(|i| commit_moment(panel, repo, i))
            .collect();
        older = (repo.commits.len() > repo.listed).then(|| commit_moment(panel, repo, repo.listed));
    }
    let input = Input {
        now: panel.now.clone(),
        local: read_moments(panel),
        commits,
        older,
    };
    let whole = Timeline::new(input, now, system_zone);
    selection::follow_back(panel, whole, now, wait, wake);
}

/// Fills the list and settles what is selected in it.
fn relist(s: &mut State) {
    let now = s.history.now();
    let lower = s.ui.prefs.lowercase_ui;
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let tree = &s.notes[panel.note].tree;
    let query = panel.query.text.trim();
    let initial = if panel.all_steps {
        let steps = list::steps(tree, now, lower);
        panel.total = steps.len();
        panel.items = list::filter_steps(steps, query);
        timeline::Key::Moment(Target::Step(tree.current))
    } else {
        // New moments on its day, or a filter, can leave a chosen moment inside a closed day.
        if query.is_empty() {
            for key in [panel.pinned, panel.second].into_iter().flatten() {
                panel.timeline.reveal(&mut panel.expanded, key);
            }
        }
        panel.rows = panel.timeline.rows(&panel.expanded);
        let deleted = panel.unreadable.iter();
        let deleted = deleted.filter(|(_, why)| *why == DELETED);
        panel.find.search(
            &panel.timeline,
            query,
            &deleted.map(|(&id, _)| id).collect(),
        );
        panel.total = panel.timeline.moments().count();
        let following = panel.scope.as_ref().is_some_and(selection::Scope::busy);
        panel.items = if panel.total == 0 || following {
            Vec::new()
        } else if query.is_empty() {
            list::rows(&panel.timeline, &panel.rows, lower)
        } else {
            list::matches(&panel.timeline, query, &panel.find.found.hits, lower)
        };
        panel.timeline.opening()
    };
    let found = match panel.pinned {
        Some(pinned) => compare::resolve(panel, pinned)
            .or_else(|| panel.selected.and_then(|key| compare::resolve(panel, key))),
        None => compare::resolve(panel, initial),
    };
    let second = panel.second.and_then(|key| compare::resolve(panel, key));
    // Should the first of two compared rows go, the other is left selected.
    panel.selected = found
        .or(second)
        .or_else(|| panel.items.first().map(|item| item.key));
    panel.second = second.filter(|&key| Some(key) != panel.selected);
}

/// Reads the note as it is now and lists its versions, or its undo tree.
fn open_list(s: &mut State, all_steps: bool, tx: Option<&mut Tx>) {
    let now = s.history.now();
    let (wait, wake) = (s.history.local_wait(), s.waker.clone());
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let note = &s.notes[panel.note];
    // A passage is only known in the text it was chosen in.
    if note.edit.text != *panel.now {
        panel.scope = None;
    }
    panel.all_steps = all_steps;
    panel.pinned = None;
    panel.selected = None;
    panel.second = None;
    panel.against_backup = false;
    panel.revision = note.tree.revision;
    panel.now = note.edit.text.as_str().into();
    (panel.points, panel.shown) = local_moments(&panel.versions, &note.tree, now);
    rebuild(panel, now, wait, wake);
    relist(s);
    refresh(s, tx);
}

/// Lists the saved versions of note `index` and starts reading them.
fn new_panel(s: &State, index: usize) -> Panel {
    let note = &s.notes[index];
    let now: Arc<str> = note.edit.text.as_str().into();
    let empty = Input {
        now: now.clone(),
        local: Vec::new(),
        commits: Vec::new(),
        older: None,
    };
    let mut panel = Panel {
        note: index,
        typst: s.typst_display_math(index),
        revision: note.tree.revision,
        now,
        points: Vec::new(),
        shown: Vec::new(),
        versions: Vec::new(),
        texts: HashMap::new(),
        unreadable: HashMap::new(),
        repo: None,
        local_job: None,
        git_job: None,
        load_job: None,
        all_steps: false,
        query: TextEdit::new(""),
        timeline: Timeline::new(empty, s.history.now(), system_zone),
        rows: Vec::new(),
        expanded: Expanded::new(),
        items: Vec::new(),
        total: 0,
        selected: None,
        second: None,
        pinned: None,
        shows: Shows::Nothing,
        compared: false,
        against_backup: false,
        diff: history_diff::Diff::default(),
        page: history_diff::Diff::default(),
        rendered: false,
        colors: s.ui.scheme(false).colors,
        plain: None,
        find: find::Find::default(),
        found_row: None,
        jumped: None,
        version: None,
        stats: None,
        caption: String::new(),
        scope: None,
        error: None,
        tips: tips::Tips::default(),
        scene_focus: None,
    };
    if let Origin::File(path) = &note.origin
        && let Some(dir) = s.history.directory(path)
    {
        match entries(&dir) {
            Ok(versions) => panel.versions = versions,
            Err(err) => panel.error = Some(format!("Couldn’t read history. {err}")),
        }
    }
    panel.local_job = read_versions(&panel.versions, s.waker.clone());
    panel
}

impl History {
    fn text_cap(&self) -> u64 {
        #[cfg(test)]
        if let Some(cap) = self.text_cap {
            return cap;
        }
        TEXT_CAP
    }

    fn local_wait(&self) -> Duration {
        #[cfg(test)]
        return self.local_wait.unwrap_or(Duration::from_secs(10));
        #[cfg(not(test))]
        LOCAL_WAIT
    }

    fn git_limit(&self) -> usize {
        #[cfg(test)]
        if let Some(limit) = self.git_limit {
            return limit;
        }
        GIT_LIMIT
    }
}

/// Reads commits the first read left out. One read runs at a time: when it ends, the preview
/// asks again for what it still needs.
fn read_more(s: &mut State, which: Vec<usize>, tx: Option<&mut Tx>) {
    let wake = s.waker.clone();
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    if panel.load_job.is_some() {
        return;
    }
    let Some(repo) = &panel.repo else {
        return;
    };
    let repo = Repo {
        root: repo.root.clone(),
        current_path: repo.current_path.clone(),
        commits: which.iter().map(|&i| repo.commits[i].clone()).collect(),
        listed: which.len(),
    };
    let asked = which.clone();
    let job = spawn(wake, move || {
        let all: Vec<usize> = (0..asked.len()).collect();
        read_commits(&repo, &all, u64::MAX)
            .into_iter()
            .map(|(i, text)| (asked[i], text))
            .collect()
    });
    panel.load_job = Some((which, job));
    if let Some(tx) = tx {
        tx.wake_at_key(WAKE, tx.clock() + 1.0 / 60.0);
    }
}

fn start_git(s: &mut State, index: usize, tx: &mut Tx) {
    let Origin::File(path) = &s.notes[index].origin else {
        return;
    };
    let path = path.clone();
    if !git::might_have_repo(&path) {
        return;
    }
    let (limit, cap) = (s.history.git_limit(), s.history.text_cap());
    let wake = s.waker.clone();
    if let Some(panel) = &mut s.history.panel {
        panel.git_job = Some(spawn(wake, move || load_git(&path, limit, cap)));
    }
    tx.wake_at_key(WAKE, tx.clock() + 1.0 / 60.0);
}

pub fn show(s: &mut State, tx: &mut Tx) {
    let Some(index) = s.active_note() else { return };
    show_for(s, index, None, tx);
}

/// History of what the pane in use has selected.
pub fn show_selection(s: &mut State, tx: &mut Tx) {
    let Some(index) = s.active_note().filter(|_| selection::selected(s)) else {
        return;
    };
    let scope = selection::scope_of(&s.notes[index]);
    show_for(s, index, scope, tx);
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
    show_for(s, index, None, tx);
}

/// Opens History on what has changed in a file since its last backup.
pub fn show_since_backup(s: &mut State, path: &str, tx: &mut Tx) {
    show_entry(s, path, tx);
    if let Some(panel) = &mut s.history.panel
        && panel.git_job.is_some()
    {
        panel.against_backup = true;
        refresh(s, Some(tx));
    }
}

/// Selects the note now against the newest commit of it, once Git has listed them.
fn open_against_backup(panel: &mut Panel) {
    if !std::mem::take(&mut panel.against_backup) || panel.repo.is_none() {
        return;
    }
    let last = timeline::Key::Moment(Target::Git(0));
    if panel.timeline.restore(last).is_some() {
        panel.selected = Some(last);
        panel.pinned = Some(last);
        panel.second = Some(timeline::Key::Now);
    }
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
        show_for(s, index, None, tx);
    }
}

fn show_for(s: &mut State, index: usize, scope: Option<selection::Scope>, tx: &mut Tx) {
    let mut panel = new_panel(s, index);
    panel.scope = scope;
    let wait = s.history.local_wait();
    if !wait.is_zero() {
        take_versions(&mut panel, Some(Instant::now() + wait));
    }
    let reading = panel.local_job.is_some();
    s.history.panel = Some(panel);
    open_list(s, false, Some(tx));
    let following = s.history.panel.as_ref().and_then(|p| p.scope.as_ref());
    if reading || following.is_some_and(selection::Scope::busy) {
        tx.wake_at_key(WAKE, tx.clock() + 1.0 / 60.0);
    }
    start_git(s, index, tx);
    tx.focus_when_shown(QUERY, false);
}

pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let tip = tips::poll(s, now);
    let Some(panel) = &mut s.history.panel else {
        return false;
    };
    let (mut updated, mut changed) = (tip, false);
    if let Some(key) = panel.scene_focus.take() {
        tx.focus_when_shown(key, true);
    }
    if take_versions(panel, None) {
        (updated, changed) = (true, true);
    }
    if let Some(job) = &panel.git_job {
        match job.try_recv() {
            Err(TryRecvError::Empty) => {}
            result => {
                panel.git_job = None;
                updated = true;
                match result {
                    // A repository without a commit of this file adds nothing.
                    Ok(Ok(Some(loaded))) if !loaded.repo.commits.is_empty() => {
                        keep_git(panel, loaded);
                        changed = true;
                    }
                    Ok(Err(err)) => {
                        panel.error = Some(format!("Couldn’t read Git history. {err}"));
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some((asked, job)) = &panel.load_job {
        let texts = match job.try_recv() {
            Err(TryRecvError::Empty) => None,
            Ok(texts) => Some(texts),
            Err(TryRecvError::Disconnected) => Some(
                asked
                    .iter()
                    .map(|&i| (i, Err(io::Error::other("Git stopped."))))
                    .collect(),
            ),
        };
        if let Some(texts) = texts {
            panel.load_job = None;
            keep_texts(panel, texts);
            (updated, changed) = (true, true);
        }
    }

    let clock = s.history.now();
    let (wait, wake) = (s.history.local_wait(), s.waker.clone());
    let mut relisting = false;
    if let Some(panel) = &mut s.history.panel {
        if changed {
            rebuild(panel, clock, wait, wake);
        }
        if panel.against_backup && panel.git_job.is_none() {
            open_against_backup(panel);
            updated = true;
            relisting = true;
        }
        let followed = selection::take(panel, clock);
        updated |= followed;
        // The undo tree has nothing from Git in it.
        relisting |= (changed || followed) && !panel.all_steps;
    }
    if relisting {
        relist(s);
        refresh(s, Some(tx));
        reveal_selected(s, tx);
    }
    selection::read_on(s, Some(tx));

    let busy = s.history.panel.as_ref().is_some_and(|panel| {
        panel.local_job.is_some()
            || panel.git_job.is_some()
            || panel.load_job.is_some()
            || panel.scope.as_ref().is_some_and(selection::Scope::busy)
    });
    if busy {
        tx.wake_at_key(WAKE, now + 1.0 / 60.0);
    } else {
        tx.cancel_wake(WAKE);
    }
    updated
}

fn close(s: &mut State, tx: &mut Tx) {
    s.history.panel = None;
    tx.cancel_wake(WAKE);
    s.focus_active(tx);
}

/// The rows of the open list.
pub(crate) fn items(s: &State) -> &[Item] {
    s.history.panel.as_ref().map_or(&[], |panel| &panel.items)
}

/// Chooses the row `key`, as a person does.
pub(crate) fn pick(s: &mut State, key: timeline::Key<Target>, tx: Option<&mut Tx>) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    if !panel.items.iter().any(|item| item.key == key) {
        return;
    }
    panel.selected = Some(key);
    panel.second = None;
    panel.pinned = Some(key);
    panel.against_backup = false;
    refresh(s, tx);
}

/// Chooses row `at` of the list.
pub(crate) fn select(s: &mut State, at: usize, tx: Option<&mut Tx>) {
    if let Some(key) = items(s).get(at).map(|item| item.key) {
        pick(s, key, tx);
    }
}

/// Scrolls the list to the selected row, if it is out of view.
fn reveal_selected(s: &State, tx: &mut Tx) {
    if let Some(key) = s.history.panel.as_ref().and_then(|panel| panel.selected) {
        tx.scroll_into_view_in(LIST, list::element_key(key));
    }
}

/// Opens or closes the day row `day`. A selection inside a closing day moves to it.
pub(crate) fn set_open(s: &mut State, day: timeline::Key<Target>, open: bool, tx: &mut Tx) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let before = (panel.selected, panel.second);
    if !open {
        compare::close_day(panel, day);
    }
    panel.timeline.set_expanded(&mut panel.expanded, day, open);
    relist(s);
    if s.history
        .panel
        .as_ref()
        .is_some_and(|p| (p.selected, p.second) != before)
    {
        refresh(s, Some(tx));
    }
    follow_selection(day, tx);
}

/// Scrolls back to the selection when opening or closing `day` moved it out of view, unless
/// that would scroll the day itself away: the person is looking at it.
fn follow_selection(day: timeline::Key<Target>, tx: &mut Tx) {
    tx.read_scroll_offset(LIST, move |s: &mut State, pos, tx| {
        let Some((pos, panel)) = pos.zip(s.history.panel.as_ref()) else {
            return;
        };
        let at = |key| panel.items.iter().position(|item| Some(item.key) == key);
        // A day below the selection leaves it where it was.
        let span = at(panel.selected)
            .zip(at(Some(day)))
            .and_then(|(selected, day)| selected.checked_sub(day));
        if span.is_some_and(|rows| (rows + 1) as f32 * list::ROW_HEIGHT <= pos.viewport[1]) {
            reveal_selected(s, tx);
        }
    });
}

/// [`filter`] for a capture, choosing the last moment found.
fn filter_scene(s: &mut State) {
    relist(s);
    select(s, items(s).len().saturating_sub(1), None);
}

fn filter(s: &mut State, tx: &mut Tx) {
    relist(s);
    refresh(s, Some(tx));
    // From the top, unless the chosen row is further down, as after clearing the filter. The
    // first two rows are in sight from there.
    let selected = s.history.panel.as_ref().and_then(|panel| panel.selected);
    if items(s)
        .iter()
        .skip(2)
        .any(|item| Some(item.key) == selected)
    {
        reveal_selected(s, tx);
    } else {
        tx.scroll_to_instant(LIST, 0.0, 0.0);
    }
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

fn confirm_clear(low: bool, k: &Kit, overlays: &mut Vec<El>) {
    let actions = row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new(ui::case(low, "Cancel"))
                .on_press(keep_history)
                .build(k)
                .key("cancel-clear-undo-history"),
        )
        .child(
            crate::ui::danger_button(k, &ui::case(low, "Clear"))
                .on_press(clear_history)
                .build(k)
                .key("confirm-clear-undo-history"),
        );
    Dialog::alert("clear-undo", ui::case(low, "Clear undo history?"))
        .description(ui::case(
            low,
            "Open and closed notes lose their undo steps. You can’t undo this.",
        ))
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
    tips::dismiss(s);
    let Some(panel) = &s.history.panel else {
        return false;
    };
    if event.key == Key::Escape {
        close(s, tx);
        return true;
    }
    if panel.items.is_empty() {
        return false;
    }
    let last = panel.items.len() - 1;
    // Arrows move from the far end of a comparison, and end it.
    let cursor = panel.second.or(panel.selected);
    let at = panel.items.iter().position(|item| cursor == Some(item.key));
    let in_list = tx.focus_within(LIST);
    let level = |i: usize| panel.items[i].level;
    let field_selects = event.mods.shift && !panel.query.text.is_empty();
    if matches!(event.key, Key::Left | Key::Right | Key::Home | Key::End) && controls::focused(tx) {
        return false;
    }
    let next = match event.key {
        Key::Down | Key::Up if event.mods == Mods::SHIFT => {
            let down = event.key == Key::Down;
            let next = at.map_or(0, |i| {
                if down {
                    (i + 1).min(last)
                } else {
                    i.saturating_sub(1)
                }
            });
            compare::extend(s, next, tx);
            return true;
        }
        // Selecting to an end of the typed filter text is the field's.
        Key::Home | Key::End if field_selects => return false,
        Key::Down => Some(at.map_or(0, |i| (i + 1).min(last))),
        Key::Up => Some(at.map_or(0, |i| i.saturating_sub(1))),
        Key::Home => Some(0),
        Key::End => Some(last),
        Key::PageDown | Key::PageUp => {
            let scroller = match controls::shown(s, panel) {
                Show::Source if !panel.compared => history_source::SOURCE_SCROLL,
                Show::Source => "history-diff/scroll",
                Show::Rendered => history_view::PAGE,
            };
            tx.scroll_page(scroller, if event.key == Key::PageDown { 1 } else { -1 });
            return true;
        }
        // As in a tree, Left goes to the item holding this one, Right to the first it holds.
        // On a day, Right and Left open and close it, and Left goes from its rows back to it.
        // With text in the filter they move the caret, unless the list has the keyboard.
        Key::Left | Key::Right
            if !panel.all_steps
                && event.mods == Mods::default()
                && (panel.query.text.is_empty() || in_list) =>
        {
            compare::end(s, tx);
            let Some(panel) = &s.history.panel else {
                return true;
            };
            let at = panel
                .items
                .iter()
                .position(|item| panel.selected == Some(item.key));
            let Some(item) = at.map(|i| &panel.items[i]) else {
                return false;
            };
            let (key, open, child) = (item.key, item.open, item.level > 1);
            let right = event.key == Key::Right;
            match open {
                Some(open) => {
                    if open != right {
                        set_open(s, key, right, tx);
                    }
                    return true;
                }
                None if child && !right => {
                    let parent = panel.timeline.parent(key);
                    at.and_then(|i| (0..i).rev().find(|&j| Some(panel.items[j].key) == parent))
                }
                None => return child,
            }
        }
        Key::Left if panel.all_steps && in_list => {
            at.and_then(|i| (0..i).rev().find(|&j| level(j) < level(i)))
        }
        Key::Right if panel.all_steps && in_list => at
            .filter(|&i| i < last && level(i + 1) > level(i))
            .map(|i| i + 1),
        // Elsewhere Return presses what has the keyboard: it must not restore from the button
        // that puts one change back.
        Key::Enter if !(tx.focus_within(QUERY) || in_list) => return false,
        Key::Enter => {
            restore::act(s, tx);
            return true;
        }
        _ => return false,
    };
    if let Some(next) = next {
        select(s, next, Some(tx));
        if next == 0 {
            tx.scroll_to_instant(LIST, 0.0, 0.0);
        } else {
            let key = s.history.panel.as_ref().map(|p| p.items[next].key);
            if let Some(key) = key {
                tx.scroll_into_view_in(LIST, list::element_key(key));
            }
        }
    }
    true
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

fn point_at(s: &mut State, change: usize) {
    if let Some(panel) = &mut s.history.panel {
        panel.diff.point_at(change);
    }
}

fn point_at_page(s: &mut State, change: usize) {
    if let Some(panel) = &mut s.history.panel {
        panel.page.point_at(change);
    }
}

fn preview_pane(s: &State, panel: &Panel, theme: &Colors, k: &Kit) -> El {
    let muted = color(theme.muted);
    let message = |copy: &str| {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(metrics::SPACE_4)
            .py(metrics::SPACE_4)
            .child(
                text(copy.to_owned())
                    .key("history-preview")
                    .font(UI)
                    .color(muted)
                    .wrap(),
            )
    };
    let rendered = controls::shown(s, panel) == Show::Rendered;
    let page = |version, same| {
        let page = history_view::Page {
            changes: &panel.page,
            same,
            note: panel.note,
            put: apply::apply_page,
            point: point_at_page,
        };
        history_view::page(s, version, page, theme, k)
    };
    let body = match (&panel.shows, &panel.version) {
        (Shows::Loading, _) => message("Loading revision…"),
        (Shows::Same(copy), Some(version)) if rendered => page(version, Some(copy.as_str())),
        (Shows::Message(copy) | Shows::Same(copy), _) => message(copy),
        (Shows::Text | Shows::Plain, Some(version)) if rendered => page(version, None),
        (Shows::Plain, _) => match &panel.plain {
            Some(plain) => history_source::view(plain, theme, k),
            None => message(""),
        },
        (Shows::Text, _) => history_diff::view(
            &panel.diff,
            s.history.show_unmodified,
            theme,
            k,
            expand_gap,
            apply::apply,
            point_at,
        ),
        (Shows::Nothing, _) => message("Choose a version to see it."),
    };
    col()
        .key(PREVIEW)
        // Holds the keyboard when the button that had it goes. Tab and the pointer pass it.
        .focusable(true)
        .tab_index(-1)
        .preserve_focus_on_press(true)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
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

/// What the list says when the filter couldn't search every version's text.
fn unsearched(panel: &Panel) -> Option<String> {
    if let Some(scope) = panel.scope.as_ref().filter(|_| !panel.all_steps) {
        let n = scope.unreadable;
        let versions = if n == 1 { "version" } else { "versions" };
        if scope.reading() {
            return Some("Reading older versions…".into());
        }
        if n > 0 {
            return Some(format!("{n} {versions} couldn’t be read."));
        }
    }
    let found = &panel.find.found;
    let n = found.left_out;
    let versions = if n == 1 { "version" } else { "versions" };
    (!panel.all_steps && !found.needle.is_empty() && n > 0)
        .then(|| format!("Text of {n} {versions} wasn’t searched."))
}

fn empty(s: &State, panel: &Panel, theme: &Colors) -> El {
    let part = panel.scope.as_ref().filter(|_| !panel.all_steps);
    let reading = panel.local_job.is_some()
        || panel.git_job.is_some()
        || part.is_some_and(|scope| scope.busy() || scope.reading());
    let (title, detail) = if reading && !panel.all_steps {
        ("Looking for history…", "")
    } else if panel.total > 0 {
        (
            "No matching history",
            "Clear the filter to see all entries.",
        )
    } else if part.is_some() {
        (
            "No earlier versions of this passage",
            "Versions appear here once the passage is saved or changed.",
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
    let detail = match unsearched(panel).filter(|_| panel.total > 0) {
        Some(note) => format!("{detail} {note}"),
        None => detail.to_owned(),
    };
    let message = peek::empty_panel(
        &icons::HISTORY,
        title,
        &detail,
        Some("history-empty"),
        0.0,
        s.ui.prefs.lowercase_ui,
        theme,
    );
    col().w_full().grow(1.0).min_h(0.0).child(message.grow(1.0))
}

/// Says the list is of a selection, with the way back to the whole note.
fn scope_chip(lower: bool, theme: &Colors, k: &Kit) -> El {
    let close = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(rune_kit::ControlSize::Small)
        .label(ui::case(lower, "Show the whole note"))
        .build(k)
        .key("history-scope-close")
        .help(ui::case(lower, "Show the whole note"))
        .press_on_return()
        .on_press(|s: &mut State, tx: &mut Tx| {
            selection::leave(s, tx);
            tx.focus(QUERY, false);
        });
    row()
        .key("history-scope")
        .h(22.0)
        .pl(metrics::SPACE_2)
        .gap(2.0)
        .center_y()
        .radius(metrics::RADIUS_CONTROL)
        .fill(color(theme.surface))
        .border(1.0, color(theme.border))
        .child(
            text(ui::case(lower, "Selection"))
                .font(peek::small())
                .color(color(theme.ink)),
        )
        .child(close)
}

pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    if s.history.confirm_clear {
        return confirm_clear(s.ui.prefs.lowercase_ui, k, overlays);
    }
    let Some(panel) = &s.history.panel else {
        return;
    };
    let lower = s.ui.prefs.lowercase_ui;
    let muted = color(theme.muted);
    let placeholder = if panel.all_steps {
        "Filter history…"
    } else {
        "Filter history or find lost text…"
    };
    let field = query_field(
        &panel.query,
        "Filter history",
        ui::case(lower, placeholder),
        theme,
    )
    .key(QUERY)
    .on_edit(|s: &mut State| &mut s.history.panel.as_mut().expect("history panel").query)
    .on_input_change(filter)
    .on_input_key(on_key)
    .on_submit(restore::act);

    // Now is listed only when the phrase came or went since the newest version.
    let filtering = !panel.query.text.trim().is_empty();
    let listed_now = filtering
        && panel
            .items
            .iter()
            .any(|item| item.key == timeline::Key::Now);
    let all = panel.total + usize::from(listed_now);
    let matching = if !filtering { all } else { panel.items.len() };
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
            open_list(s, i == 1, Some(tx));
            tx.scroll_to_instant(LIST, 0.0, 0.0);
            tx.focus(QUERY, false);
        })
        .build(k)
        .key("history-mode");
    let chip = (panel.scope.is_some() && !panel.all_steps).then(|| scope_chip(lower, theme, k));
    let controls = row()
        .gap(metrics::SPACE_3)
        .center_y()
        .children(chip)
        .children(count)
        .child(modes);
    let search = search_bar(field, Some(controls), "Close history", close, theme, k);

    let window = cx.window_size();
    let width = (window.0 - 32.0).clamp(0.0, WIDTH);
    let height = (window.1 * HEIGHT_SHARE).round();
    let body = if panel.items.is_empty() {
        empty(s, panel, theme)
    } else {
        let rail = panel
            .selected
            .filter(|_| !panel.all_steps && !filtering)
            .and_then(|key| panel.timeline.rail(&panel.rows, key, panel.second));
        let shown = list::Shown {
            selected: panel.selected,
            second: panel.second,
            rail,
            query: &panel.query.text,
            lower,
            hover: k.c.hover,
        };
        let list_width = if width < NARROW {
            (width * LIST_SHARE).round()
        } else {
            LIST_WIDTH
        };
        let rows = col()
            .key(LIST)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .py(metrics::MENU_PADDING)
            .role("listbox")
            .label("History")
            .children(list::view(&panel.items, shown, theme).into_iter().flatten())
            .on_scroll_offset_state(tips::scrolled(0))
            .scroll_bar(k);
        let list = col()
            .w(list_width)
            .h_full()
            .child(rows)
            .children(unsearched(panel).map(|note| {
                text(ui::case(lower, &note))
                    .key("history-unsearched")
                    .role("status")
                    .font(peek::small())
                    .color(muted)
                    .px(metrics::SPACE_3)
                    .py(metrics::SPACE_2)
                    .wrap()
            }));
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(list)
            // Its own column: as the pane's border, the fold rows would paint over it.
            .child(
                el().key("history-divider")
                    .w(1.0)
                    .self_stretch()
                    .fill(color(theme.border))
                    .a11y_hidden(),
            )
            .child(preview_pane(s, panel, theme, k))
    };

    let hint = |keys: &[&str], label: &str| hint(s, keys, label, theme, k);
    let close_hint = || hint(&["esc"], "Close");
    let footer = if panel.items.is_empty() {
        let name = ui::display_name(&s.notes[panel.note].title, s.ui.prefs.hide_md_extensions);
        hint_bar(theme)
            .child(peek::scope_badge(&icons::FILE_TEXT, name, theme))
            .child(spacer())
            .child(close_hint())
    } else {
        let usable = restore::usable(s, panel);
        let caption = (width >= CAPTION_WIDTH).then(|| {
            text(panel.caption.clone())
                .key("history-caption")
                .font(peek::small())
                .color(muted)
                .truncate()
                .min_w(0.0)
        });
        // Said until the person has compared once.
        let untried = !s.ui.prefs.history_compared
            && !panel.compared
            && panel.items.len() > 1
            && width >= CAPTION_WIDTH;
        let how = untried.then(|| {
            text(ui::case(lower, "⇧ click another to compare"))
                .key("history-how")
                .font(peek::small())
                .color(muted.alpha(0.75))
                .truncate()
                .min_w(0.0)
                .shrink_by(3.0)
        });
        let counts = diff_counts(panel.stats, theme).filter(|_| width >= COUNTS_WIDTH);
        hint_bar(theme)
            .gap(if width < HINT_WIDTH {
                metrics::SPACE_2
            } else {
                metrics::SPACE_4
            })
            .children(caption)
            .children(how)
            .child(spacer())
            .children(
                (panel.compared && controls::shown(s, panel) == Show::Source).then(|| {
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
                        .control_size(rune_kit::ControlSize::Regular)
                        .pressed(s.history.show_unmodified)
                        .on_press(|s: &mut State, _tx: &mut Tx| {
                            s.history.show_unmodified = !s.history.show_unmodified;
                        })
                        .build(k)
                        .key("history-unmodified")
                        .press_on_return()
                }),
            )
            .children(counts.map(|counts| counts.key("history-diff-counts")))
            .children(controls::view(s, panel, k))
            .child(restore::button(s, panel, usable, width, k))
            .children((width >= HINT_WIDTH).then(close_hint))
    };
    tall_dialog(
        "History",
        WIDTH,
        height,
        [search, body, footer.h(FOOTER_HEIGHT)],
        close,
        cx,
        theme,
        k,
        overlays,
    );
    tips::overlay(s, theme, k, overlays);
}
