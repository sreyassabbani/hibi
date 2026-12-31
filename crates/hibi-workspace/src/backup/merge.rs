//! Pushing, and bringing in the remote's commits when it has some.
//!
//! `git merge` can leave conflict markers in notes, or a merge under way when a hook or a signing
//! program fails or the run is killed. So the merge is made inside the object store with
//! `git merge-tree`, committed with `git commit-tree`, and applied with a fast-forward, which Git
//! refuses before writing anything if it would overwrite work.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::macos::fs::MetadataExt;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::repo::{Repo, fields};
use super::stage::folded;
use super::{Cancel, Engine, Failure, PushProblem};

/// Where a branch pushes.
pub struct Upstream {
    pub remote: String,
    /// `refs/heads/<name>` on the remote.
    pub branch: String,
}

pub fn upstream(repo: &Repo) -> Option<Upstream> {
    let head = repo
        .git()
        .args(["symbolic-ref", "-q", "--short", "HEAD"])
        .text()
        .ok()?;
    Some(Upstream {
        remote: repo.config(&format!("branch.{head}.remote"))?,
        branch: repo.config(&format!("branch.{head}.merge"))?,
    })
}

/// How many commits the upstream doesn't have. All of them before anything was pushed to it.
pub fn unpushed(repo: &Repo) -> u64 {
    let count = |range: &str| {
        repo.git()
            .args(["rev-list", "--count", range, "--"])
            .text()
            .ok()
            .and_then(|text| text.parse().ok())
    };
    count("@{upstream}..HEAD")
        .or_else(|| count("HEAD"))
        .unwrap_or(0)
}

#[derive(Debug)]
pub enum Sync {
    Pushed,
    NotPushed(PushProblem),
    Conflict(Vec<String>),
    Failed(Failure),
}

/// Brings the remote's branch in without pushing. `None` when that went well, including when the
/// remote has no such branch yet.
pub fn pull(
    repo: &Repo,
    engine: &Engine,
    to: &Upstream,
    cancel: &Cancel,
    merged: &mut bool,
) -> io::Result<Option<Sync>> {
    if cancel.is_cancelled() {
        return Ok(Some(Sync::NotPushed(PushProblem::Cancelled)));
    }
    Ok(match merge(repo, engine, to, cancel, merged)? {
        Some(Sync::NotPushed(PushProblem::Other(said)))
            if said.contains("couldn't find remote ref") =>
        {
            None
        }
        end => end,
    })
}

const SSH: &str = "/usr/bin/ssh";

/// SSH must fail where it would ask for something.
pub(super) fn ssh(repo: &Repo) -> Option<String> {
    let set = |name: &str| {
        repo.env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .or_else(|| std::env::var_os(name))
            .and_then(|value| value.into_string().ok())
    };
    let chosen = set("GIT_SSH_COMMAND").or_else(|| repo.config("core.sshCommand"));
    // `GIT_SSH` names a program that can't be given options.
    if chosen.is_none() && set("GIT_SSH").is_some() {
        return None;
    }
    // macOS's own, which reads passphrases from the Keychain as `~/.ssh/config` may ask it to.
    // Others, such as Nix's, refuse that configuration.
    let ours = if Path::new(SSH).exists() { SSH } else { "ssh" };
    Some(format!(
        "{} -o BatchMode=yes",
        chosen.as_deref().unwrap_or(ours)
    ))
}

pub(super) fn remote<'a>(
    repo: &'a Repo,
    engine: &Engine,
    cancel: &'a Cancel,
) -> super::repo::Call<'a> {
    let call = repo
        .git()
        .limit(engine.limits.network)
        .cancel(cancel)
        // What went wrong is read from the messages.
        .env("LC_MESSAGES", "C")
        .env("LANGUAGE", "C")
        .env("LC_ALL", "");
    match ssh(repo) {
        Some(ssh) => call.env("GIT_SSH_COMMAND", ssh),
        None => call,
    }
}

enum Push {
    Done,
    /// The remote has commits this Mac doesn't.
    Behind,
    Failed(PushProblem),
}

