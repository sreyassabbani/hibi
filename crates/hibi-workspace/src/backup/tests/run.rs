//! What a run commits, what it leaves alone, and the states that stop it.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use super::super::{
    Blocker, Cancel, CreateError, End, Identity, LeftOut, Request, Status, StatusResult, now,
};
use super::{EMAIL, NAME, World, back_up, script, write};
use crate::testing::TempDir;

fn pushed(world: &World) -> super::super::Report {
    let report = world.run();
    assert_eq!(report.end, End::Pushed, "{report:?}");
    assert_eq!(world.head(), world.remote_head());
    world.assert_tidy();
    report
}

#[test]
fn commits_and_pushes_as_the_repository_and_writes_the_status() {
    let world = World::new();
    world.write("note.md", "one\ntwo\nthree\nfour\n");
    world.write("sub/new.md", "new\n");
    let before = world.tree();
    let report = pushed(&world);
    assert_eq!(world.tree(), before);
    assert_eq!(report.committed, Some(world.head()));
    let log = world.git(&["log", "-1", "--format=%an <%ae>|%cn <%ce>|%s|%b"]);
    let who = format!("{NAME} <{EMAIL}>");
    let parts: Vec<&str> = log.splitn(4, '|').collect();
    assert_eq!(parts[..2], [who.as_str(), who.as_str()]);
    let stamp = parts[2].strip_prefix("vault backup: ").unwrap();
    assert!(jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M:%S", stamp).is_ok());
    assert_eq!(parts[3].trim(), "Affected files:\nnote.md\nsub/new.md");
    assert_eq!(world.git(&["status", "--porcelain"]), "");

    let status = world.engine().status().unwrap();
    assert_eq!(
        (status.by.as_str(), status.result),
        ("hibi", Some(StatusResult::Ok))
    );
    assert_eq!(status.next, Some(status.finished + 1800));
    assert!(status.started <= status.finished && status.finished <= now());

    // Nothing changed: no commit, and the period starts again.
    let head = world.head();
    let report = world.run();
    assert_eq!((report.end, report.committed), (End::Nothing, None));
    assert_eq!(world.head(), head);
    assert_eq!(
        world.engine().status().unwrap().result,
        Some(StatusResult::Nothing)
    );
}

#[test]
fn a_typed_message_is_the_subject() {
    let world = World::new();
    for message in ["-n --amend", "before the trip 🌿\n\n# not a comment"] {
        world.write("note.md", message);
        let request = Request {
            message: Some(message.to_owned()),
            ..Request::default()
        };
        assert_eq!(back_up(&world.engine(), &request).end, End::Pushed);
        let body = world.git(&["log", "-1", "--format=%B"]);
        assert!(body.starts_with(message), "{body}");
        assert!(body.contains("Affected files:\nnote.md"));
    }
}

#[test]
fn awkward_names_links_and_modes_arrive_as_they_are() {
    let world = World::new();
    let names = [
        "-dash.md",
        "--all",
        "line\nbreak.md",
        "tab\there.md",
        "\"quoted\" 'name'.md",
        "emoji 🌿 é.md",
        "glob [a]*?.md",
        ":(exclude)x.md",
        " spaced .md ",
        "#hash.md",
        "-dir/--in.md",
    ];
    for name in names {
        world.write(name, name);
    }
    symlink("note.md", world.mac.join("link")).unwrap();
    symlink("/nowhere/at/all", world.mac.join("dangling")).unwrap();
    symlink("-dir", world.mac.join("linked-folder")).unwrap();
    world.write("run.sh", "#!/bin/sh\n");
    fs::set_permissions(world.mac.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    let before = world.tree();
    pushed(&world);
    assert_eq!(world.tree(), before);
    for name in names {
        assert_eq!(world.committed(name), name.trim_end(), "{name:?}");
    }
    let modes = world.git(&["ls-files", "-s", "link", "run.sh", "linked-folder"]);
    assert!(
        modes.contains("120000") && modes.contains("100755"),
        "{modes}"
    );
    assert!(
        !world
            .files_at("HEAD")
            .iter()
            .any(|f| f.starts_with("linked-folder/"))
    );
    assert_eq!(world.git(&["status", "--porcelain"]), "");

    // Changing and deleting them works as well.
    for name in names {
        fs::remove_file(world.mac.join(name)).unwrap();
    }
    pushed(&world);
    assert_eq!(world.git(&["status", "--porcelain"]), "");
}

#[test]
fn a_folder_replaced_by_a_file_or_a_link_and_back() {
    let world = World::new();
    world.write("a/b.md", "b");
    world.write("c", "c");
    pushed(&world);
    fs::remove_dir_all(world.mac.join("a")).unwrap();
    fs::remove_file(world.mac.join("c")).unwrap();
    world.write("a", "now a file");
    world.write("c/d.md", "d");
    pushed(&world);
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    // A folder moved away and linked from where it was.
    fs::rename(world.mac.join("c"), world.mac.join("moved")).unwrap();
    symlink("moved", world.mac.join("c")).unwrap();
    pushed(&world);
    let files = world.files_at("HEAD");
    assert!(files.contains(&"moved/d.md".into()) && !files.contains(&"c/d.md".into()));
}

#[test]
fn big_files_and_secrets_stay_out_and_stay_put() {
    let world = World::new();
    let mut engine = world.engine();
    engine.max_file = 100;
    world.write("big.bin", &"x".repeat(101));
    world.write("fits.md", &"y".repeat(100));
    world.write(".env", "TOKEN=1\n");
    world.write("sub/id_rsa", "key");
    world.write("staged-secret.env", "A=1\n");
    world.write("staged-big.bin", &"z".repeat(200));
    world.git(&["add", "staged-secret.env", "staged-big.bin"]);
    let before = world.tree();

    let report = back_up(&engine, &Request::default());
    assert_eq!(report.end, End::Pushed, "{report:?}");
    assert_eq!(
        report.left_out,
        [
            (".env".into(), LeftOut::Secret),
            ("big.bin".into(), LeftOut::TooLarge),
            ("staged-big.bin".into(), LeftOut::TooLarge),
            ("staged-secret.env".into(), LeftOut::Secret),
            ("sub/id_rsa".into(), LeftOut::Secret),
        ]
    );
    assert_eq!(world.tree(), before);
    assert_eq!(world.files_at("HEAD"), ["fits.md", "note.md"]);
    // What a person had staged stays staged.
    let staged = world.git(&["diff", "--cached", "--name-only"]);
    assert_eq!(staged, "staged-big.bin\nstaged-secret.env");

    // Backed up on purpose, and from then on as any file.
    let request = Request {
        include: vec![".env".into(), "big.bin".into()],
        ..Request::default()
    };
    assert_eq!(back_up(&engine, &request).end, End::Pushed);
    assert_eq!(world.files_at("HEAD"), [".env", "fits.md", "note.md"]);
    world.write(".env", "TOKEN=2\n");
    assert_eq!(back_up(&engine, &Request::default()).end, End::Pushed);
    assert_eq!(world.committed(".env"), "TOKEN=2");

    // Moved, it is the same file that was backed up.
    fs::rename(world.mac.join(".env"), world.mac.join("sub/.env")).unwrap();
    assert_eq!(back_up(&engine, &Request::default()).end, End::Pushed);
    assert!(world.files_at("HEAD").contains(&"sub/.env".into()));

    // Already backed up but grown past the limit: the old copy stays, the new one waits.
    world.write("fits.md", &"y".repeat(150));
    let report = back_up(&engine, &Request::default());
    assert!(
        report
            .left_out
            .contains(&("fits.md".into(), LeftOut::TooLarge))
    );
    assert_eq!(world.committed("fits.md"), "y".repeat(100));
    assert_eq!(world.read("fits.md"), "y".repeat(150));
    // A big one that only moves is no new weight on the remote.
    world.write("fits.md", &"y".repeat(100));
    world.write("heavy.md", &"w".repeat(500));
    assert_eq!(world.run().end, End::Pushed);
    fs::rename(world.mac.join("heavy.md"), world.mac.join("moved-heavy.md")).unwrap();
    assert_eq!(back_up(&engine, &Request::default()).end, End::Pushed);
    assert!(world.files_at("HEAD").contains(&"moved-heavy.md".into()));
    assert!(!world.files_at("HEAD").contains(&"heavy.md".into()));
}

#[test]
fn ignored_nested_unreadable_and_half_written_files() {
    let world = World::new();
    world.write(".gitignore", "*.log\n");
    world.write("kept.log", "tracked before it was ignored");
    world.git(&["add", "-f", "kept.log"]);
    world.git(&["commit", "-q", "-m", "log"]);
    world.write("kept.log", "and still backed up");
    world.write("debug.log", "ignored");
    world.write("inner/a.md", "a");
    let (ok, _) = super::git_in(world.home(), &world.mac.join("inner"), &["init", "-q"]);
    assert!(ok);
    world.write(".note.md.123-4.tmp", "half a save");
    world.write("locked.md", "secret to us");
    fs::set_permissions(
        world.mac.join("locked.md"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let before = world.tree();
    let report = pushed(&world);
    assert_eq!(world.tree(), before);
    assert_eq!(
        report.left_out,
        [
            ("inner/".into(), LeftOut::Repository),
            ("locked.md".into(), LeftOut::Unreadable),
        ]
    );
    assert_eq!(
        world.files_at("HEAD"),
        [".gitignore", "kept.log", "note.md"]
    );

    // A folder that can't be read is not a folder that was emptied.
    world.write("dir/a.md", "a");
    pushed(&world);
    fs::set_permissions(world.mac.join("dir"), fs::Permissions::from_mode(0o000)).unwrap();
    let report = world.run();
    fs::set_permissions(world.mac.join("dir"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        world.files_at("HEAD").contains(&"dir/a.md".into()),
        "{report:?}"
    );
}

#[test]
fn a_submodule_is_not_entered_or_moved() {
    let world = World::new();
    let inner = TempDir::new();
    let git = |args: &[&str]| {
        let (ok, said) = super::git_in(world.home(), inner.path(), args);
        assert!(ok, "{said}");
    };
    git(&["init", "-q"]);
    inner.write("x.md", "x");
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "x"]);
    let url = inner.path().to_str().unwrap();
    world.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        url,
        "mod",
    ]);
    world.git(&["commit", "-q", "-m", "add module"]);
    let pinned = world.git(&["rev-parse", "HEAD:mod"]);
    world.write("mod/x.md", "changed inside");
    let (ok, _) = super::git_in(
        world.home(),
        &world.mac.join("mod"),
        &[
            "-c",
            "user.name=a",
            "-c",
            "user.email=a@b",
            "commit",
            "-qam",
            "in",
        ],
    );
    assert!(ok);
    world.write("note.md", "changed");
    let report = pushed(&world);
    assert_eq!(report.left_out, [("mod".into(), LeftOut::Repository)]);
    assert_eq!(world.git(&["rev-parse", "HEAD:mod"]), pinned);
}

#[test]
fn a_subfolder_leaves_the_rest_of_the_repository_alone() {
    let world = World::new();
    world.write("vault/a.md", "a");
    world.write("code/x.rs", "x");
    world.write("code/y.rs", "y");
    pushed(&world);
    // Staged, partly staged, deleted and untracked outside; changes inside.
    world.write("code/x.rs", "staged");
    world.git(&["add", "code/x.rs"]);
    world.write("code/x.rs", "and more");
    world.git(&["rm", "-q", "code/y.rs"]);
    world.write("code/new.rs", "untracked");
    world.write("staged-new.txt", "staged");
    world.git(&["add", "staged-new.txt"]);
    world.write("vault/a.md", "a2");
    world.write("vault/b.md", "b");
    let outside = |world: &World| {
        (
            world.git(&["diff", "--cached", "--", ".", ":(exclude)vault"]),
            world.git(&["status", "--porcelain", "--", "code", "staged-new.txt"]),
        )
    };
    let (before, tree) = (outside(&world), world.tree());

    let vault = world.engine_in(&world.mac.join("vault"));
    let report = back_up(&vault, &Request::default());
    assert_eq!(report.end, End::Pushed, "{report:?}");
    assert_eq!(outside(&world), before);
    assert_eq!(world.tree(), tree);
    assert_eq!(
        world.git(&["diff", "HEAD^", "--name-only", "HEAD"]),
        "vault/a.md\nvault/b.md"
    );
    assert_eq!(world.git(&["status", "--porcelain", "--", "vault"]), "");
    world.assert_tidy();

    // An ignored folder has no backups of its own.
    world.write(".gitignore", "private/\n");
    world.write("private/p.md", "p");
    let report = back_up(
        &world.engine_in(&world.mac.join("private")),
        &Request::default(),
    );
    assert_eq!(report.end, End::Blocked(Blocker::NotARepository));
}

#[test]
fn renames_that_only_change_case_are_backed_up() {
    let world = World::new();
    if world.git(&["config", "core.ignorecase"]) != "true" {
        return;
    }
    world.write("Folder/kite.md", "kite\n");
    world.write("Folder/other.md", "other\n");
    pushed(&world);
    fs::rename(world.mac.join("note.md"), world.mac.join("Note.md")).unwrap();
    fs::rename(world.mac.join("Folder"), world.mac.join("folder")).unwrap();
    fs::rename(
        world.mac.join("folder/kite.md"),
        world.mac.join("folder/Kite.md"),
    )
    .unwrap();
    let before = world.tree();
    let report = pushed(&world);
    assert!(report.committed.is_some());
    assert_eq!(world.tree(), before);
    assert_eq!(
        world.files_at("HEAD"),
        ["Note.md", "folder/Kite.md", "folder/other.md"]
    );
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    assert_eq!(
        world.git(&["ls-files"]),
        "Note.md\nfolder/Kite.md\nfolder/other.md"
    );
    assert_eq!(world.run().end, End::Nothing);
}

#[test]
fn states_a_person_must_settle_stop_the_run() {
    let world = World::new();
    world.write("note.md", "changed\n");
    let blocked = |blocker: Blocker| {
        let (head, tree, index) = (world.head(), world.tree(), world.index());
        let report = world.run();
        assert_eq!(report.end, End::Blocked(blocker.clone()));
        assert_eq!(
            (world.head(), world.tree(), world.index()),
            (head, tree, index),
            "{blocker:?}"
        );
        assert!(!world.mac.join(".git/hibi-backup.lock").exists());
        let status = world.engine().status().unwrap();
        assert_eq!(status.result, Some(StatusResult::Failed), "{blocker:?}");
    };
    let marker = |name: &str, blocker: Blocker| {
        let path = world.mac.join(".git").join(name);
        write(&path, &world.head());
        blocked(blocker);
        fs::remove_file(path).unwrap();
    };
    marker("MERGE_HEAD", Blocker::Merging);
    marker("rebase-merge/x", Blocker::Rebasing);
    fs::remove_dir_all(world.mac.join(".git/rebase-merge")).unwrap();
    marker("CHERRY_PICK_HEAD", Blocker::CherryPicking);
    marker("REVERT_HEAD", Blocker::Reverting);
    marker("BISECT_LOG", Blocker::Bisecting);
    let lock = world.mac.canonicalize().unwrap().join(".git/index.lock");
    write(&lock, "");
    blocked(Blocker::IndexLocked(lock.clone()));
    fs::remove_file(lock).unwrap();
    world.git(&["checkout", "-q", "--detach"]);
    blocked(Blocker::DetachedHead);
    world.git(&["checkout", "-q", "main"]);

    // A conflicted stash leaves no merge under way, only marked files.
    world.git(&["stash", "-q"]);
    world.write("note.md", "other change\n");
    world.git(&["commit", "-qam", "other"]);
    let (ok, _) = world.try_git(&["stash", "pop", "-q"]);
    assert!(!ok);
    blocked(Blocker::Conflicted);
    assert!(world.read("note.md").contains("<<<<<<<"));
}

#[test]
fn only_the_repositorys_own_identity_is_used() {
    let world = World::new();
    world.git(&["config", "--unset", "user.email"]);
    world.write("note.md", "changed");
    let head = world.head();
    assert_eq!(world.run().end, End::Blocked(Blocker::NoIdentity));
    assert_eq!(world.head(), head);
    let engine = world.engine();
    assert_eq!(engine.identity(), None);
    let odd = Identity {
        name: "a\nb".into(),
        email: EMAIL.into(),
    };
    assert!(engine.set_identity(&odd).is_err());
    let identity = Identity {
        name: "Notes".into(),
        email: "notes@local.invalid".into(),
    };
    engine.set_identity(&identity).unwrap();
    assert_eq!(engine.identity(), Some(identity));
    // Neither variables nor `author.name` from elsewhere win over it.
    let config = world.home().join("gitconfig");
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str("[author]\n\tname = Someone\n[committer]\n\temail = some@one\n");
    fs::write(config, text).unwrap();
    let engine = engine.env("GIT_AUTHOR_NAME", "");
    let engine = engine
        .env("GIT_AUTHOR_NAME", "Notes")
        .env("GIT_COMMITTER_NAME", "Notes");
    assert_eq!(back_up(&engine, &Request::default()).end, End::Pushed);
    assert_eq!(
        world.git(&["log", "-1", "--format=%an %ae %cn %ce"]),
        "Notes notes@local.invalid Notes notes@local.invalid"
    );
}

#[test]
fn a_new_repository_and_an_empty_one() {
    let world = World::new();
    let plain = world.home().join("plain");
    write(&plain.join("a.md"), "a");
    let engine = world.engine_in(&plain);
    assert_eq!(
        back_up(&engine, &Request::default()).end,
        End::Blocked(Blocker::NotARepository)
    );
    engine.create_repository().unwrap();
    assert_eq!(
        engine.create_repository(),
        Err(CreateError::AlreadyRepository)
    );
    assert_eq!(
        back_up(&engine, &Request::default()).end,
        End::Blocked(Blocker::NoIdentity)
    );
    engine
        .set_identity(&Identity {
            name: NAME.into(),
            email: EMAIL.into(),
        })
        .unwrap();
    let report = back_up(&engine, &Request::default());
    assert_eq!(report.end, End::Saved);
    assert!(report.committed.is_some());
    let (_, status) = super::git_in(world.home(), &plain, &["status", "--porcelain"]);
    assert_eq!(status, "");

    // Cloned from an empty remote: the upstream is named but has nothing yet.
    let empty = World::bare();
    assert_eq!(empty.run().end, End::Nothing);
    empty.write("first.md", "1");
    assert_eq!(empty.run().end, End::Pushed);
    assert_eq!(empty.head(), empty.remote_head());

    let missing = world.engine_in(&world.home().join("not-there"));
    assert!(matches!(
        back_up(&missing, &Request::default()).end,
        End::Failed(_)
    ));
}

#[test]
fn worktrees_keep_their_own_state() {
    let world = World::new();
    world.git(&["worktree", "add", "-q", "-b", "side", "../tree"]);
    let tree = world.home().join("tree");
    write(&tree.join("side.md"), "s");
    let engine = world.engine_in(&tree);
    assert_eq!(back_up(&engine, &Request::default()).end, End::Saved);
    let git_dir = engine.git_dir().unwrap();
    assert!(git_dir.ends_with("worktrees/tree"), "{git_dir:?}");
    assert!(Status::read(&git_dir).is_some());
    assert_eq!(world.engine().status(), None);
    let (_, out) = super::git_in(world.home(), &tree, &["status", "--porcelain"]);
    assert_eq!(out, "");
}

#[test]
fn a_scheduled_run_waits_its_turn() {
    let world = World::new();
    world.write("note.md", "1");
    assert!(world.engine().due(now()));
    assert_eq!(world.scheduled().end, End::Pushed);
    world.write("note.md", "2");
    assert!(!world.engine().due(now()));
    assert_eq!(world.scheduled().end, End::NotDue);
    assert!(world.engine().due(now() + 1800));
    // The clock jumped back.
    assert!(world.engine().due(now() - 4000));
    // A shorter interval chosen since applies at once.
    assert!(world.engine().every(300).due(now()));
    // By hand it runs anyway, and starts the period again.
    assert_eq!(world.run().end, End::Pushed);

    let git_dir = world.engine().git_dir().unwrap();
    let mut status = world.engine().status().unwrap();
    status.by = "weft".into();
    status.next = Some(now() - 60);
    status.write(&git_dir).unwrap();
    world.write("note.md", "3");
    assert!(!world.engine().due(now()));
    assert_eq!(world.scheduled().end, End::OtherTool("weft".into()));
    // By hand, the other tool stays in charge and its period starts again.
    assert_eq!(world.run().end, End::Pushed);
    let after = world.engine().status().unwrap();
    assert_eq!(
        (after.by.as_str(), after.next),
        ("weft", Some(after.finished + 1800))
    );
    world.write("note.md", "4");
    // Silent for over two intervals, it no longer counts.
    status.next = Some(now() - 3601);
    status.write(&git_dir).unwrap();
    assert_eq!(world.scheduled().end, End::Pushed);
}

#[test]
fn cancelled_runs_do_not_push() {
    let world = World::new();
    world.write("note.md", "1");
    let cancel = Cancel::default();
    cancel.cancel();
    let request = Request {
        cancel,
        ..Request::default()
    };
    let head = world.head();
    assert_eq!(back_up(&world.engine(), &request).end, End::Cancelled);
    assert_eq!(world.head(), head);

    // Quit while committing: the commit finishes and the push waits.
    let started = world.home().join("committing");
    let go = world.home().join("go");
    script(
        &world.mac.join(".git/hooks/pre-commit"),
        &format!(
            "touch '{}'; while [ ! -e '{}' ]; do sleep 0.02; done",
            started.display(),
            go.display()
        ),
    );
    let cancel = Cancel::default();
    let request = Request {
        cancel: cancel.clone(),
        ..Request::default()
    };
    let remote = world.remote_head();
    let report = std::thread::scope(|scope| {
        let run = scope.spawn(|| back_up(&world.engine(), &request));
        while !started.exists() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        cancel.cancel();
        write(&go, "");
        run.join().unwrap()
    });
    assert_eq!(
        report.end,
        End::NotPushed(super::super::PushProblem::Cancelled)
    );
    assert!(report.committed.is_some());
    assert_eq!(world.remote_head(), remote);
    // Still owed, so the next launch runs it at once.
    let status = world.engine().status().unwrap();
    assert_eq!(status.next, Some(status.finished));
    world.assert_tidy();
    fs::remove_file(world.mac.join(".git/hooks/pre-commit")).unwrap();
    pushed(&world);
}

#[test]
fn the_first_commit_leaves_secrets_and_staged_files_right() {
    let world = World::bare();
    world.write("a.md", "a");
    world.write(".env", "x");
    world.git(&["add", ".env"]);
    let report = world.run();
    assert_eq!(report.end, End::Pushed, "{report:?}");
    assert_eq!(report.left_out, [(".env".into(), LeftOut::Secret)]);
    assert_eq!(world.files_at("HEAD"), ["a.md"]);
    assert_eq!(world.git(&["status", "--porcelain"]), "A  .env");
}

#[test]
fn a_backed_up_secret_renamed_by_case_and_edited_stays_backed_up() {
    let world = World::new();
    if world.git(&["config", "core.ignorecase"]) != "true" {
        return;
    }
    world.write("prod.env", "A=1\n");
    world.git(&["add", "prod.env"]);
    world.git(&["commit", "-qm", "on purpose"]);
    fs::rename(world.mac.join("prod.env"), world.mac.join("Prod.env")).unwrap();
    world.write("Prod.env", "A=2\n");
    let report = pushed(&world);
    assert_eq!(report.left_out, []);
    assert_eq!(world.files_at("HEAD"), ["Prod.env", "note.md"]);
}

#[test]
fn two_names_for_one_file_are_left_alone() {
    let world = World::new();
    if world.git(&["config", "core.ignorecase"]) != "true" {
        return;
    }
    // As committed on a disk that tells case apart.
    write(&world.home().join("blob"), "the other one\n");
    let blob = world.git(&["hash-object", "-w", "--", "../blob"]);
    world.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "100644",
        &blob,
        "NOTE.md",
    ]);
    world.git(&["commit", "-qm", "two names"]);
    world.write("note.md", "changed\n");
    world.write("new.md", "n\n");
    let report = world.run();
    assert_eq!(report.end, End::Pushed, "{report:?}");
    assert_eq!(world.committed("NOTE.md"), "the other one");
    assert_eq!(world.committed("note.md"), "one\ntwo\nthree");
    assert_eq!(world.read("note.md"), "changed\n");
    assert!(
        report
            .left_out
            .iter()
            .all(|(_, why)| *why == LeftOut::NameClash)
    );
    assert!(!report.left_out.is_empty());
}
