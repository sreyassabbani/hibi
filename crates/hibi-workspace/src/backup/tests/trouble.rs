//! Failing hooks, hung prompts, killed runs, two runs at once, and random histories.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::super::{Blocker, End, Failure, Request};
use super::{World, back_up, engine_at, write};

/// A commit that fails leaves files and index as they were, byte for byte.
fn fails(world: &World, engine: &super::Engine) -> Failure {
    world.write("note.md", "changed");
    world.write("new.md", "new");
    world.write("staged.md", "staged");
    world.git(&["add", "staged.md"]);
    let before = (world.head(), world.tree(), world.index());
    let report = back_up(engine, &Request::default());
    assert_eq!((world.head(), world.tree(), world.index()), before);
    assert_eq!(report.committed, None);
    world.assert_tidy();
    match report.end {
        End::Failed(failure) => failure,
        end => panic!("{end:?}"),
    }
}

#[test]
fn a_failing_hook_changes_nothing() {
    let world = World::new();
    world.hook("pre-commit", "echo trailing whitespace; exit 1");
    assert_eq!(
        fails(&world, &world.engine()),
        Failure::Commit("trailing whitespace".into())
    );
}

#[test]
fn a_hook_that_waits_forever_is_stopped() {
    let world = World::new();
    world.hook("pre-commit", "sleep 60");
    let mut engine = world.engine();
    engine.limits.commit = Duration::from_millis(500);
    let started = Instant::now();
    assert_eq!(fails(&world, &engine), Failure::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn signing_that_fails_or_waits_changes_nothing() {
    let world = World::new();
    world.git(&["config", "commit.gpgsign", "true"]);
    let refuse = world.script("refuse", "echo 'no pinentry' >&2; exit 2");
    world.git(&["config", "gpg.program", refuse.to_str().unwrap()]);
    assert!(matches!(
        fails(&world, &world.engine()),
        Failure::Signing(_)
    ));

    // Like an agent waiting on a dialog, holding our output open in another session.
    let hang = world.script("hang", "(sleep 30 &) ; sleep 60");
    world.git(&["config", "gpg.program", hang.to_str().unwrap()]);
    let mut engine = world.engine();
    engine.limits.commit = Duration::from_millis(500);
    let started = Instant::now();
    assert_eq!(fails(&world, &engine), Failure::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_hook_runs_as_in_a_terminal_and_may_add_files() {
    let world = World::new();
    world.hook(
        "pre-commit",
        "[ \"$GIT_TERMINAL_PROMPT\" = 0 ] || exit 1; echo made > made.md; git add made.md",
    );
    world.write("note.md", "changed");
    assert_eq!(world.run().end, End::Pushed);
    assert_eq!(world.committed("made.md"), "made");
    assert_eq!(world.git(&["status", "--porcelain"]), "");
}

#[test]
fn files_changing_during_a_run_are_backed_up_next_time() {
    let world = World::new();
    let note = world.mac.join("note.md");
    let later = world.mac.join("later.md");
    world.hook(
        "pre-commit",
        &format!(
            "printf later > '{}'; printf appeared > '{}'",
            note.display(),
            later.display()
        ),
    );
    world.write("note.md", "staged");
    assert_eq!(world.run().end, End::Pushed);
    assert_eq!(world.committed("note.md"), "staged");
    assert_eq!(world.read("note.md"), "later");
    assert_eq!(
        world.git(&["status", "--porcelain"]),
        " M note.md\n?? later.md"
    );
    fs::remove_file(world.mac.join(".git/hooks/pre-commit")).unwrap();
    assert_eq!(world.run().end, End::Pushed);
    assert_eq!(world.committed("note.md"), "later");
}

#[test]
fn a_commit_from_a_terminal_meanwhile_is_not_undone() {
    let world = World::new();
    world.write("vault/a.md", "a");
    world.write("code.rs", "1");
    assert_eq!(world.run().end, End::Pushed);
    world.write("vault/a.md", "a2");
    // Someone commits outside the folder while the hook runs.
    let once = world.home().join("once");
    world.hook(
        "pre-commit",
        &format!(
            "[ -e '{0}' ] && exit 0; touch '{0}'; unset GIT_INDEX_FILE\n\
             echo 2 > code.rs; git commit -qm terminal code.rs",
            once.display()
        ),
    );
    let engine = world.engine_in(&world.mac.join("vault"));
    // Ours would have put code.rs back, so it is taken back and made again.
    let report = back_up(&engine, &Request::default());
    assert_eq!(report.end, End::Pushed, "{report:?}");
    assert_eq!(world.committed("code.rs"), "2");
    assert_eq!(world.committed("vault/a.md"), "a2");
    let subjects = world.git(&["log", "-2", "--format=%s"]);
    assert!(subjects.ends_with("\nterminal"), "{subjects}");
    assert_eq!(world.git(&["status", "--porcelain"]), "");
}

/// Run by the tests below in a process of its own: does nothing otherwise.
#[test]
fn child_process() {
    let Some(mac) = std::env::var_os("HIBI_TEST_CHILD") else {
        return;
    };
    let mac = Path::new(&mac);
    if mac.parent().unwrap().join("gitconfig").exists() {
        fs::write(
            mac.parent().unwrap().join("pid"),
            std::process::id().to_string(),
        )
        .unwrap();
    }
    let home = std::env::var_os("HIBI_TEST_HOME");
    let home = home.as_deref().map_or(mac.parent().unwrap(), Path::new);
    let report = back_up(&engine_at(home, mac), &Request::default());
    println!("child ended: {:?}", report.end);
}

pub(super) fn child(world: &World, die_at: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "backup::tests::trouble::child_process",
            "--nocapture",
        ])
        .env("HIBI_TEST_CHILD", world.mac.canonicalize().unwrap())
        .env("HIBI_TEST_DIE_AT", die_at);
    command
}

fn killed_at(step: &str) {
    use std::os::unix::process::ExitStatusExt;
    let world = World::new();
    world.elsewhere(&[("theirs.md", "t")]);
    world.write("note.md", "mine");
    world.write("new.md", "n");
    let status = child(&world, step).output().unwrap().status;
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{step}");
    assert_eq!(world.read("note.md"), "mine", "{step}");
    assert_eq!(world.read("new.md"), "n", "{step}");
    assert!(!world.mac.join(".git/MERGE_HEAD").exists(), "{step}");

    let report = world.run();
    assert!(
        matches!(report.end, End::Pushed | End::Nothing),
        "{step}: {report:?}"
    );
    world.assert_tidy();
    assert_eq!(world.head(), world.remote_head(), "{step}");
    assert_eq!(world.git(&["status", "--porcelain"]), "", "{step}");
    assert_eq!(world.committed("note.md"), "mine", "{step}");
    assert_eq!(world.read("theirs.md"), "t", "{step}");
}

#[test]
fn a_run_killed_at_any_step_is_finished_by_the_next() {
    std::thread::scope(|scope| {
        for step in [
            "locked",
            "stage",
            "commit",
            "publish",
            "push",
            "fetch",
            "fast-forward",
            "publish-merge",
            "push-again",
        ] {
            scope.spawn(move || killed_at(step));
        }
    });
}

#[test]
fn git_killed_by_a_hook_is_recovered_from() {
    let world = World::new();
    // The whole group: git and the hook, as a crash would.
    world.hook("pre-commit", "kill -9 0");
    fails(&world, &world.engine());
    fs::remove_file(world.mac.join(".git/hooks/pre-commit")).unwrap();
    assert_eq!(world.run().end, End::Pushed);
}

#[test]
fn an_index_lock_left_behind_is_reported_not_removed() {
    let world = World::new();
    write(&world.mac.join(".git/index.lock"), "");
    world.write("note.md", "1");
    assert!(matches!(
        world.run().end,
        End::Blocked(Blocker::IndexLocked(_))
    ));
    assert!(world.mac.join(".git/index.lock").exists());
}

#[test]
fn two_runs_at_once_take_turns() {
    let world = World::new();
    world.hook("pre-commit", "sleep 0.3");
    world.write("note.md", "1");
    let reports = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..3).map(|_| scope.spawn(|| world.run())).collect();
        runs.into_iter()
            .map(|r| r.join().unwrap())
            .collect::<Vec<_>>()
    });
    let pushed = reports.iter().filter(|r| r.end == End::Pushed).count();
    let nothing = reports.iter().filter(|r| r.end == End::Nothing).count();
    assert_eq!((pushed, nothing), (1, 2), "{reports:?}");
    assert_eq!(world.git(&["rev-list", "--count", "HEAD"]), "2");

    // A scheduled one doesn't wait.
    world.write("note.md", "2");
    let git_dir = world.engine().git_dir().unwrap();
    let held = super::super::lock::Lock::acquire(&git_dir)
        .unwrap()
        .unwrap();
    fs::remove_file(git_dir.join("hibi-backup.json")).unwrap();
    assert_eq!(world.scheduled().end, End::Busy);
    let mut engine = world.engine();
    engine.limits.busy = Duration::from_millis(200);
    assert_eq!(back_up(&engine, &Request::default()).end, End::Busy);
    drop(held);

    // Two programs.
    for round in 0..3 {
        world.write("note.md", &format!("round {round}"));
        let mut other = child(&world, "").spawn().unwrap();
        let report = world.run();
        assert!(other.wait().unwrap().success());
        assert!(
            matches!(report.end, End::Pushed | End::Nothing),
            "{report:?}"
        );
        world.assert_tidy();
        assert_eq!(world.head(), world.remote_head());
        assert_eq!(world.committed("note.md"), format!("round {round}"));
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const FILES: [&str; 6] = ["a.md", "b.md", "dir/c.md", "dir/d e.md", "-f.md", "g.md"];
const LINES: usize = 9;

/// Changes one line, or makes or removes a file.
fn edit(random: &mut Random, root: &Path, stamp: &str) {
    let name = FILES[random.below(FILES.len())];
    let path = root.join(name);
    match fs::read_to_string(&path) {
        Ok(text) if random.below(8) > 0 => {
            let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
            let at = random.below(lines.len());
            lines[at] = format!("{stamp} line {at}");
            write(&path, &(lines.join("\n") + "\n"));
        }
        Ok(_) => fs::remove_file(path).unwrap(),
        Err(_) => {
            let text: String = (0..LINES).map(|i| format!("{stamp} line {i}\n")).collect();
            write(&path, &text);
        }
    }
}

/// The files of a commit.
fn files_of(world: &World, rev: &str) -> BTreeMap<String, String> {
    world
        .files_at(rev)
        .into_iter()
        .map(|name| {
            let text = world.git(&["cat-file", "blob", &format!("{rev}:{name}")]);
            (name, text)
        })
        .collect()
}

fn notes(world: &World) -> BTreeMap<String, String> {
    world
        .tree()
        .into_iter()
        .map(|(name, entry)| {
            (
                name,
                String::from_utf8(entry.1).unwrap().trim_end().to_owned(),
            )
        })
        .collect()
}

/// After every run each file is what the person last wrote, or a clean merge of that with what
/// came from the other computer, which Git itself checks.
fn random_history(seed: u64, rounds: usize) -> [usize; 4] {
    let world = World::new();
    let mut random = Random(seed);
    let mut seen = [0; 4];
    for round in 0..rounds {
        for i in 0..random.below(4) {
            edit(&mut random, &world.mac, &format!("mac {seed} {round} {i}"));
        }
        if random.below(2) == 0 {
            world.other_git(&["pull", "-q", "--no-rebase"]);
            for i in 0..1 + random.below(2) {
                edit(
                    &mut random,
                    &world.other,
                    &format!("other {seed} {round} {i}"),
                );
            }
            world.other_git(&["add", "-A"]);
            let (ok, _) = super::git_in(world.home(), &world.other, &["commit", "-qm", "o"]);
            if ok {
                world.other_git(&["push", "-q"]);
            }
        }
        // Something goes wrong, some of the time.
        let trouble = random.below(8);
        match trouble {
            0 => world.hook("pre-commit", "exit 1"),
            1 => world.hook("pre-merge-commit", "exit 1"),
            2 => drop(world.git(&["remote", "set-url", "origin", "/nowhere"])),
            3 => write(&world.mac.join(".git/index.lock"), ""),
            _ => {}
        }
        let wrote = notes(&world);
        let report = if trouble == 4 {
            let steps = [
                "stage",
                "commit",
                "publish",
                "fetch",
                "fast-forward",
                "publish-merge",
            ];
            child(&world, steps[random.below(steps.len())])
                .output()
                .unwrap();
            None
        } else {
            Some(world.run())
        };
        let why = format!("seed {seed}, round {round}: {report:?}");

        let now = notes(&world);
        if now != wrote {
            // Only a merge may change files: what is there is exactly its result.
            assert_eq!(now, files_of(&world, "HEAD"), "{why}");
            let line = world.git(&["rev-list", "--parents", "-1", "HEAD"]);
            let commits: Vec<&str> = line.split(' ').collect();
            if let [_, ours, theirs] = commits[..] {
                let tree = world.git(&["merge-tree", "--write-tree", ours, theirs]);
                assert_eq!(tree, world.git(&["rev-parse", "HEAD^{tree}"]), "{why}");
            }
            // And what was written went into it.
            let history = world.git(&["rev-list", "HEAD"]);
            assert!(
                history.lines().any(|rev| files_of(&world, rev) == wrote),
                "{why}"
            );
            seen[0] += 1;
        }
        if let Some(report) = &report
            && let Some(commit) = &report.committed
        {
            assert_eq!(files_of(&world, commit), wrote, "{why}");
            seen[1] += 1;
        }
        assert!(!world.mac.join(".git/MERGE_HEAD").exists(), "{why}");
        assert!(now.values().all(|text| !text.contains("<<<<<<<")), "{why}");
        match trouble {
            0 => fs::remove_file(world.mac.join(".git/hooks/pre-commit")).unwrap(),
            1 => fs::remove_file(world.mac.join(".git/hooks/pre-merge-commit")).unwrap(),
            2 => drop(world.git(&[
                "remote",
                "set-url",
                "origin",
                world.remote.to_str().unwrap(),
            ])),
            3 => fs::remove_file(world.mac.join(".git/index.lock")).unwrap(),
            4 => {}
            _ => world.assert_tidy(),
        }
        match report.map(|report| report.end) {
            Some(End::Conflict(_)) => {
                seen[2] += 1;
                // The person settles it by taking their own, to go on.
                world.git(&["merge", "-q", "-s", "ours", "--no-edit", "FETCH_HEAD"]);
            }
            Some(End::Pushed) => {
                seen[3] += 1;
                assert_eq!(world.head(), world.remote_head(), "{why}");
                assert_eq!(world.git(&["status", "--porcelain"]), "", "{why}");
            }
            _ => {}
        }
    }
    seen
}

#[test]
fn no_text_is_lost_in_random_histories() {
    // `HIBI_LONG=1` walks each history further.
    let rounds = if std::env::var_os("HIBI_LONG").is_some() {
        25
    } else {
        11
    };
    let totals = std::thread::scope(|scope| {
        let runs: Vec<_> = (1..=8u64)
            .map(|seed| scope.spawn(move || random_history(seed * 0x9e37_79b9, rounds)))
            .collect();
        runs.into_iter().fold([0; 4], |mut all, run| {
            for (total, n) in all.iter_mut().zip(run.join().unwrap()) {
                *total += n;
            }
            all
        })
    });
    eprintln!("merges, commits, conflicts, pushes: {totals:?}");
    assert!(totals.iter().all(|&n| n > 5), "{totals:?}");
}
