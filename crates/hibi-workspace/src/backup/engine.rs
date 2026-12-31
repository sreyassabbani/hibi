//! Hibi's own backup: the run `docs/backups-plan.md` describes.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::lock::Lock;
use super::merge::{self, Sync};
use super::repo::{OpenError, Repo, fields};
use super::stage::{self, Plan, StageError, Staged};
use super::status::due;
use super::{
    Blocker, Cancel, DEFAULT_INTERVAL, End, Failure, HIBI, LeftOut, OpenNotes, PushProblem, Report,
    Request, Status, StatusResult, Summary, Trigger, now,
};

/// The identity to suggest for a repository that has none.
pub const SUGGESTED_IDENTITY: (&str, &str) = ("Hibi Backup", "hibi-backup@local.invalid");

/// Who a repository's backups are committed by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub email: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateError {
    GitMissing,
    AlreadyRepository,
    /// The home folder or the whole disk, which nobody means to back up.
    TooBroad,
    Failed(String),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    /// Any local Git command.
    pub local: Duration,
    /// Committing, which runs hooks and may sign.
    pub commit: Duration,
    /// Each push and fetch.
    pub network: Duration,
    /// How long "Back up now" waits for another run.
    pub busy: Duration,
    /// How long an `index.lock` may stay before it counts.
    pub index_lock: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            local: Duration::from_secs(120),
            commit: Duration::from_secs(120),
            network: Duration::from_secs(60),
            busy: Duration::from_secs(90),
            index_lock: Duration::from_secs(5),
        }
    }
}

/// Backups of one workspace folder. Cheap to make and to clone, and holds no state: everything
/// is in the repository.
#[derive(Clone, Debug)]
pub struct Engine {
    folder: PathBuf,
    /// How often this waker's person chose, if it has such a setting. The status file's interval
    /// goes before it, so that every waker agrees.
    chosen: Option<u64>,
    /// Settings state the interval, so it goes before the status file's.
    fixed: bool,
    /// Who to commit as, instead of the repository's own identity.
    pub(super) committer: Option<Identity>,
    /// Whether to write change lists, instead of what the folder's own file says.
    daily_log: Option<bool>,
    by: &'static str,
    pub(super) max_file: u64,
    pub(super) env: Vec<(OsString, OsString)>,
    pub(super) limits: Limits,
}

