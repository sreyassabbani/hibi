//! The status file, the lock and the schedule.

use std::fs::{self, File};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use super::super::Request;
use super::super::lock::Lock;
use super::super::stage::looks_secret;
use super::super::{Status, StatusResult, now};
use super::World;
use crate::testing::TempDir;

fn status(dir: &TempDir, text: &str) -> Option<Status> {
    dir.write("hibi-backup.json", text);
    Status::read(dir.path())
}

#[test]
fn a_status_survives_writing_and_anything_wrong_with_it() {
    let dir = TempDir::new();
    assert_eq!(Status::read(dir.path()), None);
    let written = Status {
        version: 1,
        by: "elsewhere".into(),
        interval: 900,
        started: 10,
        finished: 20,
        next: Some(920),
        result: Some(StatusResult::NotPushed),
        reason: Some("offline".into()),
        message: "quoted \"text\" 🌿".into(),
    };
    written.write(dir.path()).unwrap();
    assert_eq!(Status::read(dir.path()), Some(written));

    for bad in [
        "",
        "{",
        "{\"version\":1,\"by\":\"x\"",
        "null",
        "[1]",
        "{}",
        "{\"by\":\"x\"}",
        "{\"version\":0,\"by\":\"x\"}",
        "{\"version\":\"1\",\"by\":\"x\"}",
        "{\"version\":1,\"by\":\"\"}",
        "{\"version\":1,\"by\":7}",
    ] {
        assert_eq!(status(&dir, bad), None, "{bad}");
    }
    let deep = "[".repeat(50_000);
    assert_eq!(status(&dir, &deep), None);
    let huge = format!(
        "{{\"version\":1,\"by\":\"x\",\"message\":\"{}\"}}",
        "a".repeat(70_000)
    );
    assert_eq!(status(&dir, &huge), None);

    let odd = status(
        &dir,
        &format!(
            "{{\"version\":9,\"by\":\"t\\u001b[31m\",\"interval\":99999999999,\"next\":-4,\
             \"finished\":1e30,\"started\":18446744073709551615,\"result\":\"exploded\",\
             \"message\":\"a\\nb{}\",\"extra\":{{}}}}",
            "c".repeat(1000)
        ),
    )
    .unwrap();
    assert_eq!(odd.version, 9);
    assert_eq!(odd.by, "t [31m");
    assert_eq!(odd.interval, 7 * 24 * 60 * 60);
    assert_eq!((odd.started, odd.finished, odd.next), (0, 0, None));
    assert_eq!(odd.result, None);
    assert_eq!(odd.message.chars().count(), 200);
    assert!(odd.message.starts_with("a b"));
    assert_eq!(
        status(&dir, "{\"version\":1,\"by\":\"x\",\"interval\":1}")
            .unwrap()
            .interval,
        60
    );
    assert_eq!(
        status(&dir, "{\"version\":1,\"by\":\"x\",\"interval\":0}")
            .unwrap()
            .interval,
        1800
    );

    // Neither a folder, a pipe nor an endless device is read or waited on.
    let file = dir.path().join("hibi-backup.json");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(Status::read(dir.path()), None);
    fs::remove_dir(&file).unwrap();
    let pipe = std::ffi::CString::new(file.to_str().unwrap()).unwrap();
    // SAFETY: `pipe` is a terminated string.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    assert_eq!(Status::read(dir.path()), None);
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("/dev/zero", &file).unwrap();
    assert_eq!(Status::read(dir.path()), None);
}

#[test]
fn due_times_allow_for_clocks_that_jump() {
    let dir = TempDir::new();
    let at = |next: &str, by: &str| {
        let text = format!("{{\"version\":1,\"by\":\"{by}\",\"interval\":100{next}}}");
        status(&dir, &text).unwrap()
    };
    let hibi = at(",\"next\":1000", "hibi");
    assert!(!hibi.due(999));
    assert!(hibi.due(1000));
    assert!(hibi.due(5_000_000));
    // The clock went back: more than two intervals to wait can't be right.
    assert!(!hibi.due(800));
    assert!(hibi.due(799));
    assert!(at("", "hibi").due(0));

    // Who wrote it changes nothing.
    assert!(!at(",\"next\":1000", "elsewhere").due(999));
}

