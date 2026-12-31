//! Git backups in the app: the once-a-minute check, running a backup off the UI thread once the
//! notes are on disk, and what the panel and Settings read. The work itself is
//! `hibi_workspace::backup`, and `docs/backups-plan.md` describes the behavior.
//!
//! Nothing here runs unless a workspace has backups turned on.

pub mod closed;
pub mod connect;
pub mod panel;
pub mod scenes;
pub mod settings;
mod split_button;
#[cfg(test)]
mod tests;
mod words;

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use hibi_workspace::Watcher;
use hibi_workspace::backup::{
    Cancel, CreateError, DEFAULT_INTERVAL, End, Engine, Identity, OpenNotes, Report, Request,
    SUGGESTED_IDENTITY, Status, Summary, Trigger,
};
use rune::{TextEdit, Tx, WakeKey, Waker};

use crate::prefs::WorkspacePrefs;
use crate::session::{Origin, State};
use crate::sidebar::View;

pub use words::{Level, Line};

const TICK: WakeKey = WakeKey::new(0x4849_4261);
const BUSY: WakeKey = WakeKey::new(0x4849_4262);
/// The countdown's next minute, and the next look at a folder that changed.
const MINUTE: WakeKey = WakeKey::new(0x4849_4263);
const LOOK: WakeKey = WakeKey::new(0x4849_4265);
/// Seconds after launch before the first look, and between looks.
const FIRST: f64 = 3.0;
const EVERY: f64 = 60.0;
/// A scheduled run waits until nothing was typed for this long.
const TYPING: f64 = 2.0;
/// Changes on disk are gathered for this long before the folder is read again.
const SETTLE: f64 = 0.25;
/// How long quitting waits for a run to finish committing.
const QUIT_WAIT: Duration = Duration::from_secs(2);

/// What the app remembers about one workspace's backups.
#[derive(Default)]
pub struct Known {
    /// The last look at the folder.
    pub summary: Option<Summary>,
    /// The repository's status file, as last read.
    pub status: Option<Status>,
    /// What went wrong that the status file doesn't say.
    pub problem: Option<Line>,
    /// The message typed for the next backup.
    pub message: TextEdit,
}

/// A run that is waiting its turn.
struct Pending {
    root: PathBuf,
    /// Bring in what the remote has, as the first run after connecting does.
    pull: bool,
    /// Asked for by a person, so it saves the notes at once.
    by_hand: bool,
    trigger: Trigger,
    include: Vec<String>,
    allow_gone: usize,
}

struct Running {
    root: PathBuf,
    by_hand: bool,
    cancel: Cancel,
    done: Receiver<Done>,
    /// The message it was given.
    sent: Option<String>,
}

struct Done {
    report: Report,
    status: Option<Status>,
}

/// One workspace at the once-a-minute check.
struct Checked {
    root: PathBuf,
    git_dir: Option<PathBuf>,
    status: Option<Status>,
    due: bool,
}

struct Look {
    root: PathBuf,
    cancel: Cancel,
    done: Receiver<(Summary, Option<PathBuf>)>,
}

/// A small job on the repository, such as making one, with why it failed.
type Chore = (PathBuf, Receiver<Result<(), String>>);

#[derive(Default)]
pub struct Backups {
    /// Variables for every program a backup runs. Tests keep Git away from the person's own
    /// configuration with them.
    pub env: Vec<(OsString, OsString)>,
    /// A scene shows what it made up, so nothing is read or run.
    pub frozen: bool,
    waker: Option<Waker>,
    known: HashMap<PathBuf, Known>,
    next_check: Option<f64>,
    checking: Option<Receiver<Vec<Checked>>>,
    queue: VecDeque<Pending>,
    running: Option<Running>,
    looking: Option<Look>,
    chore: Option<Chore>,
    /// When what the panel shows went out of date.
    stale: Option<f64>,
    /// The folder whose summary is current.
    looked: Option<PathBuf>,
    watcher: Option<(PathBuf, Watcher)>,
    /// The message popover is out.
    pub popover: bool,
    /// The folder a person is being asked about before its deletions are backed up.
    pub confirm: Option<(PathBuf, usize)>,
    /// What the sidebar showed before the Backups view.
    pub previous: View,
    /// The countdown as last drawn.
    shown_time: String,
    /// The identity fields of the settings page, and the folder they are for.
    pub fields: settings::Fields,
    /// The dialog that connects a workspace to a remote.
    pub remote: Option<connect::Connect>,
    pub switching: Option<connect::Switching>,
    pub gh: connect::GhFrom,
    pub closed: closed::Closed,
}

