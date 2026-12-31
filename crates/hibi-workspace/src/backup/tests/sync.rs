//! Pushing, merging what another computer pushed, and remotes that don't cooperate.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use super::super::{Cancel, End, Failure, PushProblem, Request, StatusResult};
use super::{World, back_up, write};

#[test]
fn a_rejected_push_merges_and_pushes_again() {
    let world = World::new();
    // Settings that would stash, refuse or rewrite must not change what happens.
    for (key, value) in [
        ("merge.autostash", "true"),
        ("merge.ff", "false"),
        ("pull.rebase", "true"),
        ("push.default", "matching"),
        ("remote.origin.push", "+refs/heads/*:refs/heads/*"),
    ] {
        world.git(&["config", key, value]);
    }
    world.git(&["branch", "old", "HEAD"]);
    world.elsewhere(&[("note.md", "ONE\ntwo\nthree\n"), ("theirs.md", "t")]);
    world.write("note.md", "one\ntwo\nTHREE\n");
    world.write("mine.md", "m");
    let report = world.run();
    assert_eq!(report.end, End::Pushed, "{report:?}");
    assert!(report.merged);
    assert_eq!(world.read("note.md"), "ONE\ntwo\nTHREE\n");
    assert_eq!(world.read("theirs.md"), "t");
    assert_eq!(world.read("mine.md"), "m");
    assert_eq!(world.head(), world.remote_head());
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    let subject = world.git(&["log", "-1", "--format=%s|%an|%cn"]);
    assert_eq!(
        subject,
        "Merge remote-tracking branch 'origin/main'|Hibi Backup|Hibi Backup"
    );
    assert_eq!(
        world
            .git(&["rev-list", "--parents", "-1", "HEAD"])
            .split(' ')
            .count(),
        3
    );
    assert_eq!(
        world.remote_git(&["branch", "--format=%(refname:short)"]),
        "main"
    );
    assert_eq!(world.git(&["stash", "list"]), "");
    world.assert_tidy();
}

#[test]
fn a_conflict_merges_nothing() {
    let world = World::new();
    world.write(".gitignore", "*.log\n");
    assert_eq!(world.run().end, End::Pushed);
    world.elsewhere(&[("note.md", "theirs\ntwo\nthree\n"), ("new.md", "theirs")]);
    world.write("note.md", "mine\ntwo\nthree\n");
    world.write("x.log", "ignored");
    let report = world.run();
    assert_eq!(
        report.end,
        End::Conflict(vec!["note.md".into()]),
        "{report:?}"
    );
    assert!(report.committed.is_some());
    assert!(!report.merged);
    assert_eq!(world.read("note.md"), "mine\ntwo\nthree\n");
    assert!(!world.mac.join("new.md").exists());
    assert_eq!(world.head(), report.committed.unwrap());
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    assert_eq!(
        world.engine().status().unwrap().result,
        Some(StatusResult::Conflict)
    );
    world.assert_tidy();
    // Again, the same: nothing builds up.
    let head = world.head();
    assert!(matches!(world.run().end, End::Conflict(_)));
    assert_eq!(world.head(), head);
}

/// The other computer's files arrive while something uncommitted is in the way.
fn in_the_way(name: &str, mine: &str, setup: impl Fn(&World)) {
    let world = World::new();
    setup(&world);
    world.elsewhere(&[(name, "theirs\n")]);
    // Appears once the commit is made, as a save during the run would.
    world.hook(
        "post-commit",
        &format!("printf '{mine}' > '{}'", world.mac.join(name).display()),
    );
    world.write("mine.md", "m");
    let report = world.run();
    assert_eq!(
        report.end,
        End::NotPushed(PushProblem::LocalChanges(vec![name.into()])),
        "{name}: {report:?}"
    );
    assert_eq!(world.read(name), mine, "{name}");
    assert!(!report.merged);
    world.assert_tidy();
    assert_eq!(world.head(), report.committed.unwrap());
}

