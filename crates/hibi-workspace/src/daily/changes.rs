//! Which notes were created, modified and deleted on a day, read from Git or, outside a
//! repository, from file times. Nothing is remembered between runs that the folder can't say
//! again, and the repository is only read: no locks, no index writes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Change, Date, Layout, Lists, Zoned, blocks, entry_target, lists, names};

/// What only the running app sees outside a repository: files that are gone leave no time
/// behind, and saving a file by replacing it can make it look new.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// The folder it is about.
    pub root: Option<PathBuf>,
    /// Notes deleted today.
    pub deleted: BTreeSet<String>,
    /// Notes seen as created today, whose deletion therefore changes nothing.
    pub born: BTreeSet<String>,
    /// Notes seen from before today, which can't have been created today.
    pub old: BTreeSet<String>,
}

pub struct Request {
    pub root: PathBuf,
    pub now: Zoned,
    /// Also look at the latest earlier day that has lists.
    pub past: bool,
    pub memory: Memory,
}

/// A daily note and what its lists should hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    /// The note, from the workspace root.
    pub path: String,
    pub lists: Lists,
}

pub struct Report {
    pub date: Date,
    pub today: Day,
    /// What Git says the latest earlier day with lists should hold at least.
    pub past: Option<Day>,
    pub memory: Memory,
}

fn midnight(date: Date, like: &Zoned) -> io::Result<Zoned> {
    date.to_zoned(like.time_zone().clone())
        .map_err(io::Error::other)
}

struct Git {
    program: PathBuf,
    root: PathBuf,
}

/// A throwaway copy of a repository's index. Comparing with the working tree refreshes the
/// index it uses, which must not be the repository's own.
struct Index(PathBuf);