fn owner(dir: &TempDir, pid: u64, started: u64) {
    dir.write(
        "hibi-backup.lock/owner",
        &format!("{{\"pid\":{pid},\"started\":{started}}}"),
    );
}

fn age(path: &std::path::Path, seconds: u64) {
    File::open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(seconds))
        .unwrap();
}

/// A process that has ended.
fn dead_pid() -> u64 {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id().into();
    child.wait().unwrap();
    pid
}

#[test]
fn a_lock_is_held_once_and_released_even_by_a_panic() {
    let dir = TempDir::new();
    let path = dir.path().join("hibi-backup.lock");
    let lock = Lock::acquire(dir.path()).unwrap().unwrap();
    assert!(Lock::acquire(dir.path()).unwrap().is_none());
    drop(lock);
    assert!(!path.exists());

    let panicked = std::panic::catch_unwind(|| {
        let _lock = Lock::acquire(dir.path()).unwrap().unwrap();
        panic!("as a bug would");
    });
    assert!(panicked.is_err());
    assert!(!path.exists());
}

#[test]
fn stale_locks_are_broken_and_live_ones_kept() {
    let dir = TempDir::new();
    let path = dir.path().join("hibi-backup.lock");
    let taken = || Lock::acquire(dir.path()).unwrap();

    owner(&dir, dead_pid(), now());
    assert!(taken().is_some());
    owner(&dir, std::process::id().into(), now() - 11 * 60);
    assert!(taken().is_some());
    // Alive and recent, as another program's would be.
    owner(&dir, 1, now() - 9 * 60);
    assert!(taken().is_none());
    assert!(!path.join("breaking").exists());
    fs::remove_dir_all(&path).unwrap();

    // Between `mkdir` and the owner file, and long after.
    fs::create_dir(&path).unwrap();
    assert!(taken().is_none());
    age(&path, 60);
    assert!(taken().is_some());

    // Someone is breaking it, or died doing so.
    owner(&dir, dead_pid(), now());
    fs::create_dir(path.join("breaking")).unwrap();
    assert!(taken().is_none());
    age(&path.join("breaking"), 60);
    assert!(taken().is_some());

    // One that was broken and taken again is not released by its first holder.
    let first = taken().unwrap();
    fs::remove_dir_all(&path).unwrap();
    owner(&dir, 1, now());
    drop(first);
    assert!(path.join("owner").exists());
}

#[test]
fn many_contenders_never_hold_it_together() {
    let dir = TempDir::new();
    let (holders, most, taken) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    for _round in 0..40 {
        // Every round starts from a stale one that all of them find.
        owner(&dir, dead_pid(), now());
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..20 {
                        if let Some(_lock) = Lock::acquire(dir.path()).unwrap() {
                            let together = holders.fetch_add(1, Ordering::SeqCst) + 1;
                            most.fetch_max(together, Ordering::SeqCst);
                            taken.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(Duration::from_micros(100));
                            holders.fetch_sub(1, Ordering::SeqCst);
                        }
                    }
                });
            }
        });
        let _ = fs::remove_dir_all(dir.path().join("hibi-backup.lock"));
    }
    assert!(taken.load(Ordering::SeqCst) >= 40);
    assert_eq!(most.load(Ordering::SeqCst), 1);
}

#[test]
fn secrets_are_told_by_name_or_first_line() {
    let key = b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n";
    for (path, head) in [
        (".env", &b""[..]),
        ("a/.ENV", b""),
        (".env.local", b""),
        ("prod.env", b""),
        ("id_rsa", b""),
        ("x/id_ed25519", b""),
        (".netrc", b""),
        ("cert.p12", b""),
        ("server.pem", key),
        (
            "server.key",
            b"Bag Attributes\n-----BEGIN PRIVATE KEY-----\n",
        ),
        ("note.md", key),
        ("anything", key),
    ] {
        assert!(looks_secret(path, head), "{path}");
    }
    for (path, head) in [
        (".env.example", &b""[..]),
        ("environment.md", b""),
        ("id_rsa.pub", b""),
        ("Talk.key", b"PK\x03\x04"),
        ("cert.pem", b"-----BEGIN CERTIFICATE-----\n"),
        ("keys.md", b"How keys look:\n-----BEGIN PRIVATE KEY-----\n"),
    ] {
        assert!(!looks_secret(path, head), "{path}");
    }
}

