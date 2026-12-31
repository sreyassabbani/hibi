//! The status file, the lock and typed commands.

use std::fs::{self, File};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use super::super::lock::Lock;
use super::super::stage::looks_secret;
use super::super::{CommandError, Status, StatusResult, now, parse_command};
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
        by: "weft".into(),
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

    assert_eq!(hibi.other_tool(1000), None);
    let weft = at(",\"next\":1000", "weft");
    assert_eq!(weft.other_tool(1000), Some("weft"));
    assert_eq!(weft.other_tool(1200), Some("weft"));
    assert_eq!(weft.other_tool(1201), None);
    assert_eq!(weft.other_tool(800), Some("weft"));
    assert_eq!(weft.other_tool(799), None);
    assert_eq!(at("", "weft").other_tool(1000), None);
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
fn typed_commands_split_like_a_shell_without_being_one() {
    let home = std::env::home_dir().unwrap().to_string_lossy().into_owned();
    let words = |text: &str| parse_command(text).unwrap();
    assert_eq!(words("weft sync"), ["weft", "sync"]);
    assert_eq!(
        words("  a   'b c' \"d \\\" \\\\ \\n\" e\\ f "),
        ["a", "b c", "d \" \\ \\n", "e f"]
    );
    assert_eq!(words("a '' \"\" x''y"), ["a", "", "", "xy"]);
    assert_eq!(
        words("~/bin/x ~ '~/q' a~ ~b"),
        [format!("{home}/bin/x").as_str(), &home, "~/q", "a~", "~b"]
    );
    assert_eq!(words("a $HOME | b; *"), ["a", "$HOME", "|", "b;", "*"]);
    assert_eq!(words("'/Program Files/x' -v"), ["/Program Files/x", "-v"]);
    for (text, error) in [
        ("", CommandError::Empty),
        ("   ", CommandError::Empty),
        ("''", CommandError::Empty),
        ("a 'b", CommandError::UnterminatedQuote),
        ("a \"b\\\"", CommandError::UnterminatedQuote),
        ("a \\", CommandError::TrailingBackslash),
        ("./sync.sh", CommandError::RelativePath),
        ("tools/sync", CommandError::RelativePath),
    ] {
        assert_eq!(parse_command(text), Err(error), "{text}");
    }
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
fn turning_backups_on_waits_a_whole_interval_and_leaves_another_tool_alone() {
    let world = World::new();
    let engine = world.engine().every(900);
    let now = now();
    assert!(engine.due(now));
    engine.postpone(now).unwrap();
    assert!(!engine.due(now + 899));
    assert!(engine.due(now + 900));

    let git_dir = engine.git_dir().unwrap();
    let mut theirs = Status::read(&git_dir).unwrap();
    theirs.by = "weft-sync".to_owned();
    theirs.next = Some(now + 60);
    theirs.write(&git_dir).unwrap();
    engine.postpone(now).unwrap();
    assert_eq!(Status::read(&git_dir), Some(theirs));
}
