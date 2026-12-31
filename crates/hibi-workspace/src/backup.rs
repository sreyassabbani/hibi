//! Git backups of a workspace: what the next one will hold, when it is due, and running it.
//! `docs/backups-plan.md` describes the contract that lets another tool do the backing up.
//!
//! Nothing here prompts, and everything blocks, so call it from a background thread. Every
//! outcome is a value for the panel to word.
//!
//! What keeps notes safe:
//!
//! - Files are staged in a temporary index and committed from it. A run that fails leaves the
//!   repository's index, and everything staged in it, as it was.
//! - A merge is computed inside Git's object store and applied as a fast-forward, which Git
//!   refuses before writing anything if it would overwrite work. A merge is never left under way.
//! - Working files are only ever written by that fast-forward. Nothing resets, stashes, cleans or
//!   checks out over them.

mod command;
mod engine;
mod lock;
mod merge;
mod process;
mod repo;
mod stage;
mod status;
mod summary;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub use command::{CommandBackup, CommandError, parse_command};
pub use engine::{CreateError, Engine, Identity, SUGGESTED_IDENTITY};
pub use stage::Gone;
pub use status::{Status, StatusResult};
pub use summary::{Change, ChangeKind, LastBackup, Overview, Summary};

/// The `by` of a status that Hibi's own engine wrote.
pub const HIBI: &str = "hibi";
/// How often a backup runs unless the person chooses otherwise, in seconds.
pub const DEFAULT_INTERVAL: u64 = 30 * 60;

/// Seconds since 1970.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// Something that can back a workspace up: Hibi's [`Engine`], or a [`CommandBackup`].
pub trait Backup: Send + Sync {
    /// Runs one backup. Blocks until it ends.
    fn run(&self, notes: OpenNotes, request: &Request) -> Report;
}

/// What was settled about the workspace's open notes, which a run needs: it backs up what is on
/// disk, so somebody has to have decided what is there.
///
/// Settle it on the UI thread and send this to the thread that runs. When a note that had to be
/// saved can't be, or conflicts with disk, there is nothing to send and so no run.
#[derive(Debug)]
pub struct OpenNotes(());

impl OpenNotes {
    /// The notes were to be saved first. `saving` is what saving every open note of the workspace
    /// came to. No open note is `Ok(())`.
    pub fn saved<E>(saving: Result<(), E>) -> Result<Self, E> {
        saving.map(|()| Self(()))
    }

    /// The notes stay as they are, because the person saves by hand and didn't ask for this run.
    /// It backs up what is on disk, without what they haven't saved.
    pub fn kept_unsaved() -> Self {
        Self(())
    }
}

/// Asks a run to stop, as when Hibi quits. A commit under way finishes, then nothing is pushed.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Why a run was started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trigger {
    /// "Back up now": runs whether or not a backup is due.
    #[default]
    Manual,
    /// The once-a-minute check: runs only when due and no other tool is backing up.
    Scheduled,
}

/// One run.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub trigger: Trigger,
    /// The commit message a person typed.
    pub message: Option<String>,
    /// Files that look like secrets, to back up on purpose, by path from the workspace folder.
    pub include: Vec<String>,
    /// How many deleted files a person has agreed to back up. A run that would delete more, when
    /// that is many and a large part of the folder, commits nothing: [`End::Held`].
    pub allow_gone: usize,
    pub cancel: Cancel,
}

/// How a run went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub end: End,
    /// The commit this run made. A typed message is spent once there is one.
    pub committed: Option<String>,
    /// Changes from the remote were brought into the working files.
    pub merged: bool,
    /// Changed files that were left out, by path from the workspace folder.
    pub left_out: Vec<(String, LeftOut)>,
}

impl Report {
    fn new(end: End) -> Self {
        Self {
            end,
            committed: None,
            merged: false,
            left_out: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// Everything committed is on the remote.
    Pushed,
    /// Committed, and there is no upstream: saved on this Mac only.
    Saved,
    /// Nothing to back up, and nothing waiting to be pushed.
    Nothing,
    /// The commits are safe here but didn't reach the remote.
    NotPushed(PushProblem),
    /// This Mac and the remote changed the same lines. Nothing was merged. Holds the files, by
    /// path from the repository's root.
    Conflict(Vec<String>),
    /// The repository isn't in a state to back up.
    Blocked(Blocker),
    /// So many files are gone that a person has to agree first. Nothing was committed. Holds how
    /// many.
    Held(usize),
    Failed(Failure),
    /// A scheduled run before its time.
    NotDue,
    /// A scheduled run while this other tool is backing up.
    OtherTool(String),
    /// Another run holds the lock. Its status will say how it went.
    Busy,
    /// Cancelled before anything was committed.
    Cancelled,
    /// A command ended well without writing a status.
    CommandDone,
}

/// Why commits didn't reach the remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushProblem {
    /// The remote couldn't be reached.
    Offline,
    /// The remote wants a password, passphrase or a host to be trusted.
    SignIn,
    /// There is no repository at the remote's address.
    Missing,
    /// The remote refused, as when it is read-only or a file is too big for it.
    Rejected(String),
    TimedOut,
    /// Merging would overwrite these files, which have changes that aren't committed.
    LocalChanges(Vec<String>),
    /// Hibi quit first. The next run pushes.
    Cancelled,
    Other(String),
}

/// A state of the repository that a person has to settle before it can be backed up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocker {
    GitMissing,
    NotARepository,
    Merging,
    Rebasing,
    CherryPicking,
    Reverting,
    Bisecting,
    DetachedHead,
    /// Git's own lock stayed. If no Git is running, deleting this file is safe.
    IndexLocked(PathBuf),
    /// Files are marked as conflicted.
    Conflicted,
    /// The repository has no `user.name` and `user.email` of its own.
    NoIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// A hook or Git itself refused the commit. Holds what it said.
    Commit(String),
    /// The commit couldn't be signed.
    Signing(String),
    /// Something took too long, usually a password prompt nobody could see.
    TimedOut,
    /// The command's program isn't installed.
    ProgramNotFound(String),
    /// The command ran and failed. Holds what it said.
    Command(String),
    Other(String),
}

/// Why a changed file is not backed up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// Over GitHub's 100 MB limit.
    TooLarge,
    /// A new file that looks like a password or private key.
    Secret,
    /// A repository or submodule of its own.
    Repository,
    /// Hibi isn't allowed to read it.
    Unreadable,
    /// The repository holds two names that differ only in case, which this disk can't keep
    /// apart.
    NameClash,
}
