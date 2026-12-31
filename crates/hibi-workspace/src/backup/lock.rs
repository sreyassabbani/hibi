//! `<git dir>/hibi-backup.lock`, a folder made with `mkdir` that every participant holds for a
//! whole run. Its `owner` file is `{"pid": 123, "started": <unix seconds>}`.
//!
//! A lock is stale when its process is gone or it is over ten minutes old. Only whoever made
//! `breaking` inside a stale lock may remove it, and judges it again first, so two that find it
//! stale can't remove each other's new lock.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::now;

const DIR: &str = "hibi-backup.lock";
const OLD: u64 = 10 * 60;
/// How long a lock may sit without an owner file, between `mkdir` and writing it.
const UNOWNED: Duration = Duration::from_secs(30);

/// Held until dropped, so a panic releases it too.
#[derive(Debug)]
pub struct Lock {
    dir: PathBuf,
    token: String,
}

impl Lock {
    /// `None` while another run holds it.
    pub fn acquire(git_dir: &Path) -> io::Result<Option<Self>> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = git_dir.join(DIR);
        for _ in 0..3 {
            match fs::create_dir(&dir) {
                Ok(()) => {
                    let token = format!(
                        "{}-{}",
                        std::process::id(),
                        N.fetch_add(1, Ordering::Relaxed)
                    );
                    let lock = Self {
                        dir: dir.clone(),
                        token,
                    };
                    let owner = json!({
                        "pid": std::process::id(),
                        "started": now(),
                        "token": lock.token,
                    });
                    match crate::write_atomic(&lock.dir.join("owner"), &owner.to_string()) {
                        Ok(()) => return Ok(Some(lock)),
                        // Taken for a stale one before it had an owner.
                        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                        Err(err) => return Err(err),
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    // Which folder was judged, so a newer one is never mistaken for it.
                    let judged = inode(&dir);
                    if !stale(&dir) || !break_stale(&dir, judged) {
                        return Ok(None);
                    }
                }
                Err(err) => return Err(err),
            }
        }
        Ok(None)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Not ours if it was broken for being too old and taken again.
        if owner(&self.dir).is_some_and(|owner| owner["token"] == self.token.as_str()) {
            remove(&self.dir);
        }
    }
}

/// Moves a lock aside and deletes it there, so that nobody ever finds it half deleted.
fn remove(dir: &Path) -> bool {
    static N: AtomicUsize = AtomicUsize::new(0);
    let aside = dir.with_extension(format!(
        "old-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    if fs::rename(dir, &aside).is_err() {
        return false;
    }
    let _ = fs::remove_dir_all(aside);
    true
}

fn owner(dir: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(dir.join("owner")).ok()?).ok()
}

fn age(path: &Path) -> Option<Duration> {
    fs::symlink_metadata(path)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()
}

fn alive(pid: u64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only asks whether the process exists.
    pid > 0
        && (unsafe { libc::kill(pid, 0) } == 0
            || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

fn stale(dir: &Path) -> bool {
    let owner = owner(dir);
    let field = |key: &str| owner.as_ref().and_then(|owner| owner[key].as_u64());
    match (field("pid"), field("started")) {
        (Some(pid), Some(started)) => !alive(pid) || now().abs_diff(started) > OLD,
        _ => age(dir).is_some_and(|age| age > UNOWNED),
    }
}

fn inode(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path).ok().map(|meta| meta.ino())
}

/// Removes the stale lock whose folder is `judged`. False if someone else is doing so or it
/// turned out to be a newer one.
fn break_stale(dir: &Path, judged: Option<u64>) -> bool {
    let breaking = dir.join("breaking");
    // One left by a breaker that died.
    if age(&breaking).is_some_and(|age| age > UNOWNED) {
        let _ = fs::remove_dir(&breaking);
    }
    match fs::create_dir(&breaking) {
        // Looked at again now that nobody else can remove it.
        Ok(()) => {
            let owned = owner(dir).is_some_and(|owner| owner["pid"].is_u64());
            if inode(dir) == judged && (!owned || stale(dir)) {
                return remove(dir);
            }
            let _ = fs::remove_dir(&breaking);
            false
        }
        // It vanished, so try to take it.
        Err(err) => err.kind() == io::ErrorKind::NotFound,
    }
}