fn push(repo: &Repo, engine: &Engine, to: &Upstream, cancel: &Cancel) -> io::Result<Push> {
    let out = remote(repo, engine, cancel)
        .args([
            "push",
            "--porcelain",
            "--no-recurse-submodules",
            "--",
            &to.remote,
        ])
        // No `+`, so never forced, and only this branch whatever `push.default` says.
        .arg(format!("HEAD:{}", to.branch))
        .run()?;
    if out.success() {
        return Ok(Push::Done);
    }
    if out.cancelled {
        return Ok(Push::Failed(PushProblem::Cancelled));
    }
    if out.timed_out() {
        return Ok(Push::Failed(PushProblem::TimedOut));
    }
    let report = String::from_utf8_lossy(&out.stdout);
    let refused = report.lines().find(|line| line.starts_with('!'));
    if let Some(line) = refused {
        if line.contains("(fetch first)") || line.contains("(non-fast-forward)") {
            return Ok(Push::Behind);
        }
        let why = line.rsplit('\t').next().unwrap_or(line);
        let said = format!("{why}\n{}", out.stderr.trim());
        return Ok(Push::Failed(PushProblem::Rejected(said.trim().to_owned())));
    }
    Ok(Push::Failed(problem(&out.said())))
}

/// Why the remote couldn't be used, from what Git and SSH said.
pub fn problem(said: &str) -> PushProblem {
    let lower = said.to_lowercase();
    let any = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    if any(&[
        "authentication failed",
        "permission denied (",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "host key verification failed",
        "passphrase",
        "returned error: 401",
        "returned error: 403",
    ]) {
        PushProblem::SignIn
    } else if any(&[
        "could not resolve",
        "connection refused",
        "connection timed out",
        "operation timed out",
        "network is unreachable",
        "no route to host",
        "failed to connect",
        "connection closed",
        "connection reset",
    ]) {
        PushProblem::Offline
    } else if any(&[
        "does not appear to be a git repository",
        "repository not found",
        "' not found",
    ]) {
        PushProblem::Missing
    } else if any(&[
        "read-only",
        "unpack failed",
        "remote rejected",
        "permission denied",
    ]) {
        PushProblem::Rejected(said.to_owned())
    } else {
        PushProblem::Other(said.to_owned())
    }
}

/// Pushes, merging once if the remote has moved. `merged` is set when working files changed.
pub fn sync(
    repo: &Repo,
    engine: &Engine,
    to: &Upstream,
    cancel: &Cancel,
    merged: &mut bool,
) -> io::Result<Sync> {
    if cancel.is_cancelled() {
        return Ok(Sync::NotPushed(PushProblem::Cancelled));
    }
    match push(repo, engine, to, cancel)? {
        Push::Done => return Ok(Sync::Pushed),
        Push::Failed(problem) => return Ok(Sync::NotPushed(problem)),
        Push::Behind => {}
    }
    super::engine::failpoint("fetch");
    if let Some(end) = merge(repo, engine, to, cancel, merged)? {
        return Ok(end);
    }
    super::engine::failpoint("push-again");
    if cancel.is_cancelled() {
        return Ok(Sync::NotPushed(PushProblem::Cancelled));
    }
    Ok(match push(repo, engine, to, cancel)? {
        Push::Done => Sync::Pushed,
        Push::Failed(problem) => Sync::NotPushed(problem),
        Push::Behind => Sync::NotPushed(PushProblem::Rejected(
            "The remote changed again.".to_owned(),
        )),
    })
}

/// Brings the remote's branch in. `None` when there is now something to push.
fn merge(
    repo: &Repo,
    engine: &Engine,
    to: &Upstream,
    cancel: &Cancel,
    merged: &mut bool,
) -> io::Result<Option<Sync>> {
    let out = remote(repo, engine, cancel)
        .args([
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
        ])
        .args([&to.remote, &to.branch])
        .run()?;
    if !out.success() {
        return Ok(Some(Sync::NotPushed(if out.cancelled {
            PushProblem::Cancelled
        } else if out.timed_out() {
            PushProblem::TimedOut
        } else {
            problem(&out.said())
        })));
    }
    let (Some(ours), Some(theirs)) = (repo.resolve("HEAD"), repo.resolve("FETCH_HEAD")) else {
        return Ok(Some(Sync::NotPushed(PushProblem::Other(
            "The remote’s branch couldn’t be read.".to_owned(),
        ))));
    };
    let ancestor = |a: &str, b: &str| -> io::Result<bool> {
        Ok(repo
            .git()
            .args(["merge-base", "--is-ancestor", a, b])
            .run()?
            .success())
    };
    if ancestor(&theirs, &ours)? {
        return Ok(None);
    }
    let target = if ancestor(&ours, &theirs)? {
        theirs
    } else {
        match commit_merge(repo, engine, to, &ours, &theirs)? {
            Ok(commit) => commit,
            Err(end) => return Ok(Some(end)),
        }
    };
    super::engine::failpoint("fast-forward");
    if repo.resolve("HEAD").as_deref() != Some(&ours) {
        return Ok(Some(Sync::NotPushed(PushProblem::Other(
            "Someone else committed while merging.".to_owned(),
        ))));
    }
    let end = fast_forward(repo, engine, &ours, &target)?;
    *merged = end.is_none();
    Ok(end)
}

