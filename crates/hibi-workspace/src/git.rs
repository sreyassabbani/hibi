//! Read-only Git access for workspaces and files. Nothing is written to the repository: no
//! locks, no index updates, and repository configuration cannot start external programs.

use std::io::{self, BufRead, BufReader, Read, Write};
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

    /// Git for `root`, which need not be a repository yet.
    pub(crate) fn at(program: PathBuf, root: &Path) -> Self {
        Self {
            program,
            root: root.to_owned(),
        }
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
    Ok(file_history_with_base(path, limit)?.map(|(history, _)| history))
}

/// Like [`file_history`], but also returns the commit just past `limit`. It is `Some` only when
/// the limit cut the list, and is what the oldest listed commit changed from.
pub fn file_history_with_base(
    path: &Path,
    limit: usize,
) -> io::Result<Option<(FileHistory, Option<Commit>)>> {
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
        let history = FileHistory {
            root: toplevel,
            current_path,
            commits: Vec::new(),
        };
        return Ok(Some((history, None)));
    }
    let repo_git = Git {
        program: git.program,
        root: toplevel.clone(),
    };
    let max_count = format!("-n{}", limit.saturating_add(1));
    let out = repo_git.output(&[
        "log",
        "--follow",
        "--name-status",
        // Merges name no path, so they are never listed and must not count toward the limit.
        "--no-merges",
        &max_count,
        "--format=%x1e%H%x1f%h%x1f%ct%x1f%an%x1f%s%x1f",
        "-z",
        "--",
        &current_path,
    ])?;
    let mut commits = parse_log(&out);
    let base = (commits.len() > limit).then(|| commits.swap_remove(limit));
    let history = FileHistory {
        root: toplevel,
        current_path,
        commits,
    };
    Ok(Some((history, base)))
}

const UNREADABLE: &str = "Couldn’t read this revision from Git.";

fn invalid_hash() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "Invalid commit hash.")
}

fn too_large() -> io::Error {
    io::Error::other("This copy is larger than 2 MiB.")
}

fn plain_text(bytes: Vec<u8>) -> io::Result<String> {
    if bytes.contains(&0) {
        return Err(io::Error::other("This revision isn’t plain text."));
    }
    String::from_utf8(bytes).map_err(|_| io::Error::other("This revision isn’t valid UTF-8."))
}

fn installed(root: &Path) -> io::Result<Git> {
    let Some(program) = crate::tools::find("git", None, None, None).map(|t| t.path) else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Git isn’t installed.",
        ));
    };
    Ok(Git {
        program,
        root: root.to_owned(),
    })
}

/// Reads the UTF-8 contents of `path` at commit `hash`, capped at `max_bytes`.
pub fn show_file_at(root: &Path, hash: &str, path: &str, max_bytes: u64) -> io::Result<String> {
    if !is_hex(hash) {
        return Err(invalid_hash());
    }
    let git = installed(root)?;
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
            UNREADABLE.to_owned()
        } else {
            why.to_owned()
        };
        return Err(io::Error::other(message));
    }
    if bytes.len() as u64 > max_bytes {
        return Err(too_large());
    }
    plain_text(bytes)
}

/// Reads many versions, each a `(hash, path)` pair, with one `git cat-file`. Results are in the
/// order of `files`, and one bad file never fails the others. A version over `max_each` bytes is
/// skipped. The texts returned add up to at most `max_total` bytes: the first file whose size no
/// longer fits, and every later one Git would have been asked for, fail with
/// [`io::ErrorKind::WouldBlock`]. They weren't read, and [`show_file_at`] can still read them.
///
/// The call itself fails only when Git can't be run or answers nothing.
pub fn read_files_at(
    root: &Path,
    files: &[(&str, &str)],
    max_each: u64,
    max_total: u64,
) -> io::Result<Vec<io::Result<String>>> {
    let mut results = Vec::with_capacity(files.len());
    // The index and request line of each file Git is asked for.
    let mut asked = Vec::new();
    for (index, &(hash, path)) in files.iter().enumerate() {
        results.push(if !is_hex(hash) {
            Err(invalid_hash())
        } else if path.contains(['\n', '\r', '\0']) {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid file path.",
            ))
        } else {
            asked.push((index, format!("{hash}:{path}\n")));
            Err(io::Error::new(io::ErrorKind::UnexpectedEof, UNREADABLE))
        });
    }
    if asked.is_empty() {
        return Ok(results);
    }

    let mut child = installed(root)?
        .command()
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other("Couldn’t read Git output."));
    };
    let input: String = asked.iter().map(|(_, line)| line.as_str()).collect();
    // Git answers while it is still being asked, so writing here could fill both pipes.
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let answered = read_answers(
        &mut BufReader::new(stdout),
        &asked,
        max_each,
        max_total,
        &mut results,
    );
    // Git may still be writing files that nothing will read.
    let _ = child.kill();
    let _ = child.wait();
    let _ = writer.join();
    if answered == 0 {
        return Err(io::Error::other(UNREADABLE));
    }
    Ok(results)
}

