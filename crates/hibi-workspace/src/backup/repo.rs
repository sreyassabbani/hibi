//! One repository, as a run or a summary sees it.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::process::{self, Output, Scratch};
use super::{Cancel, Engine, Identity};
use crate::git::Git;

/// Variables that would move a repository, or name someone else as who made a commit.
const REMOVED: [&str; 13] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
];

/// Nothing may wait for a person to type.
const QUIET: [(&str, &str); 6] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", ""),
    ("SSH_ASKPASS", ""),
    ("SSH_ASKPASS_REQUIRE", "never"),
    ("GCM_INTERACTIVE", "never"),
    ("GIT_EDITOR", "false"),
];

#[derive(Debug)]
pub enum OpenError {
    GitMissing,
    NotARepository,
    Unusable(String),
}

pub struct Repo {
    program: PathBuf,
    /// The top of the working tree.
    pub top: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    /// The workspace folder from `top`: empty, or ending in `/`.
    pub prefix: String,
    pub identity: Option<Identity>,
    /// The GPG key to sign with, when committing under another name would lose it.
    signing_key: Option<String>,
    pub env: Vec<(OsString, OsString)>,
    /// Off while only reading, so that looking can't run a hook.
    pub hooks: bool,
    pub limit: Duration,
    pub scratch: Scratch,
}

/// Git, found where the app can run it.
fn program() -> Option<PathBuf> {
    let program = crate::tools::find("git", None, None, None)?.path;
    // Apple's stub only offers to install the developer tools, in a dialog.
    let stub = program == Path::new("/usr/bin/git")
        && !Path::new("/Library/Developer/CommandLineTools/usr/bin/git").exists()
        && !Path::new("/Applications/Xcode.app").exists();
    (!stub).then_some(program)
}

/// `PATH` with the usual places added, for hooks, `gpg` and `ssh`.
pub fn search_path() -> OsString {
    std::env::join_paths(crate::tools::system_folders()).unwrap_or_default()
}

/// Sets up any command that works in a workspace's repository.
pub fn quiet_env(command: &mut Command) {
    for name in REMOVED {
        command.env_remove(name);
    }
    command.envs(QUIET).env("PATH", search_path());
}

impl Repo {
    pub fn open(engine: &Engine) -> Result<Self, OpenError> {
        let program = program().ok_or(OpenError::GitMissing)?;
        let folder = engine
            .folder()
            .canonicalize()
            .map_err(|err| OpenError::Unusable(err.to_string()))?;
        let scratch = Scratch::new().map_err(|err| OpenError::Unusable(err.to_string()))?;
        let mut repo = Self {
            program,
            top: folder.clone(),
            git_dir: PathBuf::new(),
            common_dir: PathBuf::new(),
            prefix: String::new(),
            identity: None,
            signing_key: None,
            env: engine.env.clone(),
            hooks: true,
            limit: engine.limits.local,
            scratch,
        };
        // Everything in one launch of Git, a line each.
        let out = repo
            .git()
            .args([
                "rev-parse",
                "--is-inside-work-tree",
                "--show-prefix",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
            ])
            .run()
            .map_err(|err| OpenError::Unusable(err.to_string()))?;
        let said = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = said
            .strip_suffix('\n')
            .unwrap_or(&said)
            .split('\n')
            .collect();
        if lines.first() == Some(&"false") || out.stderr.contains("not a git repository") {
            return Err(OpenError::NotARepository);
        }
        // A folder whose name holds a line break is the one thing this can't read.
        let [_, prefix, top, git_dir, common] = lines[..] else {
            return Err(OpenError::Unusable(out.said()));
        };
        if !out.success() {
            return Err(OpenError::Unusable(out.said()));
        }
        repo.prefix = prefix.to_owned();
        repo.git_dir = git_dir.into();
        // Relative to where Git was run.
        repo.common_dir = folder.join(common);
        let top = PathBuf::from(top);
        // A folder its repository ignores has none of its own, as far as backups go.
        if !repo.prefix.is_empty() {
            let ignored = repo
                .git()
                .args(["check-ignore", "-q", "."])
                .run()
                .is_ok_and(|out| out.success());
            if ignored {
                return Err(OpenError::NotARepository);
            }
        }
        repo.top = top;
        repo.identity = repo.local_identity();
        if let Some(committer) = &engine.committer {
            repo.signing_key = repo.own_signing_key();
            repo.identity = Some(committer.clone());
        }
        Ok(repo)
    }

