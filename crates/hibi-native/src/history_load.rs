//! What History reads to build its timeline: the saved versions and undo points as moments,
//! and the note's commits with their texts, read off the UI thread.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::Instant;

use hibi_workspace::git::{self, Commit};

use super::{DELETED, MAX_COPY, Panel, Target, Version, read};
use crate::history_points as points;
use crate::history_timeline::{Moment, is_automatic};
use crate::undo_tree::Tree;

/// The note's file in its Git repository.
pub(super) struct Repo {
    pub(super) root: PathBuf,
    pub(super) current_path: String,
    /// Newest first, the base-only commit after the listed ones.
    pub(super) commits: Vec<Commit>,
    pub(super) listed: usize,
}

/// Commit texts by place in [`Repo::commits`]. `WouldBlock` is one past the cap, not read.
pub(super) type Reads = Vec<(usize, io::Result<String>)>;

pub(super) struct Loaded {
    pub(super) repo: Repo,
    pub(super) texts: Reads,
}

/// The undo points the list shows as moments, and which saved versions it lists beside them.
pub(super) fn local_moments(
    versions: &[Version],
    tree: &Tree,
    now: u64,
) -> (Vec<Moment<Target>>, Vec<bool>) {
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
    let moments: Vec<Moment<Target>> = found
        .iter()
        .map(|point| {
            let text = tree.text_of(point.step).map(Arc::<str>::from);
            let mut moment = Moment::new(Target::Point(point.step), point.time, text);
            moment.reason = Some(point.reason);
            if let Some(i) = point.step {
                moment.details = points::summary(tree, previous(i), point.step);
            }
            moment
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
    let shown = points::shown(&saved, now, tree, &times);
    (moments, shown)
}

/// The undo points, and the saved versions read so far, as moments.
pub(super) fn read_moments(panel: &Panel) -> Vec<Moment<Target>> {
    let mut moments = panel.points.clone();
    for (i, version) in panel.versions.iter().enumerate() {
        let id = Target::Version(i);
        let text = panel.texts.get(&id);
        let read = text.is_some() || panel.unreadable.contains_key(&id);
        if panel.shown.get(i) == Some(&true) && read {
            let mut moment = Moment::new(id, version.time as u64, text.cloned());
            moment.details = "Saved version".to_owned();
            moments.push(moment);
        }
    }
    moments
}

/// Reads the saved versions, newest first, off the UI thread, sending each as it is read.
pub(super) fn read_versions(
    versions: &[Version],
    wake: Option<rune::Waker>,
) -> Option<Receiver<(usize, io::Result<String>)>> {
    if versions.is_empty() {
        return None;
    }
    let paths: Vec<PathBuf> = versions.iter().map(|v| v.path.clone()).collect();
    let (send, recv) = mpsc::channel();
    std::thread::spawn(move || {
        for (i, path) in paths.iter().enumerate() {
            // A closed panel has no use for the rest.
            if send.send((i, read(path))).is_err() {
                return;
            }
            if let Some(wake) = &wake {
                wake();
            }
        }
        drop(send);
        if let Some(wake) = &wake {
            wake();
        }
    });
    Some(recv)
}

fn keep_version(panel: &mut Panel, at: usize, text: io::Result<String>) {
    match text {
        Ok(text) => {
            panel.texts.insert(Target::Version(at), text.into());
        }
        Err(err) => {
            let why = format!("Couldn’t open this version. {err}");
            panel.unreadable.insert(Target::Version(at), why);
        }
    }
}

/// Takes the saved versions read so far, waiting until `deadline` for the rest if there is one.
/// Whether anything changed.
pub(super) fn take_versions(panel: &mut Panel, deadline: Option<Instant>) -> bool {
    let mut changed = false;
    while let Some(job) = &panel.local_job {
        let next = match deadline {
            Some(deadline) => job
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|err| err == RecvTimeoutError::Disconnected),
            None => job
                .try_recv()
                .map_err(|err| err == TryRecvError::Disconnected),
        };
        match next {
            Ok((at, text)) => keep_version(panel, at, text),
            Err(false) => break,
            Err(true) => {
                panel.local_job = None;
                // A reader that stopped short leaves no version unexplained.
                for at in 0..panel.versions.len() {
                    let id = Target::Version(at);
                    if !panel.texts.contains_key(&id) && !panel.unreadable.contains_key(&id) {
                        keep_version(panel, at, Err(io::Error::other("Reading stopped.")));
                    }
                }
            }
        }
        changed = true;
    }
    changed
}

/// Commit `at` as a moment.
pub(super) fn commit_moment(panel: &Panel, repo: &Repo, at: usize) -> Moment<Target> {
    let commit = &repo.commits[at];
    let id = Target::Git(at);
    let mut moment = Moment::new(id, commit.time_ms, panel.texts.get(&id).cloned());
    moment.pending = moment.text.is_none() && !panel.unreadable.contains_key(&id);
    moment.named = !is_automatic(&commit.subject);
    moment.title = match commit.subject.as_str() {
        "" => "(no message)".to_owned(),
        subject => subject.to_owned(),
    };
    moment.meta = commit.short_hash.clone();
    let mut details = vec![commit.short_hash.as_str()];
    if !commit.author.is_empty() {
        details.push(&commit.author);
    }
    if commit.deleted {
        details.push("deleted");
    } else if commit.path != repo.current_path {
        details.push(&commit.path);
    }
    moment.details = details.join(" · ");
    moment.search = format!("{} {} {}", commit.hash, commit.path, commit.subject);
    moment
}

/// Reads the commits at `which`, keeping at most `cap` bytes of them.
pub(super) fn read_commits(repo: &Repo, which: &[usize], cap: u64) -> Reads {
    let files: Vec<(&str, &str)> = which
        .iter()
        .map(|&i| (repo.commits[i].hash.as_str(), repo.commits[i].path.as_str()))
        .collect();
    match git::read_files_at(&repo.root, &files, MAX_COPY, cap) {
        Ok(texts) => which.iter().copied().zip(texts).collect(),
        Err(err) => which
            .iter()
            .map(|&i| (i, Err(io::Error::other(err.to_string()))))
            .collect(),
    }
}

/// The file's commits and their texts. `None` outside a repository.
pub(super) fn load_git(path: &Path, limit: usize, cap: u64) -> io::Result<Option<Loaded>> {
    let Some((history, base)) = git::file_history_with_base(path, limit)? else {
        return Ok(None);
    };
    let listed = history.commits.len();
    let mut commits = history.commits;
    commits.extend(base);
    let repo = Repo {
        root: history.root,
        current_path: history.current_path,
        commits,
        listed,
    };
    let which: Vec<usize> = (0..repo.commits.len())
        .filter(|&i| !repo.commits[i].deleted)
        .collect();
    let texts = read_commits(&repo, &which, cap);
    Ok(Some(Loaded { repo, texts }))
}

pub(super) fn keep_texts(panel: &mut Panel, texts: Reads) {
    for (at, text) in texts {
        match text {
            Ok(text) => {
                panel.texts.insert(Target::Git(at), text.into());
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => {
                let why = format!("Couldn’t read this revision. {err}");
                panel.unreadable.insert(Target::Git(at), why);
            }
        }
    }
}

pub(super) fn keep_git(panel: &mut Panel, loaded: Loaded) {
    for (at, commit) in loaded.repo.commits.iter().enumerate() {
        if commit.deleted {
            panel.unreadable.insert(Target::Git(at), DELETED.into());
        }
    }
    panel.repo = Some(loaded.repo);
    keep_texts(panel, loaded.texts);
}

/// Runs `work` off the UI thread and wakes the app when it is done.
pub(super) fn spawn<T: Send + 'static>(
    wake: Option<rune::Waker>,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (send, recv) = mpsc::channel();
    std::thread::spawn(move || {
        if send.send(work()).is_ok()
            && let Some(wake) = wake
        {
            wake();
        }
    });
    recv
}
