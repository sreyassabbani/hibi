//! Read-only Git access for workspaces and files. Nothing is written to the repository: no
//! locks, no index updates, and repository configuration cannot start external programs.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// One committed revision of a file, newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short_hash: String,
    pub time_ms: u64,
    pub author: String,
    pub subject: String,
    /// Repo-relative path the file had at this commit (may differ after a rename).
    pub path: String,
    pub deleted: bool,
}

/// The Git history of one file, relative to its repository root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHistory {
    pub root: PathBuf,
    pub current_path: String,
    pub commits: Vec<Commit>,
}

pub(crate) struct Git {
    program: PathBuf,
    root: PathBuf,
}

impl Git {
    /// The repository `root` is in, unless it ignores the folder.
    pub(crate) fn open(root: &Path) -> Option<Self> {
        let git = Self::open_any(root)?;
        let nested = !git.text(&["rev-parse", "--show-prefix"]).ok()?.is_empty();
        let ignored = nested
            && git
                .command()
                .args(["check-ignore", "-q"])
                .arg(root)
                .status()
                .is_ok_and(|status| status.success());
        (!ignored).then_some(git)
    }

    /// The repository `dir` is in, including nested or ignored folders.
    pub(crate) fn open_any(dir: &Path) -> Option<Self> {
        let program = crate::tools::find("git", None, None, None)?.path;
        let git = Self {
            program,
            root: dir.to_owned(),
        };
        (git.text(&["rev-parse", "--is-inside-work-tree"]).ok()? == "true").then_some(git)
    }

    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .arg("--no-pager")
            .arg("-C")
            .arg(&self.root)
            // A repository's configuration must not start programs here.
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.quotepath=false",
                "-c",
                "i18n.logOutputEncoding=UTF-8",
            ])
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_COMMON_DIR")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    pub(crate) fn output(&self, args: &[&str]) -> io::Result<Vec<u8>> {
        self.output_with_env(None, args)
    }

    pub(crate) fn output_with_env(
        &self,
        index_file: Option<&Path>,
        args: &[&str],
    ) -> io::Result<Vec<u8>> {
        let mut command = self.command();
        if let Some(index) = index_file {
            command.env("GIT_INDEX_FILE", index);
        }
        let output = command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()?;
        if !output.status.success() {
            let why = String::from_utf8_lossy(&output.stderr);
            return Err(io::Error::other(why.trim().to_owned()));
        }
        Ok(output.stdout)
    }

    pub(crate) fn text(&self, args: &[&str]) -> io::Result<String> {
        Ok(String::from_utf8_lossy(&self.output(args)?)
            .trim()
            .to_owned())
    }
}

/// Fast check before spawning a background Git process: true if any ancestor contains a `.git`
/// file (worktree/submodule) or a `.git/HEAD` file (repository directory).
pub fn might_have_repo(path: &Path) -> bool {
    let start = if path.is_dir() {
        Some(path)
    } else {
        path.parent()
    };
    start.is_some_and(|dir| {
        dir.ancestors().any(|ancestor| {
            let dot_git = ancestor.join(".git");
            dot_git.is_file() || dot_git.join("HEAD").is_file()
        })
    })
}

fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn has_head(git: &Git) -> bool {
    git.command()
        .args(["rev-parse", "--verify", "-q", "HEAD"])
        .status()
        .is_ok_and(|status| status.success())
}