    /// GPG picks a key by the committer's address unless one is named. So under another name,
    /// the address that would have picked it is named: the one Git would commit as without a
    /// committer of Hibi's. SSH signing always names its key.
    fn own_signing_key(&self) -> Option<String> {
        let config = |key: &str| {
            let out = self.git().args(["config", "--get", key]).run().ok()?;
            let value = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            (out.success() && !value.is_empty()).then_some(value)
        };
        if config("user.signingkey").is_some() || config("gpg.format").as_deref() == Some("ssh") {
            return None;
        }
        let (name, email) = match self.identity.clone() {
            Some(own) => (own.name, own.email),
            None => (config("user.name")?, config("user.email")?),
        };
        Some(format!("{name} <{email}>"))
    }

    /// The repository's own `user.name` and `user.email`, never the global ones.
    fn local_identity(&self) -> Option<Identity> {
        let out = self
            .git()
            .args([
                "config",
                "--show-scope",
                "-z",
                "--get-regexp",
                "^user\\.(name|email)$",
            ])
            .ok()
            .ok()?;
        // `<scope>\0<key>\n<value>\0`, where the last one of a key is in force.
        let mut records = out.split(|&b| b == 0);
        let (mut name, mut email) = (None, None);
        while let (Some(scope), Some(entry)) = (records.next(), records.next()) {
            let entry = String::from_utf8_lossy(entry);
            let Some((key, value)) = entry.split_once('\n') else {
                continue;
            };
            let own = matches!(scope, b"local" | b"worktree") && !value.is_empty();
            let value = own.then(|| value.to_owned());
            match key {
                "user.name" => name = value,
                _ => email = value,
            }
        }
        Some(Identity {
            name: name?,
            email: email?,
        })
    }

    pub fn git(&self) -> Call<'_> {
        let mut command = Git::at(self.program.clone(), &self.top).command();
        quiet_env(&mut command);
        if !self.hooks {
            command.args(["-c", "core.hooksPath=/dev/null"]);
        }
        if let Some(key) = &self.signing_key {
            command.args(["-c", &format!("user.signingkey={key}")]);
        }
        if let Some(identity) = &self.identity {
            command
                .env("GIT_AUTHOR_NAME", &identity.name)
                .env("GIT_AUTHOR_EMAIL", &identity.email)
                .env("GIT_COMMITTER_NAME", &identity.name)
                .env("GIT_COMMITTER_EMAIL", &identity.email);
        }
        command.envs(self.env.iter().map(|(k, v)| (k, v)));
        Call {
            repo: self,
            command,
            input: None,
            limit: self.limit,
            cancel: None,
        }
    }

    /// The commit a name stands for, if there is one.
    pub fn resolve(&self, name: &str) -> Option<String> {
        self.git()
            .args(["rev-parse", "--verify", "-q"])
            .arg(format!("{name}^{{commit}}"))
            .text()
            .ok()
            .filter(|oid| !oid.is_empty())
    }

    pub fn config(&self, key: &str) -> Option<String> {
        self.git().args(["config", "--get", key]).text().ok()
    }

    pub fn config_bool(&self, key: &str) -> bool {
        self.git()
            .args(["config", "--type=bool", "--get", key])
            .text()
            .is_ok_and(|value| value == "true")
    }

    pub fn index(&self) -> PathBuf {
        self.git_dir.join("index")
    }

    /// A private copy of the index, keeping its time, which Git uses to tell whether a file
    /// written in the same instant has changed.
    pub fn copy_index(&self) -> io::Result<PathBuf> {
        let copy = self.scratch.file("index");
        copy_keeping_time(&self.index(), &copy)?;
        Ok(copy)
    }

    /// Makes the index's entries for `paths` match `HEAD`, leaving every other entry alone.
    /// The new index is made aside and swapped in, so a killed run leaves no `index.lock`.
    pub fn publish(&self, paths: &[String]) -> io::Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let index = self.index();
        let lock = self.git_dir.join("index.lock");
        let next = self.git_dir.join("hibi-backup.index");
        for _ in 0..50 {
            let before = fs::read(&index).ok();
            let _ = fs::remove_file(&next);
            copy_keeping_time(&index, &next)?;
            self.reset(&next, paths)?;
            // Learns the files' stamps, so they aren't read again next time.
            let _ = self
                .git()
                .index(&next)
                .args(["update-index", "-q", "--refresh"])
                .run()?;
            // Git's own lock protocol: whoever makes `index.lock` may replace the index.
            match fs::hard_link(&next, &lock) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
                // A disk without hard links: take the lock first, then fill it.
                Err(_) => {
                    let mut file = fs::File::options()
                        .write(true)
                        .create_new(true)
                        .open(&lock)?;
                    io::Write::write_all(&mut file, &fs::read(&next)?)?;
                }
            }
            if fs::read(&index).ok() != before {
                fs::remove_file(&lock)?;
                continue;
            }
            fs::rename(&lock, &index)?;
            let _ = fs::remove_file(&next);
            return Ok(());
        }
        let _ = fs::remove_file(&next);
        Err(io::Error::other("The index stayed locked."))
    }

    /// Puts `paths` in `index` back to what `HEAD` has, or takes them out of it.
    pub fn reset(&self, index: &Path, paths: &[String]) -> io::Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.git()
            .index(index)
            .args([
                "--literal-pathspecs",
                "reset",
                "-q",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ])
            .input(nul(paths))
            .ok()
            .map(drop)
    }
}