impl Backups {
    pub fn attach_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    /// Something that a backup would hold may have changed.
    pub fn changed(&mut self) {
        self.stale.get_or_insert(-1.0);
    }

    pub fn known(&self, root: &Path) -> Option<&Known> {
        self.known.get(root)
    }

    pub fn known_mut(&mut self, root: &Path) -> &mut Known {
        if !self.known.contains_key(root) {
            self.known.insert(root.to_owned(), Known::default());
        }
        self.known.get_mut(root).expect("just made")
    }

    /// Whether a run is under way or waiting for `root`.
    pub fn running(&self, root: &Path) -> bool {
        self.running.as_ref().is_some_and(|run| run.root == root)
            || self.queue.iter().any(|run| run.root == root && run.by_hand)
    }

    /// Whether any background work is under way.
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.checking.is_some()
            || self.running.is_some()
            || self.looking.is_some()
            || self.chore.is_some()
            || self.closed.busy()
            || self.remote.as_ref().is_some_and(connect::Connect::busy)
            || self
                .switching
                .as_ref()
                .is_some_and(connect::Switching::busy)
            || self.queue.iter().any(|run| run.by_hand)
            || self.stale.is_some() && self.looked.is_some()
    }

    fn spawn<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
        let (send, receive) = channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = send.send(job());
            if let Some(wake) = waker {
                wake();
            }
        });
        receive
    }
}

fn prefs<'a>(s: &'a State, root: &Path) -> Option<&'a WorkspacePrefs> {
    s.ui.prefs.canonical_workspace_prefs(root)
}

/// Whether the workspace at `root` has backups on.
pub fn enabled_for(s: &State, root: &Path) -> bool {
    prefs(s, root).is_some_and(|prefs| prefs.backups)
}

/// The open workspace, when it has backups on.
pub fn root(s: &State) -> Option<PathBuf> {
    let root = &s.workspace.as_ref()?.root;
    enabled_for(s, root).then(|| root.clone())
}

pub fn enabled(s: &State) -> bool {
    s.workspace
        .as_ref()
        .is_some_and(|ws| enabled_for(s, &ws.root))
}

/// Every known workspace with backups on: the open one and the recent ones.
fn enabled_roots(s: &State) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = s.workspace.iter().map(|ws| ws.root.clone()).collect();
    for path in &s.recent {
        if !roots.contains(path) {
            roots.push(path.clone());
        }
    }
    roots.retain(|root| enabled_for(s, root));
    roots
}

/// How often `root` is backed up: what its repository says, or what was chosen here.
fn minutes(s: &State, root: &Path) -> u64 {
    let said = s
        .backups
        .known(root)
        .filter(|_| !hibi_workspace::backup::interval_is_fixed(&s.ui.prefs, root))
        .and_then(|known| known.status.as_ref())
        .map(|status| status.interval / 60);
    said.unwrap_or_else(|| {
        prefs(s, root)
            .and_then(|prefs| prefs.backup_minutes)
            .map_or(DEFAULT_INTERVAL / 60, u64::from)
    })
}

fn engine(s: &State, root: &Path) -> Engine {
    let mut engine = Engine::new(root).configured(&s.ui.prefs, root);
    for (key, value) in &s.backups.env {
        engine = engine.env(key.clone(), value.clone());
    }
    engine
}