/// Parses `git log --follow --name-status --format=%x1e%H%x1f%h%x1f%ct%x1f%an%x1f%s%x1f -z`.
fn parse_log(bytes: &[u8]) -> Vec<Commit> {
    let mut commits = Vec::new();
    for record in bytes.split(|&b| b == 0x1e).skip(1) {
        let mut fields = record.splitn(6, |&b| b == 0x1f);
        let (Some(hash), Some(short), Some(ct), Some(author), Some(subject), Some(rest)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        let Ok(hash) = std::str::from_utf8(hash) else {
            continue;
        };
        if !is_hex(hash) {
            continue;
        }
        let short_hash = String::from_utf8_lossy(short).into_owned();
        let time_ms = std::str::from_utf8(ct)
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
            .saturating_mul(1000);
        let author = String::from_utf8_lossy(author).into_owned();
        let subject = String::from_utf8_lossy(subject).into_owned();

        // Between the format's trailing NUL and `--name-status`, Git emits a newline.
        let mut tokens = rest.split(|&b| b == 0).skip_while(|t| t.is_empty());
        let Some(status) = tokens.next() else {
            continue;
        };
        let status = std::str::from_utf8(status)
            .unwrap_or("")
            .trim_start_matches(['\n', '\r']);
        let (deleted, path_bytes) = if status.starts_with(['R', 'C']) {
            let _old = tokens.next();
            (false, tokens.next())
        } else {
            (status.starts_with('D'), tokens.next())
        };
        let Some(Ok(path)) = path_bytes.map(std::str::from_utf8) else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        commits.push(Commit {
            hash: hash.to_owned(),
            short_hash,
            time_ms,
            author,
            subject,
            path: path.to_owned(),
            deleted,
        });
    }
    commits
}

/// Lists up to `limit` commits touching `path`, following renames. Returns `Ok(None)` when
/// `git` is unavailable or `path` is not inside a Git work tree.
pub fn file_history(path: &Path, limit: usize) -> io::Result<Option<FileHistory>> {
    let canonical = path.canonicalize()?;
    let Some(parent) = canonical.parent() else {
        return Ok(None);
    };
    let Some(git) = Git::open_any(parent) else {
        return Ok(None);
    };
    let toplevel = PathBuf::from(git.text(&["rev-parse", "--show-toplevel"])?).canonicalize()?;
    let Ok(rel) = canonical.strip_prefix(&toplevel) else {
        return Ok(None);
    };
    let Some(current_path) = rel.to_str().map(str::to_owned) else {
        return Ok(None);
    };
    if !has_head(&git) {
        return Ok(Some(FileHistory {
            root: toplevel,
            current_path,
            commits: Vec::new(),
        }));
    }
    let repo_git = Git {
        program: git.program,
        root: toplevel.clone(),
    };
    let max_count = format!("-n{limit}");
    let out = repo_git.output(&[
        "log",
        "--follow",
        "--name-status",
        &max_count,
        "--format=%x1e%H%x1f%h%x1f%ct%x1f%an%x1f%s%x1f",
        "-z",
        "--",
        &current_path,
    ])?;
    Ok(Some(FileHistory {
        root: toplevel,
        current_path,
        commits: parse_log(&out),
    }))
}

/// Reads the UTF-8 contents of `path` at commit `hash`, capped at `max_bytes`.
pub fn show_file_at(root: &Path, hash: &str, path: &str, max_bytes: u64) -> io::Result<String> {
    if !is_hex(hash) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid commit hash.",
        ));
    }
    let Some(program) = crate::tools::find("git", None, None, None).map(|t| t.path) else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Git isn’t installed.",
        ));
    };
    let git = Git {
        program,
        root: root.to_owned(),
    };
    let spec = format!("{hash}:{path}");
    let mut child = git
        .command()
        .args(["show", &spec])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut bytes = Vec::new();
    let read_result = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("Couldn’t read Git output."))?
        .take(max_bytes + 1)
        .read_to_end(&mut bytes);
    let mut stderr = String::new();
    if let Some(err) = child.stderr.take() {
        let _ = err.take(4096).read_to_string(&mut stderr);
    }
    let status = child.wait()?;
    read_result?;
    if !status.success() {
        let why = stderr.trim();
        let message = if why.is_empty() {
            "Couldn’t read this revision from Git.".to_owned()
        } else {
            why.to_owned()
        };
        return Err(io::Error::other(message));
    }
    if bytes.len() as u64 > max_bytes {
        return Err(io::Error::other("This copy is larger than 2 MiB."));
    }
    if bytes.contains(&0) {
        return Err(io::Error::other("This revision isn’t plain text."));
    }
    String::from_utf8(bytes).map_err(|_| io::Error::other("This revision isn’t valid UTF-8."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn run_git(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "-c",
                "user.name=Test Author",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn reads_history_across_renames_and_reads_old_blobs() {
        let dir = TempDir::new();
        let root = dir.path();
        assert!(!might_have_repo(&root.join("note.md")));
        dir.write("note.md", "plain\n");
        assert!(file_history(&root.join("note.md"), 10).unwrap().is_none());

        run_git(root, &["init", "-q"]);
        assert!(might_have_repo(&root.join("note.md")));
        // Empty repository with no commits yet.
        let empty = file_history(&root.join("note.md"), 10).unwrap().unwrap();
        assert!(empty.commits.is_empty());

        dir.write("old name.md", "first line\n");
        run_git(root, &["add", "old name.md"]);
        run_git(root, &["commit", "-q", "-m", "initial commit"]);

        dir.write("old name.md", "first line\nsecond line\n");
        run_git(root, &["add", "old name.md"]);
        run_git(root, &["commit", "-q", "-m", "second edit"]);

        std::fs::create_dir_all(root.join("notes")).unwrap();
        run_git(root, &["mv", "old name.md", "notes/new name.md"]);
        run_git(root, &["commit", "-q", "-m", "rename note"]);

        dir.write("notes/new name.md", "first line\nsecond line\nthird line\n");
        run_git(root, &["add", "notes/new name.md"]);
        run_git(root, &["commit", "-q", "-m", "third edit"]);

        let history = file_history(&root.join("notes/new name.md"), 10)
            .unwrap()
            .unwrap();
        assert_eq!(history.current_path, "notes/new name.md");
        assert_eq!(history.commits.len(), 4);
        assert_eq!(history.commits[0].subject, "third edit");
        assert_eq!(history.commits[0].author, "Test Author");
        assert_eq!(history.commits[0].path, "notes/new name.md");
        assert_eq!(history.commits[1].subject, "rename note");
        assert_eq!(history.commits[1].path, "notes/new name.md");
        assert_eq!(history.commits[2].subject, "second edit");
        assert_eq!(history.commits[2].path, "old name.md");
        assert_eq!(history.commits[3].subject, "initial commit");
        assert_eq!(history.commits[3].path, "old name.md");

        let oldest = show_file_at(
            &history.root,
            &history.commits[3].hash,
            &history.commits[3].path,
            1024,
        )
        .unwrap();
        assert_eq!(oldest, "first line\n");

        let too_small = show_file_at(
            &history.root,
            &history.commits[0].hash,
            &history.commits[0].path,
            4,
        );
        assert!(too_small.is_err());

        assert!(show_file_at(&history.root, "not-a-hash", "notes/new name.md", 1024).is_err());
    }

    #[test]
    fn honors_limit_and_reports_untracked_as_empty() {
        let dir = TempDir::new();
        let root = dir.path();
        run_git(root, &["init", "-q"]);
        for i in 0..3 {
            dir.write("a.md", &format!("v{i}\n"));
            run_git(root, &["add", "a.md"]);
            run_git(root, &["commit", "-q", "-m", &format!("c{i}")]);
        }
        dir.write("untracked.md", "hi\n");
        let limited = file_history(&root.join("a.md"), 2).unwrap().unwrap();
        assert_eq!(limited.commits.len(), 2);
        assert_eq!(limited.commits[0].subject, "c2");
        assert_eq!(limited.commits[1].subject, "c1");

        let untracked = file_history(&root.join("untracked.md"), 10)
            .unwrap()
            .unwrap();
        assert!(untracked.commits.is_empty());
    }
}