fn copy_keeping_time(from: &Path, to: &Path) -> io::Result<()> {
    let time = match fs::metadata(from) {
        Ok(meta) => meta.modified()?,
        // A new repository has no index yet, and Git makes one.
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    // Not `fs::copy`, which clones the file on macOS and so tells whoever watches the repository
    // that its index changed.
    fs::write(to, fs::read(from)?)?;
    fs::File::options().write(true).open(to)?.set_modified(time)
}

/// Paths as Git reads them with `-z`.
pub fn nul(paths: &[String]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for path in paths {
        bytes.extend_from_slice(path.as_bytes());
        bytes.push(0);
    }
    bytes
}

/// Fields of Git's `-z` output.
pub fn fields(bytes: &[u8]) -> impl Iterator<Item = String> {
    bytes
        .split(|&b| b == 0)
        .filter(|field| !field.is_empty())
        .map(|field| String::from_utf8_lossy(field).into_owned())
}

/// One Git command.
pub struct Call<'a> {
    repo: &'a Repo,
    command: Command,
    input: Option<Vec<u8>>,
    limit: Duration,
    cancel: Option<&'a Cancel>,
}

impl<'a> Call<'a> {
    pub fn args<S: AsRef<OsStr>>(mut self, args: impl IntoIterator<Item = S>) -> Self {
        self.command.args(args);
        self
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.command.arg(arg);
        self
    }

    pub fn index(mut self, index: &Path) -> Self {
        self.command.env("GIT_INDEX_FILE", index);
        self
    }

    pub fn env(mut self, key: &str, value: impl AsRef<OsStr>) -> Self {
        self.command.env(key, value);
        self
    }

    pub fn input(mut self, input: Vec<u8>) -> Self {
        self.input = Some(input);
        self
    }

    pub fn limit(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self
    }

    pub fn cancel(mut self, cancel: &'a Cancel) -> Self {
        self.cancel = Some(cancel);
        self
    }

    pub fn run(self) -> io::Result<Output> {
        process::run(
            self.command,
            self.input.as_deref(),
            self.limit,
            self.cancel,
            &self.repo.scratch,
        )
    }

    /// The output, or what Git said when it failed.
    pub fn ok(self) -> io::Result<Vec<u8>> {
        let out = self.run()?;
        if out.success() {
            Ok(out.stdout)
        } else if out.timed_out() {
            Err(io::ErrorKind::TimedOut.into())
        } else {
            Err(io::Error::other(out.said()))
        }
    }

    pub fn text(self) -> io::Result<String> {
        Ok(String::from_utf8_lossy(&self.ok()?).trim().to_owned())
    }
}