/// The merge commit of two branches that both moved, without touching any file.
fn commit_merge(
    repo: &Repo,
    engine: &Engine,
    to: &Upstream,
    ours: &str,
    theirs: &str,
) -> io::Result<Result<String, Sync>> {
    let out = repo
        .git()
        .args([
            "merge-tree",
            "--write-tree",
            "-z",
            "--name-only",
            "--no-messages",
            ours,
            theirs,
        ])
        .run()?;
    let mut lines = fields(&out.stdout);
    let tree = match (out.code(), lines.next()) {
        (Some(0), Some(tree)) => tree,
        (Some(1), Some(_)) => return Ok(Err(Sync::Conflict(lines.collect()))),
        _ => {
            return Ok(Err(Sync::NotPushed(PushProblem::Other(out.said()))));
        }
    };

    // The hooks `git merge` would run, over an index holding the merged files.
    let index = repo.scratch.file("merged");
    repo.git().index(&index).args(["read-tree", &tree]).ok()?;
    let message = repo.scratch.file("message");
    let branch = to.branch.strip_prefix("refs/heads/").unwrap_or(&to.branch);
    fs::write(
        &message,
        format!("Merge remote-tracking branch '{}/{branch}'\n", to.remote),
    )?;
    for hook in ["pre-merge-commit", "commit-msg"] {
        let mut call = repo.git().index(&index).limit(engine.limits.commit).args([
            "hook",
            "run",
            "--ignore-missing",
            hook,
        ]);
        if hook == "commit-msg" {
            call = call.arg("--").arg(&message);
        }
        let out = call.run()?;
        if !out.success() {
            return Ok(Err(Sync::Failed(if out.timed_out() {
                Failure::TimedOut
            } else {
                Failure::Commit(out.said())
            })));
        }
    }
    let mut call = repo
        .git()
        .limit(engine.limits.commit)
        .args(["commit-tree", &tree, "-p", ours, "-p", theirs, "-F"])
        .arg(&message);
    if repo.config_bool("commit.gpgsign") {
        call = call.arg("-S");
    }
    let out = call.run()?;
    if !out.success() {
        return Ok(Err(Sync::Failed(if out.timed_out() {
            Failure::TimedOut
        } else {
            Failure::Signing(out.said())
        })));
    }
    Ok(Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned()))
}

