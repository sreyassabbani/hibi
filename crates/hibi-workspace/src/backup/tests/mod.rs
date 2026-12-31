//! Temporary repositories with a bare remote on disk. Nothing here reaches the network, the
//! person's configuration or their repositories.

pub(super) mod connect;
mod contract;
mod held;
mod review;
mod run;
mod summary;
mod sync;
mod trouble;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{Engine, OpenNotes, Report, Request, Trigger};
use crate::testing::TempDir;

pub(super) const NAME: &str = "Hibi Backup";
pub(super) const EMAIL: &str = "hibi-backup@local.invalid";

/// A machine of its own: a home, a global configuration, a bare remote, the workspace's clone
/// (`mac`) and another clone that stands for another computer (`other`).
pub(super) struct World {
    pub dir: TempDir,
    pub mac: PathBuf,
    pub other: PathBuf,
    pub remote: PathBuf,
}

/// Every file's kind, bytes and whether it can be run.
pub(super) type Tree = BTreeMap<String, (char, Vec<u8>, bool)>;

pub(super) fn env(home: &Path) -> [(&'static str, PathBuf); 4] {
    [
        ("HOME", home.to_owned()),
        ("XDG_CONFIG_HOME", home.join("xdg")),
        ("GIT_CONFIG_GLOBAL", home.join("gitconfig")),
        ("GIT_CONFIG_NOSYSTEM", PathBuf::from("1")),
    ]
}

pub(super) fn git_in(home: &Path, repo: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .envs(env(home))
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        text.push_str(&String::from_utf8_lossy(&out.stderr));
    }
    (out.status.success(), text.trim_end().to_owned())
}

impl World {
    /// A workspace with one committed and pushed note.
    pub fn new() -> Self {
        let world = Self::bare();
        world.write("note.md", "one\ntwo\nthree\n");
        world.git(&["add", "-A"]);
        world.git(&["commit", "-q", "-m", "start"]);
        world.git(&["push", "-q", "-u", "origin", "main"]);
        world.other_git(&["pull", "-q"]);
        world
    }

    /// An empty remote cloned twice.
    pub fn bare() -> Self {
        let dir = TempDir::new();
        let home = dir.path().to_owned();
        dir.write(
            "gitconfig",
            "[user]\n\tname = Global Person\n\temail = global@example.invalid\n\
             [init]\n\tdefaultBranch = main\n[advice]\n\tdetachedHead = false\n",
        );
        let (mac, other, remote) = (
            home.join("mac"),
            home.join("other"),
            home.join("remote.git"),
        );
        let run = |repo: &Path, args: &[&str]| {
            let (ok, said) = git_in(&home, repo, args);
            assert!(ok, "git {args:?}: {said}");
        };
        run(&home, &["init", "-q", "--bare", "remote.git"]);
        run(&home, &["clone", "-q", "remote.git", "mac"]);
        run(&home, &["clone", "-q", "remote.git", "other"]);
        for (repo, name, email) in [(&mac, NAME, EMAIL), (&other, "Other", "other@x.invalid")] {
            run(repo, &["config", "user.name", name]);
            run(repo, &["config", "user.email", email]);
        }
        Self {
            dir,
            mac,
            other,
            remote,
        }
    }

    pub fn home(&self) -> &Path {
        self.dir.path()
    }

    pub fn engine_in(&self, folder: &Path) -> Engine {
        engine_at(self.home(), folder)
    }

    pub fn engine(&self) -> Engine {
        self.engine_in(&self.mac)
    }

    pub fn git(&self, args: &[&str]) -> String {
        let (ok, said) = git_in(self.home(), &self.mac, args);
        assert!(ok, "git {args:?}: {said}");
        said
    }

    pub fn try_git(&self, args: &[&str]) -> (bool, String) {
        git_in(self.home(), &self.mac, args)
    }

    pub fn other_git(&self, args: &[&str]) -> String {
        let (ok, said) = git_in(self.home(), &self.other, args);
        assert!(ok, "git {args:?}: {said}");
        said
    }