/// Every frame the app is awake: takes what the background jobs found, starts what is due and
/// keeps the countdown in step.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if s.backups.frozen {
        return false;
    }
    let mut changed = false;
    if s.view == View::Backups && !enabled(s) {
        s.view = View::Workspace;
        changed = true;
    }
    // A question about one folder is withdrawn when another takes its place.
    if (s.backups.confirm.as_ref()).is_some_and(|(asked, _)| root(s).as_ref() != Some(asked)) {
        s.backups.confirm = None;
        changed = true;
    }
    changed |= closed::poll(s);
    changed |= connect::poll(s, tx);
    changed |= finish_run(s, now, tx);
    changed |= finish_chore(s);
    changed |= finish_check(s);
    schedule(s, now, tx);
    changed |= start(s, now, tx);
    changed |= look(s, now, tx);
    settings::sync(s);
    changed |= count_down(s, now, tx);
    let busy = s.backups.checking.is_some()
        || s.backups.running.is_some()
        || s.backups.looking.is_some()
        || s.backups.chore.is_some()
        || s.backups.closed.busy()
        || s.backups
            .remote
            .as_ref()
            .is_some_and(connect::Connect::busy)
        || (s.backups.switching.as_ref()).is_some_and(connect::Switching::busy);
    if busy {
        // The job wakes the app when it ends. This is for where there is no waker.
        tx.wake_at_key(BUSY, now + 0.1);
    }
    changed
}

/// Looks, once a minute, for workspaces whose backup is due.
fn schedule(s: &mut State, now: f64, tx: &mut Tx) {
    let roots = enabled_roots(s);
    if roots.is_empty() {
        s.backups.next_check = None;
        tx.cancel_wake(TICK);
        return;
    }
    let due = *s.backups.next_check.get_or_insert(now + FIRST);
    if now < due || s.backups.checking.is_some() {
        tx.wake_at_key(TICK, due.max(now + 0.1));
        return;
    }
    s.backups.next_check = Some(now + EVERY);
    tx.wake_at_key(TICK, now + EVERY);
    let engines: Vec<(PathBuf, Engine)> = roots
        .into_iter()
        .map(|root| {
            let engine = engine(s, &root);
            (root, engine)
        })
        .collect();
    s.backups.checking = Some(s.backups.spawn(move || {
        engines
            .into_iter()
            .map(|(root, engine)| {
                let git_dir = engine.git_dir();
                Checked {
                    status: git_dir.as_deref().and_then(Status::read),
                    due: engine.due(hibi_workspace::backup::now()),
                    root,
                    git_dir,
                }
            })
            .collect()
    }));
}

fn finish_check(s: &mut State) -> bool {
    let Some(checking) = &s.backups.checking else {
        return false;
    };
    let found = match checking.try_recv() {
        Ok(found) => found,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => Vec::new(),
    };
    s.backups.checking = None;
    let mut changed = false;
    for checked in &found {
        let known = s.backups.known_mut(&checked.root);
        if known.status != checked.status {
            known.status.clone_from(&checked.status);
            // Someone else backed up since.
            known.problem = None;
            changed = true;
            if s.backups.looked.as_ref() == Some(&checked.root) {
                s.backups.changed();
            }
        }
    }
    // Workspaces in one repository share its status file, and so its period. When one is due
    // they are all backed up, or the others would never have their turn.
    let due: Vec<&Path> = found
        .iter()
        .filter(|checked| checked.due)
        .filter_map(|checked| checked.git_dir.as_deref())
        .collect();
    let mut led: Vec<&Path> = Vec::new();
    for checked in &found {
        let Some(git_dir) = checked.git_dir.as_deref() else {
            continue;
        };
        if !due.contains(&git_dir) || !enabled_for(s, &checked.root) {
            continue;
        }
        let waiting = s.backups.queue.iter().any(|run| run.root == checked.root)
            || (s.backups.running.as_ref()).is_some_and(|run| run.root == checked.root);
        if !waiting {
            // The first run of a repository is the scheduled one, which yields to whoever got
            // there first, such as `hibi-backup`. It writes the next time into the status, so the rest can't be
            // scheduled too.
            let first = !led.contains(&git_dir);
            led.push(git_dir);
            s.backups.queue.push_back(Pending {
                root: checked.root.clone(),
                by_hand: false,
                trigger: if first {
                    Trigger::Scheduled
                } else {
                    Trigger::Manual
                },
                include: Vec::new(),
                allow_gone: 0,
                pull: false,
            });
        }
    }
    changed
}