/// Moves the branch and the working files to `target`, which contains `HEAD`.
fn fast_forward(
    repo: &Repo,
    engine: &Engine,
    ours: &str,
    target: &str,
) -> io::Result<Option<Sync>> {
    let out = repo
        .git()
        .args([
            "diff-tree",
            "-r",
            "--no-renames",
            "--name-only",
            "-z",
            ours,
            target,
        ])
        .ok()?;
    let touched: Vec<String> = fields(&out).collect();
    let refuse = |files: Vec<String>| Ok(Some(Sync::NotPushed(PushProblem::LocalChanges(files))));

    let collisions = collisions(repo, ours, target)?;
    if !collisions.is_empty() {
        return Ok(Some(Sync::Conflict(collisions)));
    }
    let blocked: Vec<String> = touched
        .iter()
        .filter(|path| !writable(&repo.top, path))
        .cloned()
        .collect();
    if !blocked.is_empty() {
        return refuse(blocked);
    }
    // Git doesn't look for changes to files marked as unchanging.
    let out = repo.git().args(["ls-files", "-v", "-z"]).ok()?;
    let marked: Vec<String> = fields(&out)
        .filter_map(|line| {
            let (tag, path) = line.split_once(' ')?;
            let ignored = tag == "S" || tag.chars().any(|c| c.is_ascii_lowercase());
            (ignored && repo.top.join(path).exists()).then(|| path.to_owned())
        })
        .filter(|path| touched.contains(path))
        .collect();
    if !marked.is_empty() {
        return refuse(marked);
    }

    let before: Vec<(PathBuf, Option<Entry>)> = touched
        .iter()
        .map(|path| {
            let path = repo.top.join(path);
            let entry = Entry::read(&path);
            (path, entry)
        })
        .collect();
    let index = repo.copy_index()?;
    // For the next run, should this one not live to see the end of it.
    let journal = repo.git_dir.join(JOURNAL);
    crate::write_atomic(&journal, &format!("{ours} {target}\n"))?;
    let out = repo
        .git()
        .index(&index)
        .limit(engine.limits.commit)
        .env("LC_MESSAGES", "C")
        .env("LANGUAGE", "C")
        .env("LC_ALL", "")
        .args([
            "merge",
            "--quiet",
            "--ff-only",
            "--no-overwrite-ignore",
            "--no-autostash",
            "--no-stat",
            target,
        ])
        .run()?;
    super::engine::failpoint("publish-merge");
    if repo.resolve("HEAD").as_deref() == Some(target) {
        // A failing `post-merge` hook changes nothing about the merge.
        // While someone else holds the index, the journal stays for the next run to see to it.
        if repo.publish(&touched).is_ok() {
            fs::remove_file(&journal)?;
        }
        return Ok(None);
    }

    // It stopped part way, as when the disk is full or a filter fails. Put back only what Git
    // itself changed. When it refuses up front it has written nothing, so nothing is touched.
    let refused =
        out.stderr.contains("would be overwritten") || out.stderr.contains("not uptodate");
    for (path, entry) in before.iter().filter(|_| !refused) {
        let now = Entry::read(path);
        if now != *entry && written_by_git(repo, target, path, now.as_ref())? {
            Entry::restore(path, entry.as_ref())?;
        }
    }
    fs::remove_file(&journal)?;
    let dirty = dirty(repo, &index, &touched)?;
    if dirty.is_empty() {
        Ok(Some(Sync::NotPushed(PushProblem::Other(out.said()))))
    } else {
        refuse(dirty)
    }
}

pub const JOURNAL: &str = "hibi-backup.merge";

/// Finishes or undoes a fast-forward that a killed run left behind: files Git had removed or
/// half written go back to what `HEAD` has, and if the branch had already moved, the index
/// follows it. Only the holder of the lock may call this.
pub fn recover(repo: &Repo) -> io::Result<()> {
    let journal = repo.git_dir.join(JOURNAL);
    let Ok(text) = fs::read_to_string(&journal) else {
        return Ok(());
    };
    let commits: Vec<&str> = text.split_whitespace().collect();
    let hex = |oid: &&str| oid.len() >= 40 && oid.bytes().all(|b| b.is_ascii_hexdigit());
    if let [from, to] = commits[..]
        && commits.iter().all(hex)
    {
        let out = repo
            .git()
            .args([
                "diff-tree",
                "-r",
                "--no-renames",
                "--no-abbrev",
                "-z",
                from,
                to,
            ])
            .ok()?;
        let mut records = fields(&out);
        let mut touched = Vec::new();
        while let (Some(info), Some(path)) = (records.next(), records.next()) {
            let mode = info.trim_start_matches(':').split(' ').next();
            touched.push((mode.unwrap_or_default().to_owned(), path));
        }
        match repo.resolve("HEAD") {
            Some(head) if head == from => {
                // What Git made goes first, so that what it removed has room.
                touched.sort_by_key(|(mode, _)| mode != "000000");
                for (mode, path) in &touched {
                    put_back(repo, from, to, mode, path)?;
                }
            }
            Some(head) if head == to => {
                let paths: Vec<String> = touched.into_iter().map(|(_, path)| path).collect();
                repo.publish(&paths)?;
            }
            _ => {}
        }
    }
    fs::remove_file(journal)
}