/// Fills `results` from `git cat-file --batch` output and returns how many files were settled.
/// It stops early, leaving the rest as they were, if the output ends or makes no sense.
fn read_answers(
    out: &mut impl BufRead,
    asked: &[(usize, String)],
    max_each: u64,
    max_total: u64,
    results: &mut [io::Result<String>],
) -> usize {
    let mut total = 0u64;
    for (done, (index, line)) in asked.iter().enumerate() {
        // The longest header is a `missing` one, which repeats the request.
        let Some(header) = read_header(out, line.len() as u64 + 128) else {
            return done;
        };
        let size = match header {
            Header::Missing => {
                results[*index] = Err(io::Error::new(io::ErrorKind::NotFound, UNREADABLE));
                continue;
            }
            Header::Object { blob, size } => {
                if !blob || size > max_each {
                    if !skip(out, size) {
                        return done;
                    }
                    results[*index] = Err(if blob {
                        too_large()
                    } else {
                        io::Error::other("This revision isn’t a file.")
                    });
                    continue;
                }
                size
            }
        };
        if size > max_total - total {
            for (index, _) in &asked[done..] {
                results[*index] = Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Not read: these versions are too large to load at once.",
                ));
            }
            return asked.len();
        }
        let mut bytes = Vec::new();
        let read = out.by_ref().take(size).read_to_end(&mut bytes);
        if read.is_err() || bytes.len() as u64 != size || !skip(out, 0) {
            return done;
        }
        results[*index] = plain_text(bytes);
        if results[*index].is_ok() {
            total += size;
        }
    }
    asked.len()
}

enum Header {
    Missing,
    Object { blob: bool, size: u64 },
}

/// One `<hash> <type> <size>` or `<request> missing` line.
fn read_header(out: &mut impl BufRead, max: u64) -> Option<Header> {
    let mut line = Vec::new();
    out.by_ref().take(max).read_until(b'\n', &mut line).ok()?;
    let line = line.strip_suffix(b"\n")?;
    if line.ends_with(b" missing") || line.ends_with(b" ambiguous") {
        return Some(Header::Missing);
    }
    let mut fields = std::str::from_utf8(line).ok()?.split(' ');
    let (hash, kind, size) = (fields.next()?, fields.next()?, fields.next()?);
    if !is_hex(hash) || fields.next().is_some() {
        return None;
    }
    Some(Header::Object {
        blob: kind == "blob",
        size: size.parse().ok()?,
    })
}