/// Whether a background run may save notes now: nothing is being composed or typed, and
/// autosave has written what it is going to.
fn quiet(s: &State, root: &Path, now: f64) -> bool {
    let composing = s
        .notes
        .iter()
        .any(|note| note.edit.is_composing() || note.title_edit.is_composing());
    let autosave = s.ui.prefs.autosave;
    let typed = s.remote.typed_at.is_some_and(|at| now < at + TYPING);
    let settling = autosave.enabled
        && s.notes.iter().any(|note| {
            matches!(&note.origin, Origin::File(path) if path.starts_with(root))
                && note.changed()
                && note.conflict.is_none()
                && !note.save_failed
        });
    !composing && !typed && !settling
}

/// Writes every open note of the workspace.
fn save_notes(s: &mut State, root: &Path, by_hand: bool) -> Result<(), String> {
    for i in 0..s.notes.len() {
        let note = &s.notes[i];
        let ours = matches!(&note.origin, Origin::File(path) if path.starts_with(root));
        if !ours || !note.changed() {
            continue;
        }
        let title = note.title.clone();
        if note.conflict.is_some() {
            return Err(format!("{title} changed outside Hibi."));
        }
        // A failed save isn't retried behind the person's back.
        if (note.save_failed && !by_hand) || !s.write_note(i, true) || s.notes[i].changed() {
            return Err(format!("{title} couldn’t be saved."));
        }
    }
    Ok(())
}

/// Starts the next waiting run.
fn start(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    while s.backups.running.is_none() {
        let Some(next) = s.backups.queue.front() else {
            break;
        };
        if !enabled_for(s, &next.root) {
            s.backups.queue.pop_front();
            continue;
        }
        if !next.by_hand && !quiet(s, &next.root, now) {
            tx.wake_at_key(BUSY, now + 0.5);
            break;
        }
        let pending = s.backups.queue.pop_front().expect("just looked");
        changed = true;
        let root = pending.root.clone();
        // With autosave off the person decides when a note is written, so only asking for a
        // backup writes one.
        let notes = if pending.by_hand || s.ui.prefs.autosave.enabled {
            OpenNotes::saved(save_notes(s, &root, pending.by_hand))
        } else {
            Ok(OpenNotes::kept_unsaved())
        };
        let notes = match notes {
            Ok(notes) => notes,
            Err(why) => {
                s.backups.known_mut(&root).problem = Some(Line::danger(
                    "backup-unsaved",
                    "Nothing was backed up.",
                    why,
                ));
                continue;
            }
        };
        let engine = engine(s, &root);
        let message = pending
            .by_hand
            .then(|| s.backups.known_mut(&root).message.text.clone())
            .filter(|message| !message.trim().is_empty());
        let cancel = Cancel::default();
        let request = Request {
            trigger: pending.trigger,
            message: message.clone(),
            include: pending.include,
            allow_gone: pending.allow_gone,
            pull: pending.pull,
            cancel: cancel.clone(),
            // Lists are the daily log's to write, in the notes as they are open here.
            ..Request::default()
        };
        let done = s.backups.spawn(move || Done {
            report: engine.run(notes, &request),
            status: engine.status(),
        });
        s.backups.running = Some(Running {
            root,
            by_hand: pending.by_hand,
            cancel,
            done,
            sent: message,
        });
    }
    changed
}

