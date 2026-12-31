//! What the panel is told, and the command backup.

use std::fs;
use std::time::{Duration, Instant};

use super::super::{
    Backup, Blocker, Cancel, ChangeKind, CommandBackup, End, Failure, LeftOut, OpenNotes, Overview,
    PushProblem, Request, Summary, Trigger, now,
};
use super::{World, write};

fn overview(world: &World, folder: &str) -> Box<Overview> {
    let engine = world.engine_in(&world.mac.join(folder));
    match engine.summary(&Cancel::default()) {
        Summary::Repository(overview) => overview,
        other => panic!("{other:?}"),
    }
}

/// Every file under `.git`, to show that looking writes nothing.
fn git_folder(world: &World) -> Vec<(String, u64)> {
    let mut files = Vec::new();
    let mut folders = vec![world.mac.join(".git")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                folders.push(entry.path());
            } else {
                files.push((entry.path().display().to_string(), meta.len()));
            }
        }
    }
    files.sort();
    files
}

#[test]
fn lists_what_the_next_backup_will_hold_without_writing() {
    let world = World::new();
    let text: String = (0..20).map(|i| format!("line {i}\n")).collect();
    world.write("old.md", &text);
    world.write("gone.md", "a\nb\n");
    assert_eq!(world.run().end, End::Pushed);
    world.write("note.md", "one\n2\nthree\nfour\n");
    fs::rename(world.mac.join("old.md"), world.mac.join("moved.md")).unwrap();
    world.write("moved.md", &format!("{text}more\n"));
    fs::remove_file(world.mac.join("gone.md")).unwrap();
    world.write("new.md", "n\n");
    world.write(".env", "x");
    fs::write(world.mac.join("image.bin"), [0, 1, 2, 0]).unwrap();
    world.hook("post-index-change", "touch hook-ran");
    let before = (git_folder(&world), world.tree());

    let overview = overview(&world, "");
    assert_eq!((git_folder(&world), world.tree()), before);
    let changes: Vec<_> = overview
        .changes
        .iter()
        .map(|c| {
            (
                c.path.as_str(),
                c.old_path.as_deref(),
                c.kind,
                c.lines,
                c.left_out,
            )
        })
        .collect();
    use ChangeKind::{Changed, Deleted, New, Renamed};
    assert_eq!(
        changes,
        [
            (".env", None, New, None, Some(LeftOut::Secret)),
            ("gone.md", None, Deleted, Some((0, 2)), None),
            ("image.bin", None, New, None, None),
            ("moved.md", Some("old.md"), Renamed, Some((1, 0)), None),
            ("new.md", None, New, Some((1, 0)), None),
            ("note.md", None, Changed, Some((2, 1)), None),
        ]
    );
    assert_eq!(overview.total, 6);
    assert_eq!(overview.branch.as_deref(), Some("main"));
    assert_eq!(overview.upstream.as_deref(), Some("origin/main"));
    assert_eq!(overview.unpushed, Some(0));
    assert_eq!(overview.blocker, None);
    assert_eq!(overview.error, None);
    let last = overview.last.unwrap();
    assert!(last.subject.starts_with("vault backup: ") && last.time <= now());
    assert!(overview.status.is_some() && overview.identity.is_some());

    // What it says is what gets committed.
    fs::remove_file(world.mac.join(".git/hooks/post-index-change")).unwrap();
    assert_eq!(world.run().end, End::Pushed);
    let committed = world.git(&["diff", "--name-status", "-M", "HEAD^", "HEAD"]);
    assert_eq!(
        committed,
        "D\tgone.md\nA\timage.bin\nR095\told.md\tmoved.md\nA\tnew.md\nM\tnote.md".replace(
            "R095",
            committed
                .split('\n')
                .nth(2)
                .unwrap()
                .split('\t')
                .next()
                .unwrap()
        )
    );
}