/// Puts `path` back to what `from` has, if what is there is Git's doing.
fn put_back(repo: &Repo, from: &str, to: &str, mode: &str, path: &str) -> io::Result<()> {
    let file = repo.top.join(path);
    let before = match mode {
        "000000" => None,
        "160000" => return Ok(()),
        _ => {
            let kind = if mode == "120000" {
                ["cat-file", "blob"]
            } else {
                ["cat-file", "--filters"]
            };
            let bytes = repo.git().args(kind).arg(format!("{from}:{path}")).ok()?;
            Some(if mode == "120000" {
                Entry::Link(std::ffi::OsString::from_vec(bytes).into())
            } else {
                Entry::File(bytes)
            })
        }
    };
    let now = Entry::read(&file);
    if now == before || now.is_none() && file.is_dir() {
        return Ok(());
    }
    if written_by_git(repo, to, &file, now.as_ref())? {
        Entry::restore(&file, before.as_ref())?;
        if mode == "100755" {
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

/// Changed or untracked files among `paths`.
fn dirty(repo: &Repo, index: &Path, paths: &[String]) -> io::Result<Vec<String>> {
    let out = repo
        .git()
        .index(index)
        .args([
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--ignored",
        ])
        .ok()?;
    Ok(fields(&out)
        .filter_map(|line| line.get(3..).map(str::to_owned))
        .filter(|path| paths.contains(path))
        .collect())
}

/// Names the merge would add that a disk ignoring case can't keep apart from others, where
/// checking out one would overwrite the other.
fn collisions(repo: &Repo, ours: &str, target: &str) -> io::Result<Vec<String>> {
    if !repo.config_bool("core.ignorecase") {
        return Ok(Vec::new());
    }
    let names = |commit: &str| -> io::Result<Vec<String>> {
        let out = repo
            .git()
            .args(["ls-tree", "-r", "-t", "--name-only", "-z", commit])
            .ok()?;
        Ok(fields(&out).collect())
    };
    let before: HashMap<String, String> = names(ours)?
        .into_iter()
        .map(|name| (folded(&name), name))
        .collect();
    let mut seen: HashMap<String, String> = HashMap::new();
    let mut clashes = Vec::new();
    for name in names(target)? {
        let key = folded(&name);
        if let Some(other) = seen.insert(key.clone(), name.clone()) {
            // Unless both were here already.
            if before.get(&key) != Some(&name) || before.get(&key) != Some(&other) {
                clashes.push(name);
            }
        }
    }
    Ok(clashes)
}

/// Whether Git may replace or delete `path`.
fn writable(top: &Path, path: &str) -> bool {
    let locked =
        |meta: &fs::Metadata| meta.st_flags() & (libc::UF_IMMUTABLE | libc::UF_APPEND) != 0;
    let file = top.join(path);
    if fs::symlink_metadata(&file).is_ok_and(|meta| locked(&meta)) {
        return false;
    }
    let Some(folder) = file.ancestors().skip(1).find(|dir| dir.is_dir()) else {
        return false;
    };
    let Ok(name) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `name` is a terminated string.
    let allowed = unsafe { libc::access(name.as_ptr(), libc::W_OK | libc::X_OK) } == 0;
    allowed && !fs::metadata(folder).is_ok_and(|meta| locked(&meta))
}

#[derive(PartialEq, Eq)]
enum Entry {
    File(Vec<u8>),
    Link(PathBuf),
}

impl Entry {
    fn read(path: &Path) -> Option<Self> {
        let meta = fs::symlink_metadata(path).ok()?;
        if meta.is_symlink() {
            fs::read_link(path).ok().map(Self::Link)
        } else {
            meta.is_file()
                .then(|| fs::read(path).ok().map(Self::File))?
        }
    }

    fn restore(path: &Path, entry: Option<&Self>) -> io::Result<()> {
        match entry {
            None => fs::remove_file(path),
            Some(entry) => {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                match entry {
                    Self::File(bytes) => crate::write_atomic_bytes(path, bytes),
                    Self::Link(target) => {
                        let _ = fs::remove_file(path);
                        std::os::unix::fs::symlink(target, path)
                    }
                }
            }
        }
    }
}

/// Whether what is at `path` now is what the merge was writing there, or nothing at all, rather
/// than something a person saved meanwhile.
fn written_by_git(repo: &Repo, target: &str, path: &Path, now: Option<&Entry>) -> io::Result<bool> {
    let bytes = match now {
        None => return Ok(true),
        Some(Entry::File(bytes)) => bytes.clone(),
        Some(Entry::Link(to)) => to.clone().into_os_string().into_vec(),
    };
    let Ok(rel) = path.strip_prefix(&repo.top) else {
        return Ok(false);
    };
    let mut spec = std::ffi::OsString::from(format!("{target}:"));
    spec.push(rel);
    let out = repo.git().args(["cat-file", "--filters"]).arg(spec).run()?;
    // Cut short counts too.
    Ok(out.success()
        && (out.stdout == bytes || !bytes.is_empty() && out.stdout.starts_with(&bytes)))
}