fn finish_run(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(running) = &s.backups.running else {
        return false;
    };
    let done = match running.done.try_recv() {
        Ok(done) => Some(done),
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => None,
    };
    let running = s.backups.running.take().expect("just looked");
    let root = running.root;
    s.backups.changed();
    let Some(Done { report, status }) = done else {
        s.backups.known_mut(&root).problem = Some(Line::danger(
            "backup-problem",
            "The backup stopped unexpectedly.",
            "",
        ));
        return true;
    };
    // The status file says this itself unless the run never got as far as writing it.
    let said = status
        .as_ref()
        .is_some_and(|status| s.backups.known_mut(&root).status.as_ref() != Some(status));
    let problem = words::problem(&report.end, said);
    let known = s.backups.known_mut(&root);
    if report.committed.is_some() && running.sent.as_deref() == Some(known.message.text.as_str()) {
        known.message = TextEdit::default();
    }
    known.problem = problem;
    known.status = status;
    match report.end {
        End::Held(count) if running.by_hand => {
            if s.workspace.as_ref().is_some_and(|ws| ws.root == root) && !s.modal() {
                s.backups.confirm = Some((root, count));
            }
        }
        // Another window or `hibi-backup` got there first, for the whole repository.
        End::NotDue | End::Busy => {
            s.backups.queue.retain(|run| run.by_hand);
        }
        _ => {}
    }
    start(s, now, tx);
    true
}

/// Whether the Backups view or this folder's settings are on screen, and for which folder.
fn watched(s: &State) -> Option<PathBuf> {
    if s.ui.open {
        let shown = s.ui.section == crate::settings::Section::Workspace;
        let path = s.ui.selected_workspace.as_ref().filter(|_| shown)?;
        return enabled_for(s, path).then(|| path.clone());
    }
    root(s).filter(|_| s.showing(View::Backups))
}

