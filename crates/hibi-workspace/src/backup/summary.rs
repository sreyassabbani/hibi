//! What the panel shows, read without changing anything: files are staged into a private index,
//! and any new objects go to a private folder, so the counts are exactly what a run would commit.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use super::connect::Link;
use super::engine::{IndexLock, base, blocker, within};
use super::merge;
use super::repo::{OpenError, Repo, fields};
use super::stage::{self, Gone, Plan, StageError};
use super::{Blocker, Cancel, Engine, Identity, LeftOut, Status};

/// Beyond these, files are listed without line counts or finding renames, which need them read.
const MAX_COUNTED_FILES: usize = 2000;
const MAX_COUNTED_BYTES: u64 = 64 << 20;
/// How many changes are listed.
const MAX_LISTED: usize = 500;
/// How far back the last backup is looked for.
const MAX_HISTORY: &str = "-n2000";

#[derive(Debug)]
pub enum Summary {
    GitMissing,
    NotARepository,
    /// Git wouldn't read the folder. Holds what it said.
    Unusable(String),
    Repository(Box<Overview>),
}

#[derive(Debug)]
pub struct Overview {
    pub git_dir: PathBuf,
    /// What stops a backup now.
    pub blocker: Option<Blocker>,
    /// `None` when `HEAD` is detached.
    pub branch: Option<String>,
    /// Such as `origin/main`. `None` means backups are saved on this Mac only.
    pub upstream: Option<String>,
    /// The remote, and how it is reached.
    pub link: Link,
    /// Commits the upstream doesn't have.
    pub unpushed: Option<u64>,
    pub last: Option<LastBackup>,
    /// What the next backup will hold, and what it leaves out, by path.
    pub changes: Vec<Change>,
    /// All the changes, when there are too many to list.
    pub total: usize,
    /// How many of them the backup leaves out.
    pub left_out: usize,
    /// So many files are gone that a run is held until a person agrees.
    pub gone: Option<Gone>,
    pub status: Option<Status>,
    pub identity: Option<Identity>,
    /// Why the list couldn't be read, if it couldn't.
    pub error: Option<String>,
}

/// The newest commit a backup made: one by the identity backups commit with, or one that lists
/// its files as they all do, made under an earlier name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastBackup {
    pub time: u64,
    pub subject: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    New,
    Changed,
    Renamed,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// From the workspace folder. A nested repository ends in `/`.
    pub path: String,
    /// What a renamed file was called.
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    /// Lines added and removed. `None` for binary files and very large sets of changes.
    pub lines: Option<(u64, u64)>,
    /// Why it won't be backed up.
    pub left_out: Option<LeftOut>,
    /// It looks like a secret but is already backed up, so it goes on being.
    pub tracked_secret: bool,
}

pub fn summary(engine: &Engine, cancel: &Cancel) -> Summary {
    let mut repo = match Repo::open(engine) {
        Ok(repo) => repo,
        Err(OpenError::GitMissing) => return Summary::GitMissing,
        Err(OpenError::NotARepository) => return Summary::NotARepository,
        Err(OpenError::Unusable(why)) => return Summary::Unusable(why),
    };
    repo.hooks = false;
    // Git otherwise rewrites the index as it looks, which whoever watches the repository would
    // take for a change and look again.
    repo.env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
    let branch = repo
        .git()
        .args(["symbolic-ref", "-q", "--short", "HEAD"])
        .text()
        .ok();
    let upstream = merge::upstream(&repo).map(|to| {
        let name = to.branch.strip_prefix("refs/heads/").unwrap_or(&to.branch);
        if to.remote == "." {
            name.to_owned()
        } else {
            format!("{}/{name}", to.remote)
        }
    });
    let mut overview = Overview {
        git_dir: repo.git_dir.clone(),
        blocker: blocker(&repo, IndexLock::Old(Duration::from_secs(30))),
        unpushed: upstream.as_ref().map(|_| merge::unpushed(&repo)),
        branch,
        link: super::connect::link(&repo),
        upstream,
        last: last_backup(&repo),
        changes: Vec::new(),
        total: 0,
        left_out: 0,
        gone: None,
        status: Status::read(&repo.git_dir),
        identity: repo.identity.clone(),
        error: None,
    };
    if overview.blocker != Some(Blocker::Conflicted) && !cancel.is_cancelled() {
        match changes(&mut repo, engine, cancel) {
            Ok((mut changes, gone)) => {
                overview.gone = gone;
                overview.total = changes.len();
                overview.left_out = changes.iter().filter(|c| c.left_out.is_some()).count();
                changes.truncate(MAX_LISTED);
                overview.changes = changes;
            }
            Err(StageError::Blocked(blocker)) => overview.blocker = Some(blocker),
            Err(StageError::Io(err)) => overview.error = Some(err.to_string()),
        }
    }
    Summary::Repository(Box::new(overview))
}