#[test]
fn says_what_state_the_repository_is_in() {
    let world = World::new();
    let plain = world.home().join("plain");
    write(&plain.join("a.md"), "a");
    let summary = world.engine_in(&plain).summary(&Cancel::default());
    assert!(matches!(summary, Summary::NotARepository));

    // Another person's commits are not backups.
    world.elsewhere(&[("x.md", "x")]);
    world.git(&["pull", "-q", "--no-rebase"]);
    assert_eq!(overview(&world, "").last.unwrap().subject, "start");

    // Not pushed, detached, merging, no identity, no upstream, no commits.
    world.write("note.md", "1");
    world.git(&["commit", "-qam", "one"]);
    assert_eq!(overview(&world, "").unpushed, Some(1));
    world.git(&["checkout", "-q", "--detach"]);
    let detached = overview(&world, "");
    assert_eq!(detached.blocker, Some(Blocker::DetachedHead));
    assert_eq!((detached.branch, detached.upstream), (None, None));
    world.git(&["checkout", "-q", "main"]);
    write(&world.mac.join(".git/MERGE_HEAD"), &world.head());
    assert_eq!(overview(&world, "").blocker, Some(Blocker::Merging));
    fs::remove_file(world.mac.join(".git/MERGE_HEAD")).unwrap();
    world.git(&["branch", "--unset-upstream"]);
    let local = overview(&world, "");
    assert_eq!((local.upstream, local.unpushed), (None, None));
    world.git(&["config", "--unset", "user.name"]);
    let unnamed = overview(&world, "");
    assert_eq!(unnamed.blocker, Some(Blocker::NoIdentity));
    assert_eq!((unnamed.identity, unnamed.last), (None, None));

    let empty = World::bare();
    empty.write("sub/a.md", "a\n");
    empty.write("outside.md", "o\n");
    let overview = overview(&empty, "sub");
    assert_eq!(overview.changes.len(), 1);
    assert_eq!(overview.changes[0].path, "a.md");
    assert_eq!(overview.changes[0].lines, Some((1, 0)));
    assert_eq!(overview.unpushed, Some(0));
}

#[test]
fn stays_quick_and_bounded_with_thousands_of_files() {
    let world = World::new();
    for i in 0..5000 {
        world.write(&format!("d{}/note {i}.md", i % 50), &format!("note {i}\n"));
    }
    let time = |what: &str| {
        let started = Instant::now();
        let overview = overview(&world, "");
        let took = started.elapsed();
        eprintln!("summary, {what}: {took:?}, {} changes", overview.total);
        (overview, took)
    };
    let (first, took) = time("5000 new files");
    assert_eq!((first.total, first.changes.len()), (5000, 500));
    assert_eq!(first.changes[0].lines, None);
    assert!(took < Duration::from_secs(10));
    let started = Instant::now();
    assert_eq!(world.run().end, End::Pushed);
    eprintln!("run, 5000 new files: {:?}", started.elapsed());
    let (_, took) = time("5000 files, none changed");
    assert!(took < Duration::from_secs(3));
    for i in 0..20 {
        world.write(&format!("d{}/note {i}.md", i % 50), "changed\n");
    }
    let (some, took) = time("5000 files, 20 changed");
    assert_eq!(some.total, 20);
    assert_eq!(some.changes[0].lines, Some((1, 1)));
    assert!(took < Duration::from_secs(3));
    let started = Instant::now();
    assert_eq!(world.run().end, End::Pushed);
    eprintln!("run, 5000 files, 20 changed: {:?}", started.elapsed());
}

fn command(world: &World, args: &[&str]) -> CommandBackup {
    CommandBackup::new(
        world.engine(),
        args.iter().map(|a| (*a).to_owned()).collect(),
    )
}

fn run(backup: &CommandBackup, request: &Request) -> super::super::Report {
    backup.run(OpenNotes::saved::<()>(Ok(())).unwrap(), request)
}