/// Reads the folder again when what is on screen is out of date.
fn look(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let wanted = watched(s);
    let mut changed = false;
    if let Some(look) = &s.backups.looking {
        if wanted.as_ref() != Some(&look.root) {
            look.cancel.cancel();
            s.backups.looking = None;
        } else {
            match look.done.try_recv() {
                Ok((summary, git_dir)) => {
                    let root = s.backups.looking.take().expect("just looked").root;
                    changed = true;
                    take_look(s, root, summary, git_dir);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => s.backups.looking = None,
            }
        }
    }
    let Some(root) = wanted else {
        s.backups.looked = None;
        s.backups.watcher = None;
        s.backups.popover = false;
        return changed;
    };
    if s.backups
        .watcher
        .as_ref()
        .is_some_and(|(_, watcher)| moved(watcher))
    {
        s.backups.changed();
    }
    // A message typed for one folder doesn't stay out over another.
    if s.backups.looked.as_ref() != Some(&root) {
        s.backups.looked = Some(root.clone());
        s.backups.popover = false;
        s.backups.watcher = None;
        s.backups.stale = Some(now - SETTLE);
    }
    let Some(since) = s.backups.stale else {
        return changed;
    };
    let since = if since < 0.0 { now } else { since };
    s.backups.stale = Some(since);
    if s.backups.looking.is_some() {
        return changed;
    }
    if now < since + SETTLE {
        tx.wake_at_key(LOOK, since + SETTLE);
        return changed;
    }
    s.backups.stale = None;
    let engine = engine(s, &root);
    let cancel = Cancel::default();
    let stop = cancel.clone();
    let done = s.backups.spawn(move || {
        let summary = engine.summary(&stop);
        let git_dir = match &summary {
            Summary::Repository(overview) => Some(overview.git_dir.clone()),
            _ => None,
        };
        (summary, git_dir)
    });
    s.backups.looking = Some(Look { root, cancel, done });
    changed
}

/// Whether the repository changed in a way the panel could show. Its objects don't count:
/// reading the folder touches the ones it already has, which would make it read for ever.
fn moved(watcher: &Watcher) -> bool {
    let changes = watcher.drain();
    let objects = watcher.root().join("objects");
    (changes.rescan && changes.paths.is_empty())
        || changes.paths.iter().any(|path| !path.starts_with(&objects))
}

fn take_look(s: &mut State, root: PathBuf, summary: Summary, git_dir: Option<PathBuf>) {
    match git_dir {
        Some(git_dir)
            if s.backups
                .watcher
                .as_ref()
                .is_none_or(|(watched, _)| *watched != git_dir) =>
        {
            let waker = s.backups.waker.clone();
            let watcher = Watcher::new(&git_dir, move || {
                if let Some(wake) = &waker {
                    wake();
                }
            });
            s.backups.watcher = watcher.ok().map(|watcher| (git_dir, watcher));
        }
        Some(_) => {}
        None => s.backups.watcher = None,
    }
    let known = s.backups.known_mut(&root);
    if let Summary::Repository(overview) = &summary {
        known.status.clone_from(&overview.status);
    }
    known.summary = Some(summary);
}

/// Redraws the countdown as the minutes pass, while it is on screen.
fn count_down(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(root) = root(s).filter(|_| s.showing(View::Backups)) else {
        tx.cancel_wake(MINUTE);
        s.backups.shown_time.clear();
        return false;
    };
    let shown = panel::countdown(s, &root).unwrap_or_default();
    if let Some(next) = s
        .backups
        .known(&root)
        .and_then(|known| known.status.as_ref())
        .and_then(|status| status.next)
        && s.backups.stale.is_none()
    {
        let left = next.saturating_sub(hibi_workspace::backup::now());
        if left > 0 {
            tx.wake_at_key(MINUTE, now + (left % 60) as f64 + 0.5);
        }
    }
    let changed = shown != s.backups.shown_time;
    s.backups.shown_time = shown;
    changed
}

/// Queues a run a person asked for and starts it.
fn ask(s: &mut State, root: PathBuf, include: Vec<String>, allow_gone: usize, tx: &mut Tx) {
    if s.backups.running(&root) {
        return;
    }
    s.commit_typed_title(tx);
    s.backups.popover = false;
    s.backups.queue.retain(|run| run.root != root);
    s.backups.queue.push_front(Pending {
        root,
        by_hand: true,
        trigger: Trigger::Manual,
        include,
        allow_gone,
        pull: false,
    });
    let now = tx.clock();
    start(s, now, tx);
    tx.wake_at_key(BUSY, now + 0.05);
}

/// A repository was connected: back up, taking in what it already has, so that it is there.
fn connected(s: &mut State, root: PathBuf, tx: &mut Tx) {
    s.commit_typed_title(tx);
    s.backups.changed();
    let known = s.backups.known_mut(&root);
    known.problem = None;
    known.status = None;
    s.backups.queue.retain(|run| run.root != root);
    s.backups.queue.push_front(Pending {
        root,
        by_hand: true,
        trigger: Trigger::Manual,
        include: Vec::new(),
        allow_gone: 0,
        pull: true,
    });
    let now = tx.clock();
    start(s, now, tx);
    tx.wake_at_key(BUSY, now + 0.05);
}

/// "Back up now". When much of the folder is gone it asks first.
pub fn back_up_now(s: &mut State, tx: &mut Tx) {
    let Some(root) = root(s) else { return };
    let gone = match s
        .backups
        .known(&root)
        .and_then(|known| known.summary.as_ref())
    {
        Some(Summary::Repository(overview)) => overview.gone,
        _ => None,
    };
    match gone {
        Some(gone) => {
            s.backups.popover = false;
            s.backups.confirm = Some((root, gone.count));
        }
        None => ask(s, root, Vec::new(), 0, tx),
    }
}

/// Backs up with `count` files gone, which a person agreed to.
pub fn back_up_gone(s: &mut State, count: usize, tx: &mut Tx) {
    s.backups.confirm = None;
    if let Some(root) = root(s) {
        ask(s, root, Vec::new(), count, tx);
    }
}

/// Backs up a file that was left out because it looks like a secret.
pub fn include(s: &mut State, path: String, tx: &mut Tx) {
    if let Some(root) = root(s) {
        ask(s, root, vec![path], 0, tx);
    }
}

/// Makes the open workspace a repository.
pub fn create_repository(s: &mut State, _: &mut Tx) {
    let Some(root) = root(s) else { return };
    let engine = engine(s, &root);
    let done = s.backups.spawn(move || {
        engine.create_repository().map_err(|err| match err {
            CreateError::GitMissing => "Git isn’t installed.".to_owned(),
            CreateError::AlreadyRepository => String::new(),
            CreateError::TooBroad => "This folder is too large to back up as a whole.".to_owned(),
            CreateError::Failed(why) => why,
        })
    });
    s.backups.chore = Some((root, done));
}

/// Writes the name and email the backups of `root` are committed by.
fn set_identity(s: &mut State, root: PathBuf, identity: Identity) {
    let engine = engine(s, &root);
    let done = s.backups.spawn(move || {
        engine
            .set_identity(&identity)
            .map_err(|err| err.to_string())
    });
    s.backups.chore = Some((root, done));
}

fn finish_chore(s: &mut State) -> bool {
    let Some((_, done)) = &s.backups.chore else {
        return false;
    };
    let result = match done.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => Ok(()),
    };
    let (root, _) = s.backups.chore.take().expect("just looked");
    s.backups.known_mut(&root).problem = result
        .err()
        .filter(|why| !why.is_empty())
        .map(|why| Line::danger("backup-problem", why, ""));
    s.backups.changed();
    true
}