fn last_backup(repo: &Repo) -> Option<LastBackup> {
    let identity = repo.identity.as_ref()?;
    let out = repo
        .git()
        .args([
            "log",
            MAX_HISTORY,
            "--no-show-signature",
            "--format=%ct%x1f%an%x1f%ae%x1f%cn%x1f%ce%x1f%s%x1f%b",
            "-z",
        ])
        .ok()
        .ok()?;
    fields(&out).find_map(|record| {
        let parts: Vec<&str> = record.splitn(7, '\x1f').collect();
        let [
            time,
            author,
            email,
            committer,
            committer_email,
            subject,
            body,
        ] = parts[..]
        else {
            return None;
        };
        let ours = [author, committer] == [identity.name.as_str(); 2]
            && [email, committer_email] == [identity.email.as_str(); 2]
            || body.starts_with("Affected files:");
        ours.then(|| LastBackup {
            time: time.parse().unwrap_or(0),
            subject: subject.to_owned(),
        })
    })
}

fn changes(
    repo: &mut Repo,
    engine: &Engine,
    cancel: &Cancel,
) -> Result<(Vec<Change>, Option<Gone>), StageError> {
    // New objects land in a private folder, which reads the repository's own.
    let objects = repo.scratch.file("objects");
    fs::create_dir(&objects)?;
    repo.env.extend([
        ("GIT_OBJECT_DIRECTORY".into(), objects.into_os_string()),
        (
            "GIT_ALTERNATE_OBJECT_DIRECTORIES".into(),
            repo.common_dir.join("objects").into_os_string(),
        ),
    ]);
    let base = base(repo)?;
    let index = repo.copy_index()?;
    stage::drop_outside(repo, &index, &base)?;
    let mut plan = stage::scan(repo, &index, &base, &[], engine.max_file)?;
    let small =
        plan.add.len() + plan.remove.len() <= MAX_COUNTED_FILES && plan.bytes <= MAX_COUNTED_BYTES;
    let counts = small && !cancel.is_cancelled();
    // Telling moved files from deleted ones takes staging them, so it is done for many
    // deletions however large the rest is.
    let mut gone = None;
    if counts || (plan.remove.len() > 20 && !cancel.is_cancelled()) {
        let staged = stage::apply(repo, &index, &base, &mut plan, &[], engine.max_file)?;
        gone = stage::mass_deletion(repo, &index, &base, &staged)?;
    }
    let mut changes = if counts {
        counted(repo, &index, &base, &plan)?
    } else {
        listed(repo, &plan)
    };
    for (path, (why, new)) in &plan.left_out {
        changes.push(Change {
            path: within(repo, path),
            old_path: None,
            kind: if *new {
                ChangeKind::New
            } else {
                ChangeKind::Changed
            },
            lines: None,
            left_out: Some(*why),
            tracked_secret: false,
        });
    }
    changes.sort_by(|a, b| crate::scan::natural_cmp(&a.path, &b.path));
    Ok((changes, gone))
}

fn listed(repo: &Repo, plan: &Plan) -> Vec<Change> {
    let change = |path: &String, kind| Change {
        path: within(repo, path),
        old_path: None,
        kind,
        lines: None,
        left_out: None,
        tracked_secret: plan.tracked_secrets.contains(path),
    };
    plan.add
        .iter()
        .map(|path| {
            let new = plan.new.contains(path);
            change(
                path,
                if new {
                    ChangeKind::New
                } else {
                    ChangeKind::Changed
                },
            )
        })
        .chain(
            plan.remove
                .iter()
                .map(|path| change(path, ChangeKind::Deleted)),
        )
        .collect()
}

fn counted(
    repo: &Repo,
    index: &std::path::Path,
    base: &str,
    plan: &Plan,
) -> io::Result<Vec<Change>> {
    let diff = |format: &str| {
        repo.git()
            .index(index)
            .args([
                "diff-index",
                "--cached",
                "--find-renames",
                "--no-ext-diff",
                "--no-textconv",
                "-z",
                format,
                base,
            ])
            .ok()
    };
    // `<added>\t<removed>\t<path>`, or for a rename no path and then both.
    let numstat = diff("--numstat")?;
    let mut lines = HashMap::new();
    let mut records = numstat.split(|&b| b == 0);
    while let Some(record) = records.next() {
        let text = String::from_utf8_lossy(record);
        let mut parts = text.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let path = if path.is_empty() {
            let _old = records.next();
            String::from_utf8_lossy(records.next().unwrap_or_default()).into_owned()
        } else {
            path.to_owned()
        };
        if let (Ok(added), Ok(removed)) = (added.parse(), removed.parse()) {
            lines.insert(path, (added, removed));
        }
    }
    let statuses = diff("--name-status")?;
    let mut records = fields(&statuses);
    let mut changes = Vec::new();
    while let (Some(status), Some(mut path)) = (records.next(), records.next()) {
        let mut old_path = None;
        let kind = match status.chars().next() {
            Some('A') => ChangeKind::New,
            Some('D') => ChangeKind::Deleted,
            Some('R') => {
                let Some(new) = records.next() else {
                    break;
                };
                old_path = Some(within(repo, &std::mem::replace(&mut path, new)));
                ChangeKind::Renamed
            }
            _ => ChangeKind::Changed,
        };
        changes.push(Change {
            lines: lines.get(&path).copied(),
            tracked_secret: plan.tracked_secrets.contains(&path),
            path: within(repo, &path),
            old_path,
            kind,
            left_out: None,
        });
    }
    Ok(changes)
}