#[test]
fn turning_backups_on_waits_a_whole_interval() {
    let world = World::new();
    let engine = world.engine().every(900);
    let now = now();
    assert!(engine.due(now));
    engine.postpone(now).unwrap();
    assert!(!engine.due(now + 899));
    assert!(engine.due(now + 900));
    // Without a setting of its own, it keeps the period the repository has.
    world.engine().postpone(now).unwrap();
    assert_eq!(world.engine().status().unwrap().interval, 900);
}

#[test]
fn every_waker_goes_by_the_interval_in_the_status_file() {
    let world = World::new();
    let now = now();
    // Never run: the choice is written, and the run is still owed.
    world.engine().every(900).reschedule(now).unwrap();
    let status = world.engine().status().unwrap();
    assert_eq!(
        (status.interval, status.next, status.result),
        (900, None, None)
    );

    // A waker with another setting, or none, keeps the file's.
    world.write("note.md", "1");
    for engine in [world.engine(), world.engine().every(3600)] {
        super::back_up(&engine, &Request::default());
        let status = engine.status().unwrap();
        assert_eq!(status.interval, 900);
        assert_eq!(status.next, Some(status.finished + 900));
    }

    // A longer period doesn't bring the next run closer; a shorter one does at once.
    let next = world.engine().status().unwrap().next;
    world.engine().every(3600).reschedule(now).unwrap();
    assert_eq!(world.engine().status().unwrap().next, next);
    world.engine().every(300).reschedule(now).unwrap();
    assert_eq!(world.engine().status().unwrap().next, Some(now + 300));
    assert!(!world.engine().due(now + 299));
    assert!(world.engine().due(now + 300));
}

#[test]
fn how_often_chosen_during_a_run_is_kept() {
    let world = World::new();
    world.engine().every(1800).reschedule(now()).unwrap();
    let go = world.home().join("go");
    let started = world.home().join("started");
    world.hook(
        "pre-commit",
        &format!(
            "touch '{}'; while [ ! -e '{}' ]; do sleep 0.02; done",
            started.display(),
            go.display()
        ),
    );
    world.write("note.md", "1");
    std::thread::scope(|scope| {
        let run = scope.spawn(|| world.run());
        while !started.exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        world.engine().every(900).reschedule(now()).unwrap();
        fs::write(&go, "").unwrap();
        run.join().unwrap();
    });
    assert_eq!(world.engine().status().unwrap().interval, 900);
}

#[test]
fn the_cheap_look_agrees_with_the_one_that_asks_git() {
    let world = World::new();
    let now = now();
    let engine = world.engine();
    assert!(engine.may_be_due(now));
    engine.postpone(now).unwrap();
    assert!(!engine.may_be_due(now));
    assert!(engine.may_be_due(now + 1800));
    // From a folder inside, and from a worktree, whose schedule is its own.
    world.write("sub/a.md", "a");
    assert!(!world.engine_in(&world.mac.join("sub")).may_be_due(now));
    world.git(&["worktree", "add", "-q", "-b", "side", "../tree"]);
    let tree = world.engine_in(&world.home().join("tree"));
    assert!(tree.may_be_due(now));
    tree.postpone(now).unwrap();
    assert!(!tree.may_be_due(now));
    // A killed run's repair doesn't wait, and a folder that is no repository is looked into.
    fs::write(world.mac.join(".git/hibi-backup.merge"), "").unwrap();
    assert!(engine.may_be_due(now));
    assert!(world.engine_in(world.home()).may_be_due(now));
}