/// Discards `size` bytes of an object's body and the newline after it. False if the output ends
/// first.
fn skip(out: &mut impl BufRead, size: u64) -> bool {
    let want = size.saturating_add(1);
    io::copy(&mut out.by_ref().take(want), &mut io::sink()).is_ok_and(|read| read == want)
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

    fn commit(root: &Path, rel: &str, bytes: &[u8], message: &str) {
        std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
        std::fs::write(root.join(rel), bytes).unwrap();
        run_git(root, &["add", rel]);
        run_git(root, &["commit", "-q", "-m", message]);
    }

    fn head(root: &Path) -> String {
        Git::open_any(root)
            .unwrap()
            .text(&["rev-parse", "HEAD"])
            .unwrap()
    }

    fn error(result: &io::Result<String>) -> (io::ErrorKind, String) {
        let error = result.as_ref().unwrap_err();
        (error.kind(), error.to_string())
    }

    #[test]
    fn batch_reads_versions_in_order_across_renames() {
        let dir = TempDir::new();
        let root = dir.path();
        run_git(root, &["init", "-q"]);
        commit(root, "old name.md", "one é 🌿\n".as_bytes(), "first");
        run_git(root, &["mv", "old name.md", "new missing name.md"]);
        run_git(root, &["commit", "-q", "-m", "rename"]);
        commit(root, "new missing name.md", b"two", "second");
        commit(root, "new missing name.md", b"", "emptied");

        let history = file_history(&root.join("new missing name.md"), 10)
            .unwrap()
            .unwrap();
        let files: Vec<(&str, &str)> = history
            .commits
            .iter()
            .map(|c| (c.hash.as_str(), c.path.as_str()))
            .collect();
        let texts: Vec<String> = read_files_at(&history.root, &files, 1024, 1024)
            .unwrap()
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(texts, ["", "two", "one é 🌿\n", "one é 🌿\n"]);
        assert!(read_files_at(&history.root, &[], 1, 1).unwrap().is_empty());
    }

    #[test]
    fn batch_fails_bad_files_one_at_a_time() {
        let dir = TempDir::new();
        let root = dir.path();
        run_git(root, &["init", "-q"]);
        commit(root, "sub/a.md", b"good\n", "good");
        let good = head(root);
        commit(root, "big.md", &[b'x'; 200_000], "big");
        commit(root, "latin.md", b"caf\xe9\n", "latin");
        commit(root, "nul.md", b"a\0b\n", "nul");
        let tip = head(root);
        let (tip, good) = (tip.as_str(), good.as_str());

        let files = [
            (tip, "sub/a.md"),
            ("HEAD", "sub/a.md"),
            (tip, "sub/a.md\nHEAD:sub/a.md"),
            (tip, "sub/a.md\r"),
            (tip, "no such missing.md"),
            (good, "big.md"),
            ("0123456789012345678901234567890123456789", "sub/a.md"),
            (tip, "sub"),
            (tip, "big.md"),
            (tip, "latin.md"),
            (tip, "nul.md"),
            (good, "sub/a.md"),
        ];
        let got = read_files_at(root, &files, 1024, 1024).unwrap();
        assert_eq!(got.len(), files.len());
        assert_eq!(got[0].as_ref().unwrap(), "good\n");
        for i in [1, 2, 3] {
            assert_eq!(error(&got[i]).0, io::ErrorKind::InvalidInput);
        }
        for i in [4, 5, 6] {
            assert_eq!(error(&got[i]).0, io::ErrorKind::NotFound);
        }
        assert_eq!(error(&got[7]).1, "This revision isn’t a file.");
        assert_eq!(error(&got[8]).1, "This copy is larger than 2 MiB.");
        assert_eq!(error(&got[9]).1, "This revision isn’t valid UTF-8.");
        assert_eq!(error(&got[10]).1, "This revision isn’t plain text.");
        assert_eq!(got[11].as_ref().unwrap(), "good\n");
    }

    #[test]
    fn batch_stops_reading_past_the_total() {
        let dir = TempDir::new();
        let root = dir.path();
        run_git(root, &["init", "-q"]);
        commit(root, "four.md", b"four", "four");
        commit(root, "big.md", &[b'x'; 100], "big");
        commit(root, "bad.md", &[0; 2], "bad");
        commit(root, "one.md", b"1", "one");
        let tip = head(root);
        let tip = tip.as_str();

        let files = [
            (tip, "four.md"),
            // Neither of these is kept, so neither counts.
            (tip, "big.md"),
            (tip, "bad.md"),
            (tip, "four.md"),
            (tip, "four.md"),
            (tip, "one.md"),
            ("nope", "one.md"),
        ];
        let got = read_files_at(root, &files, 10, 8).unwrap();
        assert_eq!(got[0].as_ref().unwrap(), "four");
        assert_eq!(error(&got[1]).1, "This copy is larger than 2 MiB.");
        assert_eq!(got[3].as_ref().unwrap(), "four");
        for i in [4, 5] {
            assert_eq!(error(&got[i]).0, io::ErrorKind::WouldBlock);
        }
        assert_eq!(error(&got[6]).0, io::ErrorKind::InvalidInput);
    }

    #[test]
    fn batch_survives_an_early_exit() {
        let dir = TempDir::new();
        let outside = read_files_at(dir.path(), &[("abcd", "a.md")], 10, 10);
        assert!(outside.is_err());

        let asked: Vec<(usize, String)> = (0..3).map(|i| (i, "abcd:a.md\n".to_owned())).collect();
        for tail in [
            "",
            "abcd blob",
            "abcd blob 9\nshort",
            "abcd blob 2\nok",
            "abcd blob 99999\nshort",
            "abcd tree 9\nshort",
            "what is this\n",
        ] {
            let out = format!("abcd blob 2\nhi\n{tail}");
            let mut results: Vec<io::Result<String>> = (0..3)
                .map(|_| Err(io::ErrorKind::UnexpectedEof.into()))
                .collect();
            let settled = read_answers(&mut out.as_bytes(), &asked, 100, 100, &mut results);
            assert_eq!(settled, 1, "{tail:?}");
            assert_eq!(results[0].as_ref().unwrap(), "hi");
            for result in &results[1..] {
                assert_eq!(error(result).0, io::ErrorKind::UnexpectedEof, "{tail:?}");
            }
        }
    }

    #[test]
    fn batch_reads_several_hundred_versions() {
        let dir = TempDir::new();
        let root = dir.path();
        run_git(root, &["init", "-q", "-b", "main"]);
        // One process for the whole history, so the test stays quick.
        let body = "a line of a long enough note\n".repeat(150);
        let mut stream = String::new();
        for i in 0..400 {
            let text = format!("version {i}\n{body}");
            stream.push_str(&format!(
                "commit refs/heads/main\ncommitter T <t@example.invalid> {} +0000\n\
                 data 1\nc\nM 100644 inline a.md\ndata {}\n{text}\n",
                1_700_000_000 + i,
                text.len(),
            ));
        }
        let mut import = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["fast-import", "--quiet"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        import
            .stdin
            .take()
            .unwrap()
            .write_all(stream.as_bytes())
            .unwrap();
        assert!(import.wait().unwrap().success());
        std::fs::write(root.join("a.md"), "now\n").unwrap();

        let history = file_history(&root.join("a.md"), 1000).unwrap().unwrap();
        assert_eq!(history.commits.len(), 400);
        let files: Vec<(&str, &str)> = history
            .commits
            .iter()
            .map(|c| (c.hash.as_str(), c.path.as_str()))
            .collect();
        let started = std::time::Instant::now();
        let got = read_files_at(&history.root, &files, 1 << 21, 1 << 26).unwrap();
        eprintln!("read {} versions in {:?}", got.len(), started.elapsed());
        for (i, text) in got.iter().enumerate() {
            let want = format!("version {}\n{body}", 399 - i);
            assert_eq!(text.as_ref().unwrap(), &want);
        }

        // Far more than either pipe holds, in both directions.
        let many = files.repeat(10);
        let got = read_files_at(&history.root, &many, 1 << 21, 1 << 26).unwrap();
        assert!(got.iter().all(Result::is_ok));
        // Stopping early must not wait on a full pipe either.
        let got = read_files_at(&history.root, &many, 1 << 21, 10_000).unwrap();
        assert!(got[0].is_ok());
        assert_eq!(error(&got[3999]).0, io::ErrorKind::WouldBlock);
    }

    #[test]
    fn a_cut_list_comes_with_the_base_of_its_oldest_commit() {
        let dir = TempDir::new();
        let root = dir.path();
        run_git(root, &["init", "-q", "-b", "main"]);
        commit(root, "a.md", b"base\n", "c0");
        run_git(root, &["checkout", "-q", "-b", "side"]);
        commit(root, "a.md", b"side\n", "c1");
        run_git(root, &["checkout", "-q", "main"]);
        commit(root, "a.md", b"main\n", "c2");
        // A conflicted merge changes the file but is never listed, so it can't use up a place.
        let merge = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
            .args(["merge", "-q", "side"])
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(!merge.success());
        commit(root, "a.md", b"merged\n", "merge");
        commit(root, "a.md", b"last\n", "c3");

        let path = root.join("a.md");
        let all = file_history(&path, 10).unwrap().unwrap().commits;
        assert_eq!(all.len(), 4);
        for limit in 0..6 {
            let (history, base) = file_history_with_base(&path, limit).unwrap().unwrap();
            assert_eq!(history.commits, all[..limit.min(4)]);
            assert_eq!(base.as_ref(), all.get(limit));
        }
    }
}