    pub fn remote_git(&self, args: &[&str]) -> String {
        let (ok, said) = git_in(self.home(), &self.remote, args);
        assert!(ok, "git {args:?}: {said}");
        said
    }

    /// The other computer writes files and pushes.
    pub fn elsewhere(&self, files: &[(&str, &str)]) {
        self.other_git(&["pull", "-q"]);
        for (name, text) in files {
            write(&self.other.join(name), text);
        }
        self.other_git(&["add", "-A"]);
        self.other_git(&["commit", "-q", "-m", "elsewhere"]);
        self.other_git(&["push", "-q"]);
    }

    pub fn write(&self, name: &str, text: &str) {
        write(&self.mac.join(name), text);
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.mac.join(name)).unwrap()
    }

    pub fn run(&self) -> Report {
        back_up(&self.engine(), &Request::default())
    }

    pub fn scheduled(&self) -> Report {
        let request = Request {
            trigger: Trigger::Scheduled,
            ..Request::default()
        };
        back_up(&self.engine(), &request)
    }

    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    pub fn remote_head(&self) -> String {
        self.remote_git(&["rev-parse", "main"])
    }

    /// The names in the last commit of `rev`.
    pub fn files_at(&self, rev: &str) -> Vec<String> {
        let out = self.git(&["ls-tree", "-r", "--name-only", "-z", rev]);
        out.split('\0')
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn committed(&self, name: &str) -> String {
        self.git(&["cat-file", "blob", &format!("HEAD:{name}")])
    }

    pub fn tree(&self) -> Tree {
        let mut tree = Tree::new();
        snapshot(&self.mac, "", &mut tree);
        tree
    }

    pub fn index(&self) -> Vec<u8> {
        fs::read(self.mac.join(".git/index")).unwrap_or_default()
    }

    /// A program in the home folder, for a hook or a fake.
    pub fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.home().join(name);
        script(&path, body);
        path
    }

    pub fn hook(&self, name: &str, body: &str) {
        script(&self.mac.join(".git/hooks").join(name), body);
    }

    /// Nothing is left behind by a run that ended on its own.
    pub fn assert_tidy(&self) {
        let git = self.mac.join(".git");
        for name in [
            "index.lock",
            "hibi-backup.lock",
            "hibi-backup.index",
            "hibi-backup.merge",
            "MERGE_HEAD",
            "rebase-merge",
        ] {
            assert!(!git.join(name).exists(), "{name} left behind");
        }
    }
}

pub(super) fn engine_at(home: &Path, folder: &Path) -> Engine {
    let mut engine = env(home)
        .into_iter()
        .fold(Engine::new(folder), |engine, (key, value)| {
            engine.env(key, value)
        });
    engine.limits.index_lock = Duration::from_millis(100);
    engine
}

pub(super) fn back_up(engine: &Engine, request: &Request) -> Report {
    engine.run(OpenNotes::saved::<()>(Ok(())).unwrap(), request)
}

pub(super) fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub(super) fn script(path: &Path, body: &str) {
    write(path, &format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn snapshot(dir: &Path, prefix: &str, tree: &mut Tree) {
    for child in fs::read_dir(dir).unwrap().flatten() {
        let name = child.file_name().to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        let path = format!("{prefix}{name}");
        let meta = fs::symlink_metadata(child.path()).unwrap();
        let exec = meta.permissions().mode() & 0o100 != 0;
        if meta.is_symlink() {
            let target = fs::read_link(child.path()).unwrap();
            let bytes = target.to_string_lossy().into_owned().into_bytes();
            tree.insert(path, ('l', bytes, false));
        } else if meta.is_dir() {
            snapshot(&child.path(), &format!("{path}/"), tree);
        } else {
            let bytes = fs::read(child.path()).unwrap_or_else(|_| b"<unreadable>".to_vec());
            tree.insert(path, ('f', bytes, exec));
        }
    }
}