impl Engine {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            chosen: None,
            fixed: false,
            committer: None,
            daily_log: None,
            by: HIBI,
            max_file: stage::MAX_FILE,
            env: Vec::new(),
            limits: Limits::default(),
        }
    }

    /// The person chose to back up every `seconds`. It is written where there is no schedule yet,
    /// and by [`Self::reschedule`] and [`Self::postpone`] when they choose.
    pub fn every(mut self, seconds: u64) -> Self {
        self.chosen = Some(seconds.max(60));
        self
    }

    /// The config file says to back up every `seconds`, whatever the status file held. The
    /// file is brought in step when a run is considered.
    pub fn fixed(mut self, seconds: u64) -> Self {
        self.chosen = Some(seconds.max(60));
        self.fixed = true;
        self
    }

    /// Commits as `identity`, author and committer both, whatever the repository says. Signing
    /// still uses the key it would have used.
    pub fn committer(mut self, identity: Identity) -> Self {
        self.committer = Some(identity);
        self
    }

    /// Whether to write finished days' change lists, as resolved from every settings file.
    pub fn daily_log(mut self, on: bool) -> Self {
        self.daily_log = Some(on);
        self
    }

    /// Who the status file says ran.
    pub fn by(mut self, name: &'static str) -> Self {
        self.by = name;
        self
    }

    /// Sets a variable for every program this runs, as a test does to keep Git away from the
    /// person's own configuration.
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The repository's Git folder, to watch. `None` without a repository.
    pub fn git_dir(&self) -> Option<PathBuf> {
        Repo::open(self).ok().map(|repo| repo.git_dir)
    }

    pub fn status(&self) -> Option<Status> {
        Status::read(&self.git_dir()?)
    }

    /// Whether a run on a timer has anything to do.
    pub fn due(&self, now: u64) -> bool {
        self.git_dir().is_some_and(|git_dir| {
            self.keep_in_step(&git_dir, now);
            self.scheduled(&git_dir, now).is_ok()
        })
    }

    /// [`Self::due`] without starting Git, for a program woken every minute. True when in doubt,
    /// as for a folder that is no repository, so that a run finds out.
    pub fn may_be_due(&self, now: u64) -> bool {
        find_git_dir(&self.folder).is_none_or(|git_dir| {
            self.keep_in_step(&git_dir, now);
            self.scheduled(&git_dir, now).is_ok()
        })
    }

    /// Where Settings state the interval, writes it where every waker and the app read it.
    fn keep_in_step(&self, git_dir: &Path, now: u64) {
        if !self.fixed {
            return;
        }
        if let Some(mut status) = Status::read(git_dir)
            && let Some(interval) = self.chosen
            && status.interval != interval
        {
            status.interval = interval;
            status.next = status.next.map(|next| next.min(now + interval));
            let _ = status.write(git_dir);
        }
    }

    /// The person chose how often: writes it where every waker reads it. A shorter period takes
    /// effect at once, and a run that is owed stays owed.
    pub fn reschedule(&self, now: u64) -> io::Result<()> {
        let Some(git_dir) = self.git_dir() else {
            return Ok(());
        };
        let mut status = Status::read(&git_dir).unwrap_or_else(|| self.blank());
        status.interval = self.chosen.unwrap_or(DEFAULT_INTERVAL);
        status.next = status.next.map(|next| next.min(now + status.interval));
        status.write(&git_dir)
    }

    /// Puts the first scheduled run a whole interval away, as when backups are turned on, so
    /// that nothing is committed or pushed before the person has looked at the settings. A killed
    /// run's repair still doesn't wait.
    pub fn postpone(&self, now: u64) -> io::Result<()> {
        let Some(git_dir) = self.git_dir() else {
            return Ok(());
        };
        let before = Status::read(&git_dir);
        let interval = self
            .chosen
            .or(before.as_ref().map(|status| status.interval));
        let mut status = before.unwrap_or_else(|| self.blank());
        status.interval = interval.unwrap_or(DEFAULT_INTERVAL);
        status.next = Some(now + status.interval);
        status.write(&git_dir)
    }

    /// The schedule of a repository that has never been backed up.
    fn blank(&self) -> Status {
        Status {
            version: 1,
            by: self.by.to_owned(),
            interval: self.interval(None),
            started: 0,
            finished: 0,
            next: None,
            result: None,
            reason: None,
            message: String::new(),
        }
    }

    fn interval(&self, status: Option<&Status>) -> u64 {
        status
            .filter(|_| !self.fixed)
            .map(|status| status.interval)
            .or(self.chosen)
            .unwrap_or(DEFAULT_INTERVAL)
    }

    fn scheduled(&self, git_dir: &Path, now: u64) -> Result<(), End> {
        // A run that was killed while writing files is repaired without waiting.
        if git_dir.join(merge::JOURNAL).exists() {
            return Ok(());
        }
        match Status::read(git_dir) {
            Some(status) if !due(status.next, status.interval, now) => Err(End::NotDue),
            _ => Ok(()),
        }
    }

    /// What the next backup will hold, and the state of the repository.
    pub fn summary(&self, cancel: &Cancel) -> Summary {
        super::summary::summary(self, cancel)
    }

    /// The repository's own identity, without which nothing is committed.
    pub fn identity(&self) -> Option<Identity> {
        Repo::open(self).ok()?.identity
    }

    /// Writes `user.name` and `user.email` in the repository's own configuration.
    pub fn set_identity(&self, identity: &Identity) -> io::Result<()> {
        let repo = Repo::open(self).map_err(|_| io::Error::other("Not a repository."))?;
        let odd =
            |text: &str| text.trim().is_empty() || text.contains(['\n', '\r', '\0', '<', '>']);
        if odd(&identity.name) || odd(&identity.email) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "A name and an email, on one line each.",
            ));
        }
        for (key, value) in [
            ("user.name", &identity.name),
            ("user.email", &identity.email),
        ] {
            repo.git()
                .args(["config", "--local", "--replace-all", key, value.trim()])
                .ok()?;
        }
        Ok(())
    }

    /// Makes the folder a repository.
    pub fn create_repository(&self) -> Result<(), CreateError> {
        match Repo::open(self) {
            Ok(_) => return Err(CreateError::AlreadyRepository),
            Err(OpenError::GitMissing) => return Err(CreateError::GitMissing),
            Err(OpenError::Unusable(why)) => return Err(CreateError::Failed(why)),
            Err(OpenError::NotARepository) => {}
        }
        let failed = |err: io::Error| CreateError::Failed(err.to_string());
        let folder = self.folder.canonicalize().map_err(failed)?;
        let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
        if folder.parent().is_none() || Some(&folder) == home.as_ref() {
            return Err(CreateError::TooBroad);
        }
        let program = crate::tools::find("git", None, None, None)
            .ok_or(CreateError::GitMissing)?
            .path;
        let mut command = crate::git::Git::at(program, &folder).command();
        super::repo::quiet_env(&mut command);
        command
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .arg("init");
        let scratch = super::process::Scratch::new().map_err(failed)?;
        let out = super::process::run(command, None, self.limits.local, None, &scratch)
            .map_err(failed)?;
        if out.success() {
            Ok(())
        } else {
            Err(CreateError::Failed(out.said()))
        }
    }

    fn back_up(&self, repo: &Repo, request: &Request) -> Report {
        let mut report = Report::new(End::Nothing);
        report.end = match self.steps(repo, request, &mut report) {
            Ok(end) => end,
            Err(StageError::Blocked(blocker)) => End::Blocked(blocker),
            Err(StageError::Io(err)) if err.kind() == io::ErrorKind::TimedOut => {
                End::Failed(Failure::TimedOut)
            }
            Err(StageError::Io(err)) => End::Failed(Failure::Other(err.to_string())),
        };
        report
    }

    fn steps(
        &self,
        repo: &Repo,
        request: &Request,
        report: &mut Report,
    ) -> Result<End, StageError> {
        if let Some(blocker) = blocker(repo, IndexLock::Wait(self.limits.index_lock)) {
            return Ok(End::Blocked(blocker));
        }
        merge::recover(repo)?;
        // What is here is committed before anything is merged into it.
        if request.pull
            && let Some(upstream) = merge::upstream(repo)
        {
            if let Some(end) = self.commit(repo, request, report)? {
                return Ok(end);
            }
            if let Some(end) = self.pull(repo, &upstream, request, report)? {
                return Ok(end);
            }
        }
        // After a pull, so that another computer's lists are there to add to.
        if let Some(now) = &request.lists {
            self.write_lists(repo, now, report);
        }
        if let Some(end) = self.commit(repo, request, report)? {
            return Ok(end);
        }
        let committed = report.committed.is_some();
        let Some(upstream) = merge::upstream(repo) else {
            return Ok(if committed { End::Saved } else { End::Nothing });
        };
        if repo.resolve("HEAD").is_none() || merge::unpushed(repo) == 0 {
            return Ok(End::Nothing);
        }
        failpoint("push");
        Ok(
            match merge::sync(repo, self, &upstream, &request.cancel, &mut report.merged)? {
                Sync::Pushed => End::Pushed,
                Sync::NotPushed(problem) => End::NotPushed(problem),
                Sync::Conflict(files) => End::Conflict(files),
                Sync::Failed(failure) => End::Failed(failure),
            },
        )
    }

    /// Brings the remote's commits in. `Some` ends the run.
    fn pull(
        &self,
        repo: &Repo,
        upstream: &merge::Upstream,
        request: &Request,
        report: &mut Report,
    ) -> Result<Option<End>, StageError> {
        // A repository without a commit has nothing to merge into.
        if repo.resolve("HEAD").is_none() {
            return Ok(None);
        }
        let failed = merge::pull(repo, self, upstream, &request.cancel, &mut report.merged)?;
        Ok(match failed {
            None => None,
            // No trouble yet, when nothing here is waiting to go.
            Some(Sync::NotPushed(problem @ (PushProblem::Offline | PushProblem::TimedOut)))
                if merge::unpushed(repo) == 0 =>
            {
                report.pull_failed = Some(problem);
                None
            }
            Some(Sync::Pushed) => None,
            Some(Sync::NotPushed(problem)) => Some(End::NotPushed(problem)),
            Some(Sync::Conflict(files)) => Some(End::Conflict(files)),
            Some(Sync::Failed(failure)) => Some(End::Failed(failure)),
        })
    }

    /// Writes finished days' change lists, once a day and after a pull brought something.
    fn write_lists(&self, repo: &Repo, now: &jiff::Zoned, report: &mut Report) {
        if !self
            .daily_log
            .unwrap_or_else(|| crate::daily::logs(&self.folder))
        {
            return;
        }
        // Once a day is enough, and leaves alone what a person then takes out of a list.
        let marker = repo.git_dir.join("hibi-backup.lists");
        let today = format!("{}\n{}", now.date(), self.folder.display());
        if !report.merged && fs::read_to_string(&marker).is_ok_and(|done| done == today) {
            return;
        }
        match crate::daily::write_past(&self.folder, now) {
            Ok(written) => {
                report.listed = written;
                let _ = crate::write_atomic(&marker, &today);
            }
            Err(err) => report.lists_error = Some(err.to_string()),
        }
    }

    /// Commits what changed in the folder. `Some` ends the run.
    fn commit(
        &self,
        repo: &Repo,
        request: &Request,
        report: &mut Report,
    ) -> Result<Option<End>, StageError> {
        // Once more if someone else commits meanwhile.
        for _ in 0..2 {
            let head = repo.resolve("HEAD");
            let base = base(repo)?;
            let index = repo.copy_index()?;
            stage::drop_outside(repo, &index, &base)?;
            let mut plan = stage::scan(repo, &index, &base, &request.include, self.max_file)?;
            failpoint("stage");
            let staged = stage::apply(
                repo,
                &index,
                &base,
                &mut plan,
                &request.include,
                self.max_file,
            )?;
            report.left_out = left_out(repo, &plan);
            if request.cancel.is_cancelled() {
                return Ok(Some(End::Cancelled));
            }
            if repo.resolve("HEAD") != head {
                continue;
            }
            if let Some(gone) = stage::mass_deletion(repo, &index, &base, &staged)?
                && gone.count > request.allow_gone
            {
                return Ok(Some(End::Held(gone.count)));
            }
            if staged.is_empty() {
                sync_index(repo, &plan)?;
                return Ok(None);
            }
            // The folder going away would look like every note being deleted.
            if !self.folder.is_dir() {
                return Err(io::Error::other("The folder is gone.").into());
            }
            let subject = request
                .message
                .as_deref()
                .map(|message| message.replace('\0', ""))
                .filter(|message| !message.trim().is_empty())
                .unwrap_or_else(|| {
                    let time = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S");
                    format!("vault backup: {time}")
                });
            let message = repo.scratch.file("message");
            fs::write(&message, commit_message(&subject, &staged))?;
            failpoint("commit");
            let out = repo
                .git()
                .index(&index)
                .limit(self.limits.commit)
                .args(["commit", "--quiet", "--cleanup=whitespace", "-F"])
                .arg(&message)
                .run()?;
            failpoint("publish");
            let new = repo.resolve("HEAD");
            // Ours is the commit whose tree the private index holds, hooks' changes included.
            // Git can succeed and be stopped in a `post-commit` hook, or refuse because `HEAD`
            // moved, so neither the exit code nor `HEAD` says alone whether there is one.
            let tree = repo.git().index(&index).args(["write-tree"]).text()?;
            let made = match &new {
                Some(new) if Some(new) != head.as_ref() => Some(tree_and_parent(repo, new)?),
                _ => None,
            };
            let committed = out.success() || made.as_ref().is_some_and(|(made, _)| *made == tree);
            if new == head {
                let said = out.said();
                return Ok(Some(End::Failed(if out.timed_out() {
                    Failure::TimedOut
                } else if said.contains("failed to write commit object")
                    || said.contains("failed to sign")
                {
                    Failure::Signing(said)
                } else {
                    Failure::Commit(said)
                })));
            }
            if !committed {
                continue;
            }
            // A commit made elsewhere since `HEAD` was read would be undone by ours, which holds
            // the files from before it. Take ours back: the branch moves and nothing else does.
            if let (Some(head), Some(new), Some((made, Some(parent)))) = (&head, &new, &made)
                && *made == tree
                && parent != head
            {
                repo.git().args(["update-ref", "HEAD", parent, new]).ok()?;
                continue;
            }
            report.committed = new;
            sync_index(repo, &plan)?;
            return Ok(None);
        }
        Ok(Some(End::Failed(Failure::Other(
            "Someone else kept committing.".to_owned(),
        ))))
    }
}