impl Index {
    fn copy(from: &Path) -> io::Result<Self> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let index = Self(std::env::temp_dir().join(format!(
            "hibi-index-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        )));
        match fs::metadata(from).and_then(|meta| meta.modified()) {
            Ok(modified) => {
                fs::copy(from, &index.0)?;
                // Git compares file times with the index's to tell what may have changed.
                fs::File::options()
                    .write(true)
                    .open(&index.0)?
                    .set_modified(modified)?;
            }
            // Nothing was ever added.
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        Ok(index)
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl Git {
    /// The repository `root` is in, unless it ignores the folder.
    fn open(root: &Path) -> Option<Self> {
        let program = crate::tools::find("git", None, None, None)?.path;
        let git = Self {
            program,
            root: root.to_owned(),
        };
        if git.text(&["rev-parse", "--is-inside-work-tree"]).ok()? != "true" {
            return None;
        }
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

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .arg("-C")
            .arg(&self.root)
            // A repository's configuration must not start programs here.
            .args(["-c", "core.fsmonitor=false"])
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

    fn output(&self, args: &[&str]) -> io::Result<Vec<u8>> {
        self.output_with(None, args)
    }

    fn output_with(&self, index: Option<&Index>, args: &[&str]) -> io::Result<Vec<u8>> {
        let mut command = self.command();
        if let Some(index) = index {
            command.env("GIT_INDEX_FILE", &index.0);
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

    fn text(&self, args: &[&str]) -> io::Result<String> {
        Ok(String::from_utf8_lossy(&self.output(args)?)
            .trim()
            .to_owned())
    }

    /// The last commit before `when`, or the empty tree.
    fn before(&self, when: &Zoned) -> io::Result<String> {
        let second = when.timestamp().as_second() - 1;
        let head = self
            .command()
            .args(["rev-parse", "--verify", "-q", "HEAD"])
            .status()?;
        if head.success() {
            let until = format!("--before=@{second} +0000");
            let commit = self.text(&["rev-list", "-1", &until, "HEAD"])?;
            if !commit.is_empty() {
                return Ok(commit);
            }
        }
        // Reading an empty object names the empty tree without writing it.
        self.text(&["hash-object", "-t", "tree", "--stdin"])
    }

    /// The notes that differ from `base` in the working tree, or in the commit `end`.
    fn changed(&self, base: &str, end: Option<&str>) -> io::Result<BTreeMap<String, Change>> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--ignore-submodules=all",
            "--name-status",
            "--relative",
            "-z",
            base,
        ];
        args.extend(end);
        args.push("--");
        let index = match end {
            None => {
                let path = self.text(&["rev-parse", "--git-path", "index"])?;
                Some(Index::copy(&self.root.join(path))?)
            }
            Some(_) => None,
        };
        let output = self.output_with(index.as_ref(), &args)?;
        let mut changes = BTreeMap::new();
        let mut fields = output.split(|&b| b == 0).filter(|field| !field.is_empty());
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            let Ok(path) = std::str::from_utf8(path) else {
                continue;
            };
            let change = match status.first() {
                Some(b'A') => Change::Created,
                Some(b'D') => Change::Deleted,
                _ => Change::Modified,
            };
            changes.insert(path.to_owned(), change);
        }
        Ok(changes)
    }

    fn untracked(&self) -> io::Result<Vec<String>> {
        let output = self.output(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        Ok(output
            .split(|&b| b == 0)
            .filter(|path| !path.is_empty())
            .filter_map(|path| String::from_utf8(path.to_vec()).ok())
            .collect())
    }

    fn since(&self, midnight: &Zoned) -> io::Result<BTreeMap<String, Change>> {
        let base = self.before(midnight)?;
        let mut changes = self.changed(&base, None)?;
        for path in self.untracked()? {
            changes
                .entry(path)
                // Removed from the index, yet still there.
                .and_modify(|change| *change = Change::Modified)
                .or_insert(Change::Created);
        }
        Ok(changes)
    }
}

/// Today's changes going by creation and modification times.
fn by_time(
    root: &Path,
    notes: &[String],
    today: &str,
    midnight: &Zoned,
    memory: &mut Memory,
) -> BTreeMap<String, Change> {
    let since = std::time::SystemTime::from(midnight.timestamp());
    let mut changes = BTreeMap::new();
    for path in notes {
        let Ok(meta) = fs::metadata(root.join(path)) else {
            continue;
        };
        let new = |time: io::Result<std::time::SystemTime>| time.is_ok_and(|time| time >= since);
        if !new(meta.created()) {
            memory.old.insert(path.clone());
        }
        if new(meta.created()) && !memory.old.contains(path) {
            memory.born.insert(path.clone());
            changes.insert(path.clone(), Change::Created);
        } else if new(meta.modified()) {
            changes.insert(path.clone(), Change::Modified);
        }
    }
    // What today's note already says was deleted still was, after a restart.
    if let Ok(text) = fs::read_to_string(root.join(today)) {
        for block in blocks(&text) {
            if block.kind != Change::Deleted || block.close.is_none() {
                continue;
            }
            for target in text[block.body].lines().filter_map(entry_target) {
                if !notes
                    .iter()
                    .any(|note| names(target, note.strip_suffix(".md").unwrap_or(note)))
                {
                    memory.deleted.insert(format!("{target}.md"));
                }
            }
        }
    }
    for path in &memory.deleted {
        if !root.join(path).exists() && !memory.born.contains(path) {
            changes.insert(path.clone(), Change::Deleted);
        }
    }
    changes
}

/// Reads what changed. Runs off the UI thread.
pub fn collect(request: Request) -> io::Result<Report> {
    let Request {
        root,
        now,
        past,
        mut memory,
    } = request;
    let notes: Vec<String> = crate::scan(&root, false)?
        .into_iter()
        .filter(|entry| !entry.dir && entry.path.ends_with(".md"))
        .map(|entry| entry.path)
        .collect();
    let layout = Layout::detect(notes.iter().map(String::as_str));
    let date = now.date();
    let today = layout.path(date);
    let start = midnight(date, &now)?;
    let git = Git::open(&root);
    let changes = match &git {
        Some(git) => git.since(&start)?,
        None => by_time(&root, &notes, &today, &start, &mut memory),
    };
    let day = |path: String, changes: &BTreeMap<String, Change>| Day {
        path,
        lists: lists(changes, &notes, &layout),
    };
    let past = match &git {
        Some(git) if past => {
            let mut earlier: Vec<(Date, &String)> = notes
                .iter()
                .filter_map(|path| Some((layout.date(path)?, path)))
                .filter(|(day, _)| *day < date)
                .collect();
            earlier.sort_by(|a, b| b.cmp(a));
            let logged = earlier.into_iter().find(|(_, path)| {
                fs::read_to_string(root.join(path)).is_ok_and(|text| !blocks(&text).is_empty())
            });
            match logged {
                Some((that, path)) => {
                    let next = that.tomorrow().map_err(io::Error::other)?;
                    let base = git.before(&midnight(that, &now)?)?;
                    let end = git.before(&midnight(next, &now)?)?;
                    let changes = git.changed(&base, Some(&end))?;
                    Some(day(path.clone(), &changes))
                }
                None => None,
            }
        }
        _ => None,
    };
    Ok(Report {
        date,
        today: day(today, &changes),
        past: past.filter(|day| !day.lists.is_empty()),
        memory,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use jiff::Span;

    fn git(root: &Path, when: &Zoned, args: &[&str]) {
        let date = format!("@{} +0000", when.timestamp().as_second());
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn commit(root: &Path, when: &Zoned) {
        git(root, when, &["add", "-A"]);
        git(root, when, &["commit", "-qm", "x", "--allow-empty"]);
    }

    fn ago(now: &Zoned, days: i64) -> Zoned {
        now.checked_sub(Span::new().days(days)).unwrap()
    }

    fn read(root: &Path, now: &Zoned, past: bool) -> Report {
        collect(Request {
            root: root.to_owned(),
            now: now.clone(),
            past,
            memory: Memory::default(),
        })
        .unwrap()
    }

    fn links(day: &Day) -> [Vec<String>; 3] {
        Change::ALL.map(|kind| day.lists.get(kind).iter().map(|e| e.link.clone()).collect())
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|&v| v.to_owned()).collect()
    }

    #[test]
    fn git_compares_midnight_with_the_folder_as_it_is_now() {
        let dir = TempDir::new();
        let root = dir.path();
        let now = Zoned::now();
        git(root, &now, &["init", "-q"]);
        for path in [
            "kept.md",
            "edited.md",
            "gone.md",
            "old name.md",
            "back.md",
            "é nfd.md",
        ] {
            dir.write(path, "one\n");
        }
        commit(root, &ago(&now, 2));
        // Committed today.
        dir.write("edited.md", "two\n");
        dir.write("committed today.md", "x\n");
        commit(root, &now);
        // Not committed.
        fs::remove_file(root.join("gone.md")).unwrap();
        fs::rename(root.join("old name.md"), root.join("new name.md")).unwrap();
        dir.write("back.md", "changed\n");
        dir.write("back.md", "one\n");
        dir.write("é nfd.md", "two\n");
        dir.write("sub/\"quoted\" note.md", "x\n");
        dir.write(".hidden/a.md", "x\n");
        dir.write("image.png", "x");
        dir.write("2026/01/01.md", "daily\n");
        let index = fs::read(root.join(".git/index")).unwrap();

        let report = read(root, &now, false);
        assert_eq!(
            links(&report.today),
            [
                strings(&["committed today", "new name", "\"quoted\" note"]),
                strings(&["edited", "é nfd"]),
                strings(&["gone", "old name"]),
            ]
        );
        assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
        assert!(!root.join(".git/index.lock").exists());
    }

    #[test]
    fn a_repository_without_a_commit_before_today_lists_everything_as_created() {
        let dir = TempDir::new();
        let now = Zoned::now();
        git(dir.path(), &now, &["init", "-q"]);
        dir.write("a.md", "x");
        assert_eq!(
            links(&read(dir.path(), &now, false).today)[0],
            strings(&["a"])
        );
        commit(dir.path(), &now);
        dir.write("b.md", "x");
        assert_eq!(
            links(&read(dir.path(), &now, false).today)[0],
            strings(&["a", "b"])
        );
    }

    #[test]
    fn a_workspace_below_the_repository_lists_only_its_own_notes() {
        let dir = TempDir::new();
        let now = Zoned::now();
        git(dir.path(), &now, &["init", "-q"]);
        dir.write("notes/a.md", "x");
        dir.write("outside.md", "x");
        commit(dir.path(), &ago(&now, 2));
        dir.write("notes/a.md", "y");
        dir.write("outside.md", "y");
        dir.write("notes/b.md", "x");
        dir.write("elsewhere.md", "x");
        let report = read(&dir.path().join("notes"), &now, false);
        assert_eq!(
            links(&report.today),
            [strings(&["b"]), strings(&["a"]), strings(&[])]
        );
    }

    #[test]
    fn the_latest_earlier_day_with_lists_reads_its_history() {
        let dir = TempDir::new();
        let now = Zoned::now();
        let layout = Layout::default();
        let day = |days| layout.path(ago(&now, days).date());
        git(dir.path(), &now, &["init", "-q"]);
        dir.write("a.md", "x");
        commit(dir.path(), &ago(&now, 6));
        dir.write(&day(3), "%% LIST CREATED %%\n%% END %%\n");
        dir.write("b.md", "x");
        commit(dir.path(), &ago(&now, 3));
        dir.write("a.md", "y");
        dir.write(&day(2), "no lists\n");
        commit(dir.path(), &ago(&now, 2));

        let past = read(dir.path(), &now, true).past.unwrap();
        assert_eq!(past.path, day(3));
        assert_eq!(links(&past), [strings(&["b"]), strings(&[]), strings(&[])]);
        assert!(read(dir.path(), &now, false).past.is_none());
    }

    #[test]
    fn outside_git_file_times_and_seen_deletions_say_what_changed() {
        let dir = TempDir::new();
        let now = Zoned::now();
        dir.write("old.md", "x");
        dir.write("new.md", "x");
        let yesterday = std::time::SystemTime::from(ago(&now, 2).timestamp());
        let file = fs::File::options()
            .write(true)
            .open(dir.path().join("old.md"))
            .unwrap();
        #[cfg(target_os = "macos")]
        {
            use std::os::macos::fs::FileTimesExt;
            file.set_times(
                fs::FileTimes::new()
                    .set_created(yesterday)
                    .set_modified(yesterday),
            )
            .unwrap();
        }
        let report = read(dir.path(), &now, true);
        assert!(report.past.is_none());
        assert_eq!(
            links(&report.today),
            [strings(&["new"]), strings(&[]), strings(&[])]
        );
        // Saving by replacing the file keeps it from looking new.
        crate::write_atomic(&dir.path().join("old.md"), "y").unwrap();
        let report = read(dir.path(), &now, false);
        assert_eq!(
            links(&report.today),
            [strings(&["new"]), strings(&["old"]), strings(&[])]
        );
        // A deletion seen while running, and one only today's note remembers.
        fs::remove_file(dir.path().join("old.md")).unwrap();
        fs::remove_file(dir.path().join("new.md")).unwrap();
        dir.write(
            &Layout::default().path(now.date()),
            "%% LIST DELETED %%\n- [[was/here]]\n%% END %%\n",
        );
        let memory = Memory {
            deleted: ["old.md".to_owned(), "new.md".to_owned()].into(),
            born: ["new.md".to_owned()].into(),
            ..Memory::default()
        };
        let report = collect(Request {
            root: dir.path().to_owned(),
            now: now.clone(),
            past: false,
            memory,
        })
        .unwrap();
        assert_eq!(
            links(&report.today),
            [strings(&[]), strings(&[]), strings(&["old", "was/here"])]
        );
    }
}