#[test]
fn a_command_runs_without_a_shell_in_the_folder() {
    let world = World::new();
    let job = world.script(
        "job",
        "printf '%s\\n' \"$PWD\" \"${HIBI_BACKUP_MESSAGE-unset}\" \"$@\" > \"$HOME/ran\"",
    );
    let backup = command(&world, &[job.to_str().unwrap(), "a b", "$HOME;", "*"]);
    let ran = |message: Option<&str>| {
        let request = Request {
            message: message.map(str::to_owned),
            ..Request::default()
        };
        assert_eq!(run(&backup, &request).end, End::CommandDone);
        fs::read_to_string(world.home().join("ran")).unwrap()
    };
    let folder = world.mac.canonicalize().unwrap().display().to_string();
    assert_eq!(
        ran(Some("-n 'trip'")),
        format!("{folder}\n-n 'trip'\na b\n$HOME;\n*\n")
    );
    assert_eq!(ran(None), format!("{folder}\nunset\na b\n$HOME;\n*\n"));

    let scheduled = Request {
        trigger: Trigger::Scheduled,
        ..Request::default()
    };
    assert_eq!(run(&backup, &scheduled).end, End::NotDue);
    let gone = command(&world, &["hibi-no-such-program"]);
    assert_eq!(
        run(&gone, &Request::default()).end,
        End::Failed(Failure::ProgramNotFound("hibi-no-such-program".into()))
    );
    // A bare name is never looked for in the workspace.
    super::script(&world.mac.join("hibi-planted"), "exit 0");
    let planted = command(&world, &["hibi-planted"]);
    assert!(matches!(
        run(&planted, &Request::default()).end,
        End::Failed(_)
    ));
}

#[test]
fn a_commands_status_says_how_it_went() {
    let world = World::new();
    let status = |result: &str, reason: &str, then: &str| {
        world.script(
            "job",
            &format!(
                "printf '{{\"version\":1,\"by\":\"weft\",\"finished\":%s,\"result\":\"{result}\",\
                 \"reason\":\"{reason}\",\"message\":\"said\"}}' \"$(date +%s)\" \
                 > .git/hibi-backup.json\n{then}"
            ),
        )
    };
    let job = world.home().join("job");
    let backup = command(&world, &[job.to_str().unwrap()]);
    for (result, reason, then, end) in [
        ("ok", "", "git commit -q --allow-empty -m x", End::Pushed),
        ("nothing", "", "", End::Nothing),
        (
            "not-pushed",
            "offline",
            "exit 1",
            End::NotPushed(PushProblem::Offline),
        ),
        ("conflict", "", "exit 1", End::Conflict(Vec::new())),
        (
            "failed",
            "",
            "exit 1",
            End::Failed(Failure::Command("said".into())),
        ),
        (
            "ok",
            "",
            "echo boom >&2; exit 3",
            End::Failed(Failure::Command("boom".into())),
        ),
    ] {
        status(result, reason, then);
        let report = run(&backup, &Request::default());
        assert_eq!(report.end, end, "{result}");
        assert_eq!(report.committed.is_some(), then.starts_with("git"));
    }
    // An old status says nothing about this run.
    world.script("job", "echo nope >&2; exit 1");
    let old = world.mac.join(".git/hibi-backup.json");
    write(
        &old,
        "{\"version\":1,\"by\":\"weft\",\"finished\":5,\"result\":\"ok\"}",
    );
    assert_eq!(
        run(&backup, &Request::default()).end,
        End::Failed(Failure::Command("nope".into()))
    );
}

#[test]
fn a_command_that_hangs_is_stopped_with_its_children() {
    let world = World::new();
    let survivor = world.home().join("survivor");
    let job = world.script(
        "job",
        &format!("(sleep 2; touch '{}') &\nsleep 60", survivor.display()),
    );
    let mut backup = command(&world, &[job.to_str().unwrap()]);
    backup.limit = Duration::from_millis(400);
    let started = Instant::now();
    assert_eq!(
        run(&backup, &Request::default()).end,
        End::Failed(Failure::TimedOut)
    );
    assert!(started.elapsed() < Duration::from_secs(20));
    std::thread::sleep(Duration::from_secs(3));
    assert!(!survivor.exists());
}
