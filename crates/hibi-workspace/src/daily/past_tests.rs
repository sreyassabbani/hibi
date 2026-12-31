//! Finished days, over temporary repositories with commits dated in the past.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use jiff::Span;

use super::*;
use crate::testing::TempDir;

struct Vault {
    dir: TempDir,
    now: Zoned,
}

impl Vault {
    fn new() -> Self {
        let vault = Self {
            dir: TempDir::new(),
            now: "2026-05-20T10:00[UTC]".parse().unwrap(),
        };
        vault.git(400, &["init", "-q", "-b", "main"]);
        vault.write("start.md", "s\n");
        vault.commit(400);
        vault
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    /// Git, at midday `days` ago.
    fn git(&self, days: i64, args: &[&str]) {
        let when = self.now.checked_sub(Span::new().days(days)).unwrap();
        let date = format!("@{} +0000", when.timestamp().as_second());
        let status = Command::new("git")
            .arg("-C")
            .arg(self.root())
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.org"])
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

    fn commit(&self, days: i64) {
        self.git(days, &["add", "-A"]);
        self.git(days, &["commit", "-qm", "x", "--allow-empty"]);
    }

    fn write(&self, name: &str, text: &str) {
        self.dir.write(name, text);
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.root().join(name)).ok()
    }

    /// The daily note's path, `days` ago.
    fn day(&self, days: i64) -> String {
        let when = self.now.checked_sub(Span::new().days(days)).unwrap();
        Layout::default().path(when.date())
    }

    fn write_past(&self) -> Vec<String> {
        write_past(self.root(), &self.now).unwrap()
    }
}

fn blocks_of(created: &str, modified: &str, deleted: &str) -> String {
    format!(
        "%% LIST CREATED %%\n{created}%% END %%\n%% LIST MODIFIED %%\n{modified}%% END %%\n\
         %% LIST DELETED %%\n{deleted}%% END %%\n"
    )
}

#[test]
fn every_finished_day_after_the_latest_with_lists_gets_its_own() {
    let vault = Vault::new();
    let listed = format!("mine\n\n{}", blocks_of("", "", ""));
    vault.write(&vault.day(6), &listed);
    vault.write("a.md", "1\n");
    vault.write("gone.md", "g\n");
    vault.commit(6);
    // Nothing on day 5. A written note on day 4, none on day 3.
    vault.write(&vault.day(4), "what I did");
    vault.write("a.md", "2\n");
    vault.commit(4);
    fs::remove_file(vault.root().join("gone.md")).unwrap();
    vault.commit(3);
    // Changed and changed back, made and removed: nothing to say.
    vault.write("a.md", "3\n");
    vault.write("brief.md", "b\n");
    vault.commit(2);
    vault.write("a.md", "2\n");
    fs::remove_file(vault.root().join("brief.md")).unwrap();
    vault.commit(2);
    vault.write("today.md", "t\n");
    vault.commit(0);

    let written = vault.write_past();
    assert_eq!(written, [vault.day(6), vault.day(4), vault.day(3)]);
    // The day that had lists only gained what it lacked.
    assert_eq!(
        vault.read(&vault.day(6)).unwrap(),
        format!("mine\n\n{}", blocks_of("- [[a]]\n- [[gone]]\n", "", ""))
    );
    assert_eq!(
        vault.read(&vault.day(4)).unwrap(),
        format!("what I did\n\n{}", blocks_of("", "- [[a]]\n", ""))
    );
    assert_eq!(
        vault.read(&vault.day(3)).unwrap(),
        blocks_of("", "", "- [[gone]]\n")
    );
    for quiet in [5, 2, 1, 0] {
        assert_eq!(vault.read(&vault.day(quiet)), None, "{quiet}");
    }
    assert_eq!(vault.write_past(), Vec::<String>::new());
}

#[test]
fn a_workspace_without_lists_starts_with_yesterday_and_old_ones_stop_at_the_bound() {
    let vault = Vault::new();
    vault.write("old.md", "o\n");
    vault.commit(30);
    vault.write("new.md", "n\n");
    vault.commit(1);
    assert_eq!(vault.write_past(), [vault.day(1)]);

    let vault = Vault::new();
    vault.write(&vault.day(200), &blocks_of("", "", ""));
    vault.write("a.md", "a\n");
    vault.commit(200);
    vault.write("b.md", "b\n");
    vault.commit(61);
    vault.write("c.md", "c\n");
    vault.commit(60);
    assert_eq!(vault.write_past(), [vault.day(200), vault.day(60)]);
}

#[test]
fn a_note_renamed_since_is_listed_under_its_name_now() {
    let vault = Vault::new();
    vault.write("a/Draft.md", "one two three four five\n");
    vault.write("gone.md", "g\n");
    vault.commit(9);
    vault.write("a/Draft.md", "one two three four five six\n");
    vault.write("gone.md", "g2\n");
    vault.commit(3);
    // Renamed later, and the link already written followed it.
    vault.git(1, &["mv", "a/Draft.md", "a/Middle.md"]);
    vault.commit(1);
    vault.git(0, &["mv", "a/Middle.md", "a/Final.md"]);
    fs::remove_file(vault.root().join("gone.md")).unwrap();
    vault.commit(0);
    let listed = blocks_of("", "- [[a/Final]]\n- [[gone]]\n", "");
    vault.write(&vault.day(3), &listed);
    assert!(!vault.write_past().contains(&vault.day(3)));
    assert_eq!(vault.read(&vault.day(3)), Some(listed));
    // Written for the first time, it links to where the note is now.
    fs::remove_dir_all(vault.root().join("2026")).unwrap();
    vault.write(&vault.day(4), &blocks_of("", "", ""));
    vault.write_past();
    let text = vault.read(&vault.day(3)).unwrap();
    assert!(text.contains("Final") && !text.contains("Draft"), "{text}");
}

#[test]
fn the_first_commit_of_a_repository_is_not_a_days_work() {
    let vault = Vault {
        dir: TempDir::new(),
        now: "2026-05-20T10:00[UTC]".parse().unwrap(),
    };
    vault.git(1, &["init", "-q"]);
    vault.write("imported.md", "i\n");
    vault.commit(1);
    assert_eq!(vault.write_past(), Vec::<String>::new());
}

#[test]
fn work_merged_from_another_computer_counts_on_the_day_it_was_done() {
    let vault = Vault::new();
    vault.write(&vault.day(5), &blocks_of("", "", ""));
    vault.commit(5);
    vault.git(3, &["checkout", "-q", "-b", "other"]);
    vault.write("there.md", "t\n");
    vault.commit(3);
    vault.git(2, &["checkout", "-q", "main"]);
    vault.write("here.md", "h\n");
    vault.commit(2);
    vault.git(1, &["merge", "-q", "--no-ff", "-m", "merge", "other"]);
    assert_eq!(vault.write_past(), [vault.day(3), vault.day(2)]);
    assert!(vault.read(&vault.day(3)).unwrap().contains("[[there]]"));
    assert!(!vault.read(&vault.day(2)).unwrap().contains("there"));
}

#[test]
fn links_layout_and_subfolders_are_the_apps() {
    let vault = Vault::new();
    vault.write("notes/Journal/2026/05/01.md", &blocks_of("", "", ""));
    vault.write("notes/a/Same.md", "1\n");
    vault.write("notes/b/Same.md", "2\n");
    vault.write("outside.md", "o\n");
    vault.commit(2);
    let written = write_past(&vault.root().join("notes"), &vault.now).unwrap();
    assert_eq!(written, ["Journal/2026/05/18.md"]);
    assert_eq!(
        vault.read("notes/Journal/2026/05/18.md").unwrap(),
        blocks_of("- [[a/Same]]\n- [[b/Same]]\n", "", "")
    );
}

#[test]
fn text_that_could_not_be_read_back_is_left_alone() {
    let vault = Vault::new();
    let open = "---\nnever closed\n";
    let fenced = "```\ncode\n";
    vault.write(&vault.day(2), open);
    vault.write(&vault.day(1), fenced);
    vault.write("a.md", "a\n");
    vault.commit(2);
    vault.write("b.md", "b\n");
    vault.commit(1);
    assert_eq!(vault.write_past(), Vec::<String>::new());
    assert_eq!(vault.read(&vault.day(2)).unwrap(), open);
    assert_eq!(vault.read(&vault.day(1)).unwrap(), fenced);
}

#[test]
fn a_linked_note_or_folder_is_never_written_through() {
    let vault = Vault::new();
    let elsewhere = TempDir::new();
    elsewhere.write("note.md", "kept\n");
    vault.write("a.md", "a\n");
    vault.commit(1);
    let path = vault.root().join(vault.day(1));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(elsewhere.path().join("note.md"), &path).unwrap();
    assert_eq!(vault.write_past(), Vec::<String>::new());
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
    assert_eq!(
        fs::read_to_string(elsewhere.path().join("note.md")).unwrap(),
        "kept\n"
    );
}

#[test]
fn only_a_workspace_that_asks_keeps_a_log() {
    let dir = TempDir::new();
    assert!(!logs(dir.path()));
    for (text, on) in [
        ("{\"dailyNotes\": true, \"dailyLog\": true}", true),
        ("\u{feff}{\"dailyLog\": true, \"dailyNotes\": true}", true),
        ("{\"dailyLog\": true}", false),
        ("{\"dailyNotes\": true}", false),
        ("{\"dailyNotes\": true, \"dailyLog\": \"yes\"}", false),
        ("not json", false),
    ] {
        dir.write(".hibi/workspace.json", text);
        assert_eq!(logs(dir.path()), on, "{text}");
    }
    let real = dir.path().join("real.json");
    fs::write(&real, "{\"dailyNotes\": true, \"dailyLog\": true}").unwrap();
    let file = dir.path().join(".hibi/workspace.json");
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&real, &file).unwrap();
    assert!(!logs(dir.path()));
}