/// ⌘G: the Backups view when the sidebar is open and the workspace has backups, and Version
/// History otherwise. Pressed while the view shows, it goes back.
pub fn history_or_backups(s: &mut State, tx: &mut Tx) {
    let sidebar = s.sidebar && !s.zen && !s.ui.open;
    if sidebar && s.view == View::Backups && enabled(s) {
        let back = s.backups.previous;
        crate::sidebar::show(s, back, tx);
    } else if sidebar && enabled(s) {
        crate::sidebar::show(s, View::Backups, tx);
    } else {
        crate::history::show(s, tx);
    }
}

/// The palette's "Show backups": the view, or the setting that turns it on.
pub fn show(s: &mut State, tx: &mut Tx) {
    if enabled(s) {
        crate::sidebar::show(s, View::Backups, tx);
    } else if let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) {
        settings::open(s, root, tx);
    }
}

/// Settings changed other than by their own controls: the config file, or going back to it.
pub(crate) fn settings_changed(s: &mut State, before: &crate::prefs::Prefs) {
    let mut roots: Vec<PathBuf> = s.workspace.iter().map(|ws| ws.root.clone()).collect();
    roots.extend(s.recent.iter().cloned());
    roots.sort();
    roots.dedup();
    for root in roots {
        let old = before.canonical_workspace_prefs(&root);
        let was = old.is_some_and(|prefs| prefs.backups);
        let minutes = old.and_then(|prefs| prefs.backup_minutes);
        if !enabled_for(s, &root) {
            continue;
        }
        if !was {
            turned_on(s, &root);
        } else if prefs(s, &root).and_then(|prefs| prefs.backup_minutes) != minutes {
            chose_interval(s, &root);
        }
    }
    if before.committer != s.ui.prefs.committer {
        s.backups.changed();
    }
}

/// Backups were turned on for `root`.
fn turned_on(s: &mut State, root: &Path) {
    s.backups.known_mut(root).problem = None;
    // Here and not on a thread: the once-a-minute check must not get in first.
    if let Err(err) = engine(s, root).postpone(hibi_workspace::backup::now()) {
        s.ui.error = Some(format!("Couldn’t schedule backups. {err}"));
    }
    s.backups.changed();
}

/// How often was chosen for `root`: every waker goes by what the repository says.
fn chose_interval(s: &mut State, root: &Path) {
    let engine = engine(s, root);
    if let Err(err) = engine.reschedule(hibi_workspace::backup::now()) {
        s.ui.error = Some(format!("Couldn’t schedule backups. {err}"));
    }
    s.backups.known_mut(root).status = engine.status();
    s.backups.changed();
}

/// Before the app ends: a commit under way may finish, and the network is left for next time.
pub fn quit(s: &mut State) {
    s.backups.queue.clear();
    s.backups.remote = None;
    s.backups.switching = None;
    if let Some(look) = s.backups.looking.take() {
        look.cancel.cancel();
    }
    if let Some(running) = s.backups.running.take() {
        running.cancel.cancel();
        let _ = running.done.recv_timeout(QUIT_WAIT);
    }
}

fn suggested() -> Identity {
    Identity {
        name: SUGGESTED_IDENTITY.0.to_owned(),
        email: SUGGESTED_IDENTITY.1.to_owned(),
    }
}