#[test]
fn nothing_in_the_way_of_a_merge_is_overwritten() {
    in_the_way("untracked.md", "mine", |_| {});
    in_the_way("x.log", "mine", |world| {
        world.write(".gitignore", "*.log\n");
        assert_eq!(world.run().end, End::Pushed);
        // The other computer adds it despite the rule.
        world.elsewhere(&[(".gitignore", "")]);
    });
    in_the_way("note.md", "saved during the run", |_| {});
    in_the_way("flagged.md", "mine", |world| {
        world.write("flagged.md", "base\n");
        assert_eq!(world.run().end, End::Pushed);
        world.git(&["update-index", "--assume-unchanged", "flagged.md"]);
    });
}

#[test]
fn a_folder_that_cannot_be_written_stops_the_whole_merge() {
    let world = World::new();
    world.write("locked/a.md", "a\n");
    assert_eq!(world.run().end, End::Pushed);
    world.elsewhere(&[("locked/a.md", "theirs\n"), ("aaa.md", "first in order")]);
    world.write("mine.md", "m");
    let mode = |mode| {
        fs::set_permissions(world.mac.join("locked"), fs::Permissions::from_mode(mode)).unwrap()
    };
    mode(0o555);
    let report = world.run();
    mode(0o755);
    assert_eq!(
        report.end,
        End::NotPushed(PushProblem::LocalChanges(vec!["locked/a.md".into()]))
    );
    assert!(!world.mac.join("aaa.md").exists());
    assert_eq!(world.read("locked/a.md"), "a\n");
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    assert_eq!(world.run().end, End::Pushed);
    assert_eq!(world.read("locked/a.md"), "theirs\n");
}

#[test]
fn names_that_differ_only_in_case_are_a_conflict_not_an_overwrite() {
    let world = World::new();
    if world.git(&["config", "core.ignorecase"]) != "true" {
        return;
    }
    // The other computer's disk tells case apart: build its commit without files.
    let (tree, parent) = {
        let blob = {
            write(&world.home().join("blob"), "theirs\n");
            world.other_git(&["hash-object", "-w", "--", "../blob"])
        };
        world.other_git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            "100644",
            &blob,
            "NOTE.md",
        ]);
        (
            world.other_git(&["write-tree"]),
            world.other_git(&["rev-parse", "HEAD"]),
        )
    };
    let commit = world.other_git(&["commit-tree", &tree, "-p", &parent, "-m", "case"]);
    world.other_git(&["push", "-q", "origin", &format!("{commit}:refs/heads/main")]);
    world.write("mine.md", "m");
    let report = world.run();
    let End::Conflict(files) = &report.end else {
        panic!("{report:?}");
    };
    // Either spelling of the clashing name.
    assert!(
        files.iter().all(|f| f.eq_ignore_ascii_case("note.md")),
        "{files:?}"
    );
    assert_eq!(world.read("note.md"), "one\ntwo\nthree\n");
    world.assert_tidy();
}

#[test]
fn a_remote_rename_by_case_and_a_delete_merge() {
    let world = World::new();
    world.write("gone.md", "g");
    assert_eq!(world.run().end, End::Pushed);
    world.other_git(&["pull", "-q"]);
    world.other_git(&["mv", "-f", "note.md", "Note.md"]);
    world.other_git(&["rm", "-q", "gone.md"]);
    world.other_git(&["commit", "-qm", "rename"]);
    world.other_git(&["push", "-q"]);
    world.write("mine.md", "m");
    let report = world.run();
    assert_eq!(report.end, End::Pushed, "{report:?}");
    let tree = world.tree();
    assert_eq!(tree.keys().collect::<Vec<_>>(), ["Note.md", "mine.md"]);
    assert_eq!(tree["Note.md"].1, b"one\ntwo\nthree\n");
    assert_eq!(world.git(&["status", "--porcelain"]), "");
}