impl Engine {
    /// Runs one backup. Blocks until it ends.
    pub fn run(&self, _notes: OpenNotes, request: &Request) -> Report {
        let repo = match Repo::open(self) {
            Ok(repo) => repo,
            Err(OpenError::GitMissing) => return Report::new(End::Blocked(Blocker::GitMissing)),
            Err(OpenError::NotARepository) => {
                return Report::new(End::Blocked(Blocker::NotARepository));
            }
            Err(OpenError::Unusable(why)) => {
                return Report::new(End::Failed(Failure::Other(why)));
            }
        };
        let scheduled = request.trigger == Trigger::Scheduled;
        self.keep_in_step(&repo.git_dir, now());
        if scheduled && let Err(end) = self.scheduled(&repo.git_dir, now()) {
            return Report::new(end);
        }
        let waiting = Instant::now();
        let _lock = loop {
            if request.cancel.is_cancelled() {
                return Report::new(End::Cancelled);
            }
            match Lock::acquire(&repo.git_dir) {
                Ok(Some(lock)) => break lock,
                // The next check reads how the other run went.
                Ok(None) if scheduled || waiting.elapsed() >= self.limits.busy => {
                    return Report::new(End::Busy);
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(err) => {
                    return Report::new(End::Failed(Failure::Other(err.to_string())));
                }
            }
        };
        // Another window may have backed up while we took the lock.
        if scheduled && let Err(end) = self.scheduled(&repo.git_dir, now()) {
            return Report::new(end);
        }
        let previous = Status::read(&repo.git_dir);
        let started = now();
        failpoint("locked");
        let mut report = self.back_up(&repo, request);
        report.previous = previous;
        let finished = now();
        let (result, reason, message) = describe(&report);
        // Read again: how often may have been chosen while this ran.
        let interval = self.interval(Status::read(&repo.git_dir).as_ref());
        let status = Status {
            version: 1,
            by: self.by.to_owned(),
            interval,
            started,
            finished,
            // One cut short by quitting is still owed, so the next launch runs it.
            next: Some(match report.end {
                End::Cancelled | End::NotPushed(PushProblem::Cancelled) => finished,
                _ => finished.saturating_add(interval),
            }),
            result: Some(result),
            reason: reason.map(str::to_owned),
            message,
        };
        // The run is what it is whether or not this can be written.
        let _ = status.write(&repo.git_dir);
        report
    }
}

/// The Git folder of the repository `folder` is in, found the way Git does but without it.
fn find_git_dir(folder: &Path) -> Option<PathBuf> {
    let folder = folder.canonicalize().ok()?;
    folder.ancestors().find_map(|dir| {
        let dot_git = dir.join(".git");
        if dot_git.join("HEAD").is_file() {
            return Some(dot_git);
        }
        // A worktree or submodule points at it.
        let text = fs::read_to_string(&dot_git).ok()?;
        let target = text.strip_prefix("gitdir:")?.trim();
        Some(dir.join(target))
    })
}

/// A commit's tree and first parent.
fn tree_and_parent(repo: &Repo, commit: &str) -> io::Result<(String, Option<String>)> {
    let line = repo
        .git()
        .args(["log", "-1", "--no-show-signature", "--format=%T %P"])
        .arg(commit)
        .text()?;
    let mut parts = line.split(' ');
    Ok((
        parts.next().unwrap_or_default().to_owned(),
        parts.next().map(str::to_owned),
    ))
}

/// What `HEAD` holds, to compare with: the empty tree before the first commit.
pub(super) fn base(repo: &Repo) -> io::Result<String> {
    match repo.resolve("HEAD") {
        Some(head) => Ok(head),
        None => repo
            .git()
            .args(["hash-object", "-t", "tree", "--stdin"])
            .input(Vec::new())
            .text(),
    }
}

/// When an `index.lock` counts as staying.
#[derive(Clone, Copy)]
pub(super) enum IndexLock {
    /// Still there after waiting this long.
    Wait(Duration),
    /// Already this old, for a look that mustn't wait.
    Old(Duration),
}

/// The state that stops a backup, if the repository is in one.
pub(super) fn blocker(repo: &Repo, index_lock: IndexLock) -> Option<Blocker> {
    let under_way = [
        ("MERGE_HEAD", Blocker::Merging),
        ("rebase-merge", Blocker::Rebasing),
        ("rebase-apply", Blocker::Rebasing),
        ("CHERRY_PICK_HEAD", Blocker::CherryPicking),
        ("REVERT_HEAD", Blocker::Reverting),
        ("sequencer", Blocker::CherryPicking),
        ("BISECT_LOG", Blocker::Bisecting),
    ];
    if let Some((_, blocker)) = under_way
        .into_iter()
        .find(|(name, _)| repo.git_dir.join(name).exists())
    {
        return Some(blocker);
    }
    let branch = repo.git().args(["symbolic-ref", "-q", "HEAD"]).run();
    if branch.is_ok_and(|out| out.code() == Some(1)) {
        return Some(Blocker::DetachedHead);
    }
    let lock = repo.git_dir.join("index.lock");
    let waiting = Instant::now();
    while let Ok(meta) = fs::symlink_metadata(&lock) {
        let stayed = match index_lock {
            IndexLock::Wait(limit) => waiting.elapsed() >= limit,
            IndexLock::Old(age) => meta
                .modified()
                .is_ok_and(|time| time.elapsed().is_ok_and(|since| since >= age)),
        };
        if stayed {
            return Some(Blocker::IndexLocked(lock));
        }
        if matches!(index_lock, IndexLock::Old(_)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let unmerged = repo.git().args(["ls-files", "-u", "-z"]).ok();
    if unmerged.is_ok_and(|out| !out.is_empty()) {
        return Some(Blocker::Conflicted);
    }
    repo.identity.is_none().then_some(Blocker::NoIdentity)
}

/// Brings the index up to what was committed from the private one, for the folder only and not
/// for files that were left out. This also repairs it after a run that was killed in between.
fn sync_index(repo: &Repo, plan: &Plan) -> io::Result<()> {
    let Some(head) = repo.resolve("HEAD") else {
        return Ok(());
    };
    let out = repo
        .git()
        .args([
            "diff-index",
            "--cached",
            "--name-only",
            "--no-renames",
            "-z",
            &head,
        ])
        .ok()?;
    let stale: Vec<String> = fields(&out)
        .filter(|path| path.starts_with(&repo.prefix) && !plan.left_out.contains_key(path))
        .collect();
    // A lock someone else holds leaves it for the next run.
    let _ = repo.publish(&stale);
    Ok(())
}

fn left_out(repo: &Repo, plan: &Plan) -> Vec<(String, LeftOut)> {
    plan.left_out
        .iter()
        .map(|(path, (why, _))| (within(repo, path), *why))
        .collect()
}

/// A path from the workspace folder.
pub(super) fn within(repo: &Repo, path: &str) -> String {
    path.strip_prefix(&repo.prefix).unwrap_or(path).to_owned()
}

fn commit_message(subject: &str, staged: &[Staged]) -> String {
    const LISTED: usize = 500;
    let mut message = format!("{}\n\nAffected files:\n", subject.trim_end());
    for entry in staged.iter().take(LISTED) {
        // A name with a line break would read as two.
        for c in entry.path.chars() {
            if c.is_control() {
                message.extend(c.escape_default());
            } else {
                message.push(c);
            }
        }
        message.push('\n');
    }
    if staged.len() > LISTED {
        message.push_str(&format!("and {} more\n", staged.len() - LISTED));
    }
    message
}

impl Report {
    /// The status file's words for how a run ended.
    pub fn outcome(&self) -> (StatusResult, Option<&'static str>, String) {
        describe(self)
    }
}

fn describe(report: &Report) -> (StatusResult, Option<&'static str>, String) {
    use StatusResult::{Conflict, Failed, NotPushed, Nothing, Ok};
    let text = |text: &str| text.to_owned();
    match &report.end {
        End::Pushed => (Ok, None, text("Pushed")),
        End::Saved => (Ok, None, text("Saved on this Mac only")),
        End::NotPushed(problem) => {
            let (reason, message) = match problem {
                PushProblem::Offline => ("offline", "The remote couldn’t be reached"),
                PushProblem::SignIn => ("sign-in", "The remote needs you to sign in"),
                PushProblem::Missing => ("missing", "The remote repository is gone"),
                PushProblem::Rejected(_) => ("rejected", "The remote rejected the push"),
                PushProblem::TimedOut => ("timed-out", "The remote took too long"),
                PushProblem::LocalChanges(_) => {
                    ("local-changes", "Merging would overwrite local changes")
                }
                PushProblem::Cancelled => ("cancelled", "Stopped before pushing"),
                PushProblem::Other(_) => ("other", "The push failed"),
            };
            (NotPushed, Some(reason), text(message))
        }
        End::Conflict(files) => (Conflict, None, format!("Conflict in {}", files.join(", "))),
        End::Blocked(blocker) => {
            let (reason, message) = match blocker {
                Blocker::GitMissing => ("no-git", "Git isn’t installed"),
                Blocker::NotARepository => ("no-repository", "Not a repository"),
                Blocker::Merging => ("merge", "A merge is under way"),
                Blocker::Rebasing => ("rebase", "A rebase is under way"),
                Blocker::CherryPicking => ("cherry-pick", "A cherry-pick is under way"),
                Blocker::Reverting => ("revert", "A revert is under way"),
                Blocker::Bisecting => ("bisect", "A bisect is under way"),
                Blocker::DetachedHead => ("detached", "No branch is checked out"),
                Blocker::IndexLocked(_) => ("index-locked", "Git is locked"),
                Blocker::Conflicted => ("conflicted", "Files have conflicts"),
                Blocker::NoIdentity => ("identity", "The repository has no name and email"),
            };
            (Failed, Some(reason), text(message))
        }
        End::Failed(failure) => {
            let (reason, message) = match failure {
                Failure::Commit(said) => ("commit", said.as_str()),
                Failure::Signing(_) => ("signing", "The commit couldn’t be signed"),
                Failure::TimedOut => ("timed-out", "Git took too long"),
                Failure::Other(said) => ("other", said.as_str()),
            };
            (Failed, Some(reason), text(message))
        }
        End::Held(count) => (
            Failed,
            Some("held"),
            format!("{count} files are gone, so nothing was backed up"),
        ),
        End::Cancelled => (Failed, Some("cancelled"), text("Stopped")),
        End::Nothing | End::NotDue | End::Busy => (Nothing, None, text("Nothing to back up")),
    }
}

/// Lets a test kill a run at a chosen step.
pub(super) fn failpoint(_step: &str) {
    #[cfg(test)]
    if std::env::var("HIBI_TEST_DIE_AT").is_ok_and(|at| at == _step) {
        // SAFETY: the process ends here, as a crash or a forced quit would.
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    }
}