#[test]
fn merge_hooks_and_signing_run() {
    let world = World::new();
    let log = world.home().join("log");
    for hook in ["pre-merge-commit", "commit-msg", "post-merge"] {
        world.hook(hook, &format!("echo {hook} >> '{}'", log.display()));
    }
    world.elsewhere(&[("theirs.md", "t")]);
    world.write("mine.md", "m");
    assert_eq!(world.run().end, End::Pushed);
    let ran = fs::read_to_string(&log).unwrap();
    assert_eq!(
        ran,
        "commit-msg\npre-merge-commit\ncommit-msg\npost-merge\n"
    );

    // A hook that refuses the merge leaves only the commit.
    world.hook("pre-merge-commit", "echo not today >&2; exit 1");
    world.elsewhere(&[("more.md", "t")]);
    world.write("mine.md", "m2");
    let report = world.run();
    assert_eq!(report.end, End::Failed(Failure::Commit("not today".into())));
    assert!(report.committed.is_some());
    assert!(!world.mac.join("more.md").exists());
    world.assert_tidy();
    fs::remove_file(world.mac.join(".git/hooks/pre-merge-commit")).unwrap();

    // A signer that signs commits but not merges.
    let signer = world.script(
        "signer",
        "cat > \"$HOME/signed\"; grep -q '^parent' \"$HOME/signed\" || exit 1
         [ $(grep -c '^parent' \"$HOME/signed\") -lt 2 ] || { echo no key >&2; exit 1; }
         echo '[GNUPG:] SIG_CREATED ' >&2
         printf -- '-----BEGIN PGP SIGNATURE-----\\nx\\n-----END PGP SIGNATURE-----\\n'",
    );
    world.git(&["config", "commit.gpgsign", "true"]);
    world.git(&["config", "gpg.program", signer.to_str().unwrap()]);
    world.write("mine.md", "m3");
    let report = world.run();
    assert!(
        matches!(report.end, End::Failed(Failure::Signing(_))),
        "{report:?}"
    );
    assert!(!world.mac.join("more.md").exists());
    world.assert_tidy();
    world.git(&["config", "commit.gpgsign", "false"]);
    assert_eq!(world.run().end, End::Pushed);
    assert_eq!(world.read("more.md"), "t");
}

#[test]
fn remotes_that_fail_keep_the_commit() {
    let world = World::new();
    let attempt = |world: &World, text: &str| {
        world.write("note.md", text);
        let report = world.run();
        assert!(report.committed.is_some(), "{report:?}");
        assert_eq!(world.read("note.md"), text);
        world.assert_tidy();
        let status = world.engine().status().unwrap();
        assert_eq!(status.result, Some(StatusResult::NotPushed));
        match report.end {
            End::NotPushed(problem) => (problem, status.reason.unwrap()),
            end => panic!("{end:?}"),
        }
    };

    // It says no.
    let refuse = world.remote.join("hooks/pre-receive");
    super::script(&refuse, "echo full >&2; exit 1");
    let (problem, reason) = attempt(&world, "1");
    assert!(matches!(problem, PushProblem::Rejected(_)), "{problem:?}");
    assert_eq!(reason, "rejected");
    fs::remove_file(refuse).unwrap();

    // It is gone.
    let moved = world.home().join("moved.git");
    fs::rename(&world.remote, &moved).unwrap();
    let (problem, reason) = attempt(&world, "2");
    assert_eq!(
        (problem, reason.as_str()),
        (PushProblem::Missing, "missing")
    );
    fs::rename(&moved, &world.remote).unwrap();

    // Over SSH: unreachable, refused, and a connection that hangs.
    world.git(&[
        "remote",
        "set-url",
        "origin",
        "ssh://git@example.invalid/x.git",
    ]);
    let asked = world.home().join("ssh-args");
    let case = |body: &str, text: &str| {
        let ssh = world.script(
            "ssh",
            &format!("echo \"$@\" >> '{}'\n{body}", asked.display()),
        );
        world.git(&["config", "core.sshCommand", ssh.to_str().unwrap()]);
        attempt(&world, text).0
    };
    let offline = "echo 'ssh: Could not resolve hostname example.invalid' >&2; exit 255";
    assert_eq!(case(offline, "3"), PushProblem::Offline);
    let denied = "echo 'git@x: Permission denied (publickey).' >&2; exit 255";
    assert_eq!(case(denied, "4"), PushProblem::SignIn);
    assert!(
        fs::read_to_string(&asked)
            .unwrap()
            .contains("-o BatchMode=yes")
    );

    // The hung connection is stopped, along with what it started.
    let survivor = world.home().join("survivor");
    let ssh = world.script(
        "ssh",
        &format!("(sleep 3; touch '{}') &\nsleep 60", survivor.display()),
    );
    world.git(&["config", "core.sshCommand", ssh.to_str().unwrap()]);
    let mut engine = world.engine();
    engine.limits.network = Duration::from_millis(400);
    world.write("note.md", "5");
    let started = std::time::Instant::now();
    let report = back_up(&engine, &Request::default());
    assert_eq!(report.end, End::NotPushed(PushProblem::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(20));
    // Quitting stops the push at once.
    let dialled = world.home().join("dialled");
    let ssh = world.script("ssh", &format!("touch '{}'; sleep 60", dialled.display()));
    world.git(&["config", "core.sshCommand", ssh.to_str().unwrap()]);
    let cancel = Cancel::default();
    let request = Request {
        cancel: cancel.clone(),
        ..Request::default()
    };
    world.write("note.md", "6");
    let report = std::thread::scope(|scope| {
        let run = scope.spawn(|| back_up(&world.engine(), &request));
        while !dialled.exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        cancel.cancel();
        run.join().unwrap()
    });
    assert_eq!(report.end, End::NotPushed(PushProblem::Cancelled));
    std::thread::sleep(Duration::from_secs(4));
    assert!(!survivor.exists());

    // And once it is back, everything waiting goes.
    world.git(&["config", "--unset", "core.sshCommand"]);
    world.git(&[
        "remote",
        "set-url",
        "origin",
        world.remote.to_str().unwrap(),
    ]);
    assert_eq!(world.run().end, End::Pushed);
    assert_eq!(world.head(), world.remote_head());
}

#[test]
fn a_branch_without_an_upstream_is_saved_here() {
    let world = World::new();
    world.git(&["branch", "--unset-upstream"]);
    world.write("note.md", "local");
    let remote = world.remote_head();
    assert_eq!(world.run().end, End::Saved);
    assert_eq!(world.run().end, End::Nothing);
    assert_eq!(world.remote_head(), remote);
    // A renamed branch keeps pushing where it did.
    world.git(&["branch", "-u", "origin/main"]);
    world.git(&["branch", "-m", "renamed"]);
    assert_eq!(world.run().end, End::Pushed);
    assert_eq!(world.head(), world.remote_head());
}

/// A filter that can't finish stops the checkout part way, as a full disk would.
#[test]
fn a_merge_that_stops_part_way_is_put_back() {
    for (smudge, killed) in [("exit 1", false), ("kill -9 0", true)] {
        let world = World::new();
        world.write("a.md", "a\n");
        world.write("z.bin", "z\n");
        world.write(".gitattributes", "*.bin filter=broken\n");
        assert_eq!(world.run().end, End::Pushed);
        world.other_git(&["pull", "-q"]);
        world.other_git(&["rm", "-q", "note.md"]);
        world.elsewhere(&[
            ("a.md", "theirs\n"),
            ("new.md", "n\n"),
            ("z.bin", "theirs\n"),
        ]);
        world.git(&["config", "filter.broken.clean", "cat"]);
        let filter = world.script("smudge", smudge);
        world.git(&["config", "filter.broken.smudge", filter.to_str().unwrap()]);
        world.git(&["config", "filter.broken.required", "true"]);
        world.write("mine.md", "m\n");
        let before = world.tree();
        let report = world.run();
        assert!(
            matches!(report.end, End::NotPushed(_)),
            "{killed}: {report:?}"
        );
        assert_eq!(world.tree(), before, "{killed}");
        assert_eq!(world.head(), report.committed.unwrap());
        assert_eq!(world.git(&["status", "--porcelain"]), "");
        world.assert_tidy();
        world.git(&["config", "--unset", "filter.broken.smudge"]);
        world.git(&["config", "--unset", "filter.broken.required"]);
        assert_eq!(world.run().end, End::Pushed);
        assert_eq!(world.read("z.bin"), "theirs\n");
    }
}

/// As when the power goes while files are being written: nothing is left running to put them
/// back, so the next run does.
#[test]
fn a_run_killed_in_the_middle_of_writing_files_is_put_back() {
    let world = World::new();
    world.write("a.md", "a\n");
    world.write("z.bin", "z\n");
    world.write("run.sh", "#!/bin/sh\n");
    fs::set_permissions(world.mac.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("a.md", world.mac.join("link")).unwrap();
    world.write("vault/v.md", "v\n");
    world.write(".gitattributes", "*.bin filter=broken\n");
    assert_eq!(world.run().end, End::Pushed);
    world.other_git(&["pull", "-q"]);
    world.other_git(&["rm", "-q", "note.md", "run.sh", "link"]);
    world.elsewhere(&[
        ("a.md", "theirs\n"),
        ("new.md", "n\n"),
        ("z.bin", "theirs\n"),
    ]);
    world.git(&["config", "filter.broken.clean", "cat"]);
    let filter = world.script("smudge", "kill -9 $(cat \"$HOME/pid\"); kill -9 0");
    world.git(&["config", "filter.broken.smudge", filter.to_str().unwrap()]);
    world.git(&["config", "filter.broken.required", "true"]);
    world.write("mine.md", "m\n");
    let before = world.tree();
    let died = super::trouble::child(&world, "").output().unwrap();
    assert!(!died.status.success());
    assert_ne!(world.tree(), before, "the merge was under way");
    world.git(&["config", "--unset", "filter.broken.smudge"]);
    world.git(&["config", "--unset", "filter.broken.required"]);

    // Git may hold the lock on the branch or nothing at all, but never the index's.
    let report = world.run();
    assert_eq!(report.end, End::Pushed, "{report:?}");
    assert_eq!(report.committed, None, "{report:?}");
    assert_eq!(world.read("z.bin"), "theirs\n");
    assert_eq!(world.read("a.md"), "theirs\n");
    assert_eq!(world.read("mine.md"), "m\n");
    assert!(!world.mac.join("note.md").exists());
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    world.assert_tidy();
}

/// The branch had moved but the index not yet: outside a subfolder workspace a stale index
/// would undo the other computer's work at the next commit from a terminal.
#[test]
fn an_index_left_behind_by_a_merge_is_brought_up() {
    let world = World::new();
    world.write("vault/v.md", "v\n");
    world.write("outside.md", "o\n");
    assert_eq!(world.run().end, End::Pushed);
    world.elsewhere(&[("outside.md", "theirs\n")]);
    world.write("vault/v.md", "mine\n");
    let mac = world.mac.join("vault").canonicalize().unwrap();
    let mut child = super::trouble::child(&world, "publish-merge");
    child.env("HIBI_TEST_CHILD", &mac);
    child.env("HIBI_TEST_HOME", world.home());
    assert!(!child.output().unwrap().status.success());
    assert_ne!(world.git(&["status", "--porcelain"]), "");
    let engine = world.engine_in(&mac);
    assert_eq!(back_up(&engine, &Request::default()).end, End::Pushed);
    assert_eq!(world.read("outside.md"), "theirs\n");
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    world.assert_tidy();
}
