//! The `hibi-backup` program, run as launchd, cron or a person runs it: a process of its own
//! with almost nothing in its environment, over temporary repositories with a bare remote.

use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hibi_workspace::backup::{End, Engine, OpenNotes, Request, Status, Trigger};

const PROGRAM: &str = env!("CARGO_BIN_EXE_hibi-backup");

struct World {
    home: PathBuf,
}

/// What a run left behind.
struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

fn script(path: &Path, body: &str) {
    write(path, &format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn wait_for(path: &Path) {
    let started = Instant::now();
    while !path.exists() {
        assert!(started.elapsed() < Duration::from_secs(60), "{path:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl World {
    /// A home, a remote, the workspace (`mac`) with one pushed note, and another computer.
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let home = std::env::temp_dir().join(format!(
            "hibi-backup-cli-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&home).unwrap();
        let world = Self {
            home: home.canonicalize().unwrap(),
        };
        write(
            &world.home.join(".gitconfig"),
            "[init]\n\tdefaultBranch = main\n",
        );
        world.git(&world.home, &["init", "-q", "--bare", "remote.git"]);
        for (folder, name) in [("mac", "Hibi Backup"), ("other", "Other")] {
            world.git(&world.home, &["clone", "-q", "remote.git", folder]);
            let folder = world.home.join(folder);
            world.git(&folder, &["config", "user.name", name]);
            world.git(&folder, &["config", "user.email", "x@local.invalid"]);
        }
        world.write("note.md", "one\ntwo\nthree\n");
        world.git(&world.mac(), &["add", "-A"]);
        world.git(&world.mac(), &["commit", "-qm", "start"]);
        world.git(&world.mac(), &["push", "-qu", "origin", "main"]);
        world.git(&world.other(), &["pull", "-q"]);
        world
    }

    fn mac(&self) -> PathBuf {
        self.home.join("mac")
    }

    fn other(&self) -> PathBuf {
        self.home.join("other")
    }

    fn write(&self, name: &str, text: &str) {
        write(&self.mac().join(name), text);
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.mac().join(name)).unwrap()
    }

    fn git_at(&self, dir: &Path, args: &[&str], date: Option<u64>) -> String {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join("xdg"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_GLOBAL");
        if let Some(date) = date {
            let date = format!("@{date} +0000");
            command
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date);
        }
        let out = command.output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        self.git_at(dir, args, None)
    }

    fn head(&self) -> String {
        self.git(&self.mac(), &["rev-parse", "HEAD"])
    }

    fn remote_head(&self) -> String {
        self.git(&self.home.join("remote.git"), &["rev-parse", "main"])
    }

    fn elsewhere(&self, name: &str, text: &str) {
        self.git(&self.other(), &["pull", "-q"]);
        write(&self.other().join(name), text);
        self.git(&self.other(), &["add", "-A"]);
        self.git(&self.other(), &["commit", "-qm", "elsewhere"]);
        self.git(&self.other(), &["push", "-q"]);
    }

    fn status(&self) -> Status {
        Status::read(&self.mac().join(".git")).expect("a status")
    }

    fn overdue(&self) {
        let mut status = self.status();
        status.next = Some(now() - 1);
        status.write(&self.mac().join(".git")).unwrap();
    }

    fn hook(&self, body: &str) {
        script(&self.mac().join(".git/hooks/pre-commit"), body);
    }

    /// A hook that says it has started and waits to be let go.
    fn slow_commit(&self) -> (PathBuf, PathBuf) {
        let (started, go) = (self.home.join("started"), self.home.join("go"));
        self.hook(&format!(
            "touch '{}'; while [ ! -e '{}' ]; do sleep 0.02; done",
            started.display(),
            go.display()
        ));
        (started, go)
    }

    /// As launchd starts it: `HOME`, a short `PATH` and nothing else.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(PROGRAM);
        command
            .args(args)
            .current_dir(self.mac())
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, args: &[&str]) -> Ran {
        finish(self.command(args).spawn().unwrap())
    }

    /// Runs with `--notify` and an `osascript` that only writes down what it was given.
    fn notified(&self, args: &[&str]) -> (Ran, String) {
        let said = self.home.join("notified");
        script(
            &self.home.join("stub/osascript"),
            &format!("echo \"$7 | $8\" >> '{}'", said.display()),
        );
        let _ = fs::remove_file(&said);
        let mut command = self.command(args);
        command.arg("--notify").env(
            "PATH",
            format!("{}:/usr/bin:/bin", self.home.join("stub").display()),
        );
        let ran = finish(command.spawn().unwrap());
        (ran, fs::read_to_string(said).unwrap_or_default())
    }

    fn assert_tidy(&self) {
        for name in ["hibi-backup.lock", "index.lock", "hibi-backup.merge"] {
            assert!(!self.mac().join(".git").join(name).exists(), "{name}");
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn finish(mut child: Child) -> Ran {
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(started.elapsed() < Duration::from_secs(120), "it hangs");
        std::thread::sleep(Duration::from_millis(5));
    }
    let (mut out, mut err) = (String::new(), String::new());
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_string(&mut out).unwrap();
    }
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_string(&mut err).unwrap();
    }
    Ran {
        code: child.wait().unwrap().code(),
        out,
        err,
    }
}

fn signal(child: &Child, signal: libc::c_int) {
    // SAFETY: the child is not yet reaped, so the id is its own.
    assert_eq!(unsafe { libc::kill(child.id() as libc::pid_t, signal) }, 0);
}

#[test]
fn backs_up_now_and_says_what_it_did() {
    let world = World::new();
    world.write("note.md", "changed\n");
    world.write(".env", "x");
    let ran = world.run(&["-m", "before the trip"]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    assert!(
        ran.out
            .contains("Left out .env: looks like a password or key.")
    );
    assert!(ran.out.contains("Committed "), "{}", ran.out);
    assert!(ran.out.ends_with("Pushed.\n"), "{}", ran.out);
    assert_eq!(ran.err, "");
    assert_eq!(world.head(), world.remote_head());
    assert_eq!(
        world.git(&world.mac(), &["log", "-1", "--format=%s"]),
        "before the trip"
    );
    assert_eq!(world.status().by, "hibi-backup");
    // By a path, from elsewhere.
    let mac = world.mac();
    let ran = finish(
        world
            .command(&[mac.to_str().unwrap()])
            .current_dir(&world.home)
            .spawn()
            .unwrap(),
    );
    assert_eq!(ran.code, Some(0));
    assert!(ran.out.ends_with("Nothing to back up.\n"), "{}", ran.out);
    world.assert_tidy();
}

#[test]
fn due_is_silent_until_a_backup_is_due_and_logs_one_block_then() {
    let world = World::new();
    assert_eq!(world.run(&[]).code, Some(0));
    world.write("note.md", "later\n");
    let before = (world.head(), world.status());
    let ran = world.run(&["--due"]);
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (Some(0), "", "")
    );
    assert_eq!((world.head(), world.status()), before);
    world.overdue();
    let ran = world.run(&["--due"]);
    assert_eq!(ran.code, Some(0));
    let lines: Vec<&str> = ran.out.lines().collect();
    assert!(lines[0].starts_with("--- 20"), "{}", ran.out);
    assert_eq!(lines.last(), Some(&"Pushed."));
    assert_eq!(ran.err, "");
    assert_eq!(world.status().interval, 1800);
    // The interval chosen in Hibi is the one a job keeps.
    let mut status = world.status();
    status.interval = 900;
    status.next = Some(now() - 1);
    status.write(&world.mac().join(".git")).unwrap();
    assert_eq!(world.run(&["--due"]).code, Some(0));
    let status = world.status();
    assert_eq!(status.next, Some(status.finished + 900));
}

#[test]
fn two_at_once_take_turns() {
    let world = World::new();
    world.hook("sleep 0.5");
    world.write("note.md", "1\n");
    let first = world.command(&[]).spawn().unwrap();
    let second = world.command(&[]).spawn().unwrap();
    let ran = [finish(first), finish(second)];
    assert!(ran.iter().all(|ran| ran.code == Some(0)));
    let pushed = ran.iter().filter(|ran| ran.out.ends_with("Pushed.\n"));
    assert_eq!(pushed.count(), 1);
    assert_eq!(
        world.git(&world.mac(), &["rev-list", "--count", "HEAD"]),
        "2"
    );
    world.assert_tidy();

    // Two timers: one of them backs up, the other says nothing.
    world.write("note.md", "2\n");
    world.overdue();
    let first = world.command(&["--due"]).spawn().unwrap();
    let second = world.command(&["--due"]).spawn().unwrap();
    let ran = [finish(first), finish(second)];
    assert!(ran.iter().all(|ran| ran.code == Some(0)));
    assert_eq!(ran.iter().filter(|ran| !ran.out.is_empty()).count(), 1);
    assert_eq!(
        world.git(&world.mac(), &["rev-list", "--count", "HEAD"]),
        "3"
    );
    world.assert_tidy();
}

/// The app's engine, as `hibi-native` runs it.
fn app(world: &World, trigger: Trigger) -> End {
    let engine = Engine::new(world.mac())
        .env("HOME", &world.home)
        .env("XDG_CONFIG_HOME", world.home.join("xdg"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", world.home.join(".gitconfig"));
    let request = Request {
        trigger,
        ..Request::default()
    };
    engine
        .run(OpenNotes::saved::<()>(Ok(())).unwrap(), &request)
        .end
}

#[test]
fn it_and_the_app_never_run_at_once() {
    let world = World::new();
    let (started, go) = world.slow_commit();
    world.write("note.md", "1\n");
    std::thread::scope(|scope| {
        let running = scope.spawn(|| app(&world, Trigger::Manual));
        wait_for(&started);
        // A timer leaves at once; a person's run waits.
        let ran = world.run(&["--due"]);
        assert_eq!((ran.code, ran.out.as_str()), (Some(0), ""));
        let waiting = world.command(&[]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        fs::write(&go, "").unwrap();
        assert_eq!(running.join().unwrap(), End::Pushed);
        let ran = finish(waiting);
        assert!(ran.out.ends_with("Nothing to back up.\n"), "{}", ran.out);
    });

    // The other way round.
    fs::remove_file(&go).unwrap();
    fs::remove_file(&started).unwrap();
    world.write("note.md", "2\n");
    let job = world.command(&[]).spawn().unwrap();
    wait_for(&started);
    let engine_status = Status::read(&world.mac().join(".git"));
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| app(&world, Trigger::Manual));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(Status::read(&world.mac().join(".git")), engine_status);
        fs::write(&go, "").unwrap();
        assert_eq!(waiting.join().unwrap(), End::Nothing);
    });
    assert_eq!(finish(job).code, Some(0));
    assert_eq!(
        world.git(&world.mac(), &["rev-list", "--count", "HEAD"]),
        "3"
    );
    world.assert_tidy();
}

#[test]
fn a_signal_lets_the_commit_finish_and_releases_the_lock() {
    for (number, code) in [(libc::SIGTERM, 143), (libc::SIGINT, 130)] {
        let world = World::new();
        let (started, go) = world.slow_commit();
        world.write("note.md", "mine\n");
        let remote = world.remote_head();
        let job = world.command(&[]).spawn().unwrap();
        wait_for(&started);
        signal(&job, number);
        std::thread::sleep(Duration::from_millis(200));
        fs::write(&go, "").unwrap();
        let ran = finish(job);
        assert_eq!(ran.code, Some(code), "{} {}", ran.out, ran.err);
        assert_eq!(world.git(&world.mac(), &["show", "HEAD:note.md"]), "mine");
        assert_eq!(world.remote_head(), remote, "the network part is dropped");
        assert!(world.status().next.unwrap() <= now(), "still owed");
        world.assert_tidy();
    }
}

#[test]
fn a_signal_stops_a_push_that_hangs() {
    let world = World::new();
    let dialled = world.home.join("dialled");
    let ssh = world.home.join("ssh");
    script(&ssh, &format!("touch '{}'; sleep 60", dialled.display()));
    world.git(
        &world.mac(),
        &["config", "core.sshCommand", ssh.to_str().unwrap()],
    );
    world.git(
        &world.mac(),
        &["remote", "set-url", "origin", "ssh://git@example.invalid/x"],
    );
    world.write("note.md", "1\n");
    let job = world.command(&[]).spawn().unwrap();
    wait_for(&dialled);
    let asked = Instant::now();
    signal(&job, libc::SIGTERM);
    let ran = finish(job);
    assert!(asked.elapsed() < Duration::from_secs(10));
    assert_eq!(ran.code, Some(143), "{}", ran.err);
    world.assert_tidy();
}

#[test]
fn from_a_launchd_environment_it_signs_and_never_waits_for_an_answer() {
    let world = World::new();
    // Signing as the person's configuration says, with a key that needs no passphrase.
    let key = world.home.join("key");
    let made = Command::new("/usr/bin/ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(made.success());
    write(
        &world.home.join(".gitconfig"),
        &format!(
            "[commit]\n\tgpgsign = true\n[gpg]\n\tformat = ssh\n[user]\n\tsigningkey = {}\n",
            key.display()
        ),
    );
    world.write("note.md", "signed\n");
    let ran = world.run(&[]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    let commit = world.git(&world.mac(), &["cat-file", "commit", "HEAD"]);
    assert!(commit.contains("BEGIN SSH SIGNATURE"), "{commit}");

    // macOS's own SSH, against a port nothing listens on: it fails, and asks nothing.
    world.git(
        &world.mac(),
        &["remote", "set-url", "origin", "ssh://git@127.0.0.1:1/x"],
    );
    world.write("note.md", "offline\n");
    let started = Instant::now();
    let ran = world.run(&[]);
    assert_eq!(ran.code, Some(3), "{}", ran.err);
    assert!(
        ran.err.contains("the remote couldn’t be reached"),
        "{}",
        ran.err
    );
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn exit_codes_say_what_kind_of_trouble() {
    let world = World::new();
    for args in [
        &["--what"][..],
        &["a", "b"],
        &["--due", "--allow-deletions"],
    ] {
        let ran = world.run(args);
        assert_eq!(ran.code, Some(2), "{args:?}");
        assert!(ran.err.starts_with("hibi-backup: "), "{}", ran.err);
    }
    let help = world.run(&["--help"]);
    assert_eq!(help.code, Some(0));
    assert!(help.out.contains("--allow-deletions"));
    assert!(world.run(&["-V"]).out.starts_with("hibi-backup "));

    // Not a repository, or not there.
    fs::create_dir(world.home.join("plain")).unwrap();
    let plain = world.home.join("plain");
    let ran = world.run(&[plain.to_str().unwrap()]);
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (Some(6), "Not a Git repository.\n")
    );
    let ran = world.run(&["--due", plain.to_str().unwrap()]);
    assert_eq!(ran.code, Some(6));
    assert_eq!(world.run(&["/nowhere/at/all"]).code, Some(1));

    write(&world.mac().join(".git/MERGE_HEAD"), &world.head());
    assert_eq!(world.run(&[]).code, Some(6));
    fs::remove_file(world.mac().join(".git/MERGE_HEAD")).unwrap();

    world.write("note.md", "1\n");
    world.hook("echo no; exit 1");
    let ran = world.run(&[]);
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (Some(1), "The commit failed: no\n")
    );
    fs::remove_file(world.mac().join(".git/hooks/pre-commit")).unwrap();

    world.elsewhere("note.md", "theirs\n");
    let ran = world.run(&[]);
    assert_eq!(ran.code, Some(4), "{}", ran.err);
    assert!(ran.err.contains("note.md"));
    assert_eq!(world.read("note.md"), "1\n");
}

#[test]
fn a_mass_deletion_waits_for_a_person_to_agree() {
    let world = World::new();
    for i in 0..30 {
        world.write(&format!("{i}.md"), &format!("{i}\n"));
    }
    assert_eq!(world.run(&[]).code, Some(0));
    for i in 0..30 {
        fs::remove_file(world.mac().join(format!("{i}.md"))).unwrap();
    }
    let head = world.head();
    let ran = world.run(&[]);
    assert_eq!(ran.code, Some(5));
    assert!(ran.err.contains("30 files are gone"), "{}", ran.err);
    world.overdue();
    assert_eq!(world.run(&["--due"]).code, Some(5));
    assert_eq!(world.head(), head);
    assert_eq!(world.run(&["--allow-deletions"]).code, Some(0));
    assert_eq!(world.head(), world.remote_head());
    assert_ne!(world.head(), head);
}

#[test]
fn a_problem_is_notified_once_until_it_changes_or_clears() {
    let world = World::new();
    let remote = world.home.join("remote.git");
    let away = world.home.join("away.git");
    fs::rename(&remote, &away).unwrap();
    world.write("note.md", "1\n");
    let (ran, said) = world.notified(&[]);
    assert_eq!(ran.code, Some(3));
    assert_eq!(
        said,
        "Not pushed: the remote repository is gone. | Hibi backup: mac\n"
    );
    // The same problem, with and without something new to commit.
    assert_eq!(world.notified(&[]).1, "");
    world.write("note.md", "2\n");
    assert_eq!(world.notified(&[]).1, "");
    // Another one.
    write(&world.mac().join(".git/MERGE_HEAD"), &world.head());
    assert!(world.notified(&[]).1.starts_with("A merge is under way."));
    fs::remove_file(world.mac().join(".git/MERGE_HEAD")).unwrap();
    // Cleared, and back.
    fs::rename(&away, &remote).unwrap();
    assert_eq!(world.notified(&[]).1, "");
    fs::rename(&remote, &away).unwrap();
    world.write("note.md", "3\n");
    assert_ne!(world.notified(&[]).1, "");
    // Nothing is shown without the option, nor where there is no status to judge by.
    assert_eq!(world.notified(&["/nowhere"]).1, "");
}

#[test]
fn pull_brings_the_remote_in_even_with_nothing_to_push() {
    let world = World::new();
    world.elsewhere("theirs.md", "t\n");
    let ran = world.run(&["--pull"]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    assert!(ran.out.contains("Pulled changes from the remote."));
    assert_eq!(world.read("theirs.md"), "t\n");
    assert_eq!(world.head(), world.remote_head());

    // With something of its own, it commits, merges and pushes.
    world.elsewhere("theirs.md", "t2\n");
    world.write("mine.md", "m\n");
    let ran = world.run(&["--pull"]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    assert_eq!(world.read("theirs.md"), "t2\n");
    assert_eq!(world.head(), world.remote_head());

    // A conflict changes nothing.
    world.elsewhere("note.md", "theirs\n");
    world.write("note.md", "mine\n");
    assert_eq!(world.run(&["--pull"]).code, Some(4));
    assert_eq!(world.read("note.md"), "mine\n");
    world.assert_tidy();

    // Offline at login with nothing waiting is said, and not notified.
    let world = World::new();
    fs::rename(world.home.join("remote.git"), world.home.join("away")).unwrap();
    world.git(
        &world.mac(),
        &["remote", "set-url", "origin", "ssh://git@127.0.0.1:1/x"],
    );
    let (ran, said) = world.notified(&["--pull"]);
    assert_eq!(ran.code, Some(3));
    assert!(ran.err.contains("Nothing to back up."), "{}", ran.err);
    assert!(ran.out.contains("Couldn’t pull"), "{}", ran.out);
    assert_eq!(said, "");

    // An empty remote has nothing to pull.
    let world = World::new();
    world.git(&world.home, &["init", "-q", "--bare", "empty.git"]);
    let empty = world.home.join("empty.git");
    world.git(
        &world.mac(),
        &["remote", "set-url", "origin", empty.to_str().unwrap()],
    );
    world.write("note.md", "first\n");
    let ran = world.run(&["--pull"]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
}

/// The daily note for the day `ago` days back, on this computer's calendar.
fn day(ago: u64) -> String {
    let then = format!("-v-{ago}d");
    let out = Command::new("/bin/date")
        .args([then.as_str(), "+%Y/%m/%d.md"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn logged() -> World {
    let world = World::new();
    world.write(
        ".hibi/workspace.json",
        "{\"dailyNotes\": true, \"dailyLog\": true}\n",
    );
    world.write("plan.md", "p\n");
    let yesterday = Some(now() - 86400);
    world.git_at(&world.mac(), &["add", "-A"], yesterday);
    world.git_at(&world.mac(), &["commit", "-qm", "yesterday"], yesterday);
    world.git(&world.mac(), &["push", "-q"]);
    world
}

#[test]
fn finished_days_get_their_lists_before_the_backup() {
    let world = logged();
    let note = day(1);
    // Not due: nothing is written.
    let engine = Engine::new(world.mac());
    engine.postpone(now()).unwrap();
    assert_eq!(world.run(&["--due"]).out, "");
    assert!(!world.mac().join(&note).exists());

    let ran = world.run(&[]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    let said = format!("Wrote change lists into {note}.");
    assert!(ran.out.contains(&said), "{}", ran.out);
    assert!(
        world.read(&note).contains("- [[plan]]"),
        "{}",
        world.read(&note)
    );
    let committed = world.git(&world.mac(), &["show", &format!("HEAD:{note}")]);
    assert_eq!(committed, world.read(&note).trim_end());

    // Once a day: what a person then takes out stays out.
    let trimmed = world.read(&note).replace("- [[plan]]\n", "");
    world.write(&note, &trimmed);
    assert_eq!(world.run(&[]).code, Some(0));
    assert_eq!(world.read(&note), trimmed);
}

#[test]
fn lists_another_computer_wrote_are_pulled_before_any_are_written() {
    let world = logged();
    world.git(&world.other(), &["pull", "-q"]);
    let note = day(1);
    let theirs = "written there\n\n%% LIST CREATED %%\n- [[plan]]\n%% END %%\n";
    world.elsewhere(&note, theirs);
    let ran = world.run(&["--pull"]);
    assert_eq!(ran.code, Some(0), "{} {}", ran.out, ran.err);
    assert!(
        world.read(&note).starts_with(theirs),
        "{}",
        world.read(&note)
    );
    assert_eq!(world.read(&note).matches("- [[plan]]").count(), 1);
    assert_eq!(world.head(), world.remote_head());
}

/// The config file and Hibi's settings, where a job under this home finds them.
impl World {
    fn config(&self, json: &str) {
        write(&self.home.join(".config/hibi/config.json"), json);
    }

    fn preferences(&self, json: &str) {
        let data = self.home.join("Library/Application Support/Hibi Native");
        write(&data.join("preferences.json"), json);
    }

    /// The last commit's author and committer.
    fn who(&self) -> String {
        self.git(
            &self.mac(),
            &["log", "-1", "--format=%an <%ae> | %cn <%ce>"],
        )
    }

    fn key(&self) -> String {
        self.mac().to_str().unwrap().to_owned()
    }
}

#[test]
fn the_config_file_says_who_commits_and_how_often() {
    let world = World::new();
    assert_eq!(world.run(&[]).code, Some(0));
    let config = format!(
        r#"{{"backups":{{"committer":"Nix Mac <mac@local.invalid>"}},"workspaces":{{{:?}:{{"backupMinutes":15}}}}}}"#,
        world.key()
    );
    world.config(&config);
    world.write("note.md", "changed\n");
    // Due by the config file's interval, not yet by the status file's.
    let mut status = world.status();
    status.finished = now() - 1000;
    status.next = Some(now() + 800);
    status.write(&world.mac().join(".git")).unwrap();
    let ran = world.run(&["--due"]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    assert_eq!(world.status().interval, 900);
    world.overdue();
    assert_eq!(world.run(&["--due"]).code, Some(0));
    let name = "Nix Mac <mac@local.invalid>";
    assert_eq!(world.who(), format!("{name} | {name}"));
    // The command line has the last word, and nothing is written for the config or the settings.
    world.write("note.md", "again\n");
    let ran = world.run(&["--committer", "Cron <cron@local.invalid>"]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    let name = "Cron <cron@local.invalid>";
    assert_eq!(world.who(), format!("{name} | {name}"));
    assert_eq!(
        fs::read_to_string(world.home.join(".config/hibi/config.json")).unwrap(),
        config
    );
    assert!(!world.home.join("Library").exists());
    assert_eq!(world.run(&["--committer=nobody"]).code, Some(2));
    // Without one again, the repository's own.
    world.config("{}");
    world.write("note.md", "third\n");
    assert_eq!(world.run(&[]).code, Some(0));
    assert!(world.who().starts_with("Hibi Backup <x@local.invalid>"));
}

#[test]
fn a_slip_in_the_config_file_neither_starts_nor_stops_backups() {
    let world = World::new();
    assert_eq!(world.run(&[]).code, Some(0));
    let key = world.key();
    // On in Settings, and the config file has since turned it off.
    world.preferences(&format!(
        r#"{{"workspaces":{{{key:?}:{{"backups":true}}}}}}"#
    ));
    world.config(&format!(
        r#"{{"workspaces":{{{key:?}:{{"backups":false}}}}}}"#
    ));
    world.write("note.md", "changed\n");
    world.overdue();
    let head = world.head();
    assert_eq!(world.run(&["--due"]).code, Some(0));
    assert_eq!(world.head(), head);
    world.config("{ \"workspaces\": ");
    assert_eq!(world.run(&["--due"]).code, Some(0));
    assert_eq!(world.head(), head, "a broken file must not turn it back on");

    // And the other way around.
    world.config(&format!(
        r#"{{"workspaces":{{{key:?}:{{"backups":true}}}}}}"#
    ));
    assert_eq!(world.run(&["--due"]).code, Some(0));
    assert_ne!(world.head(), head);
    let head = world.head();
    world.preferences(r#"{}"#);
    world.write("note.md", "changed again\n");
    world.overdue();
    world.config("oops");
    assert_eq!(world.run(&["--due"]).code, Some(0));
    assert_ne!(world.head(), head);

    // A file taken away is no longer meant, so what it said isn't remembered.
    fs::remove_file(world.home.join(".config/hibi/config.json")).unwrap();
    assert_eq!(world.run(&["--due"]).code, Some(0));
    let data = world.home.join("Library/Application Support/Hibi Native");
    assert!(!data.join("config.last-good.json").exists());
}

#[test]
fn a_timer_leaves_a_folder_alone_once_its_backups_are_off() {
    let world = World::new();
    assert_eq!(world.run(&[]).code, Some(0));
    world.write("note.md", "changed\n");
    world.overdue();
    let head = world.head();
    let silent = |world: &World| {
        let ran = world.run(&["--due"]);
        assert_eq!((ran.code, ran.out.as_str()), (Some(0), ""), "{}", ran.err);
    };
    let key = world.key();
    // Turned off in Settings.
    world.preferences(&format!(
        r#"{{"workspaces":{{{key:?}:{{"backups":false}}}}}}"#
    ));
    silent(&world);
    // Turned off over a config file that says on.
    world.config(&format!(
        r#"{{"workspaces":{{{key:?}:{{"backups":true}}}}}}"#
    ));
    world.preferences(&format!(
        r#"{{"overConfig":{{"workspaces":{{{key:?}:{{"backups":{{"config":true,"yours":false}}}}}}}}}}"#
    ));
    silent(&world);
    // Said by the config file.
    world.preferences("{}");
    world.config(&format!(
        r#"{{"workspaces":{{{key:?}:{{"backups":false}}}}}}"#
    ));
    silent(&world);
    assert_eq!(world.head(), head);
    // A person typing it still gets a backup.
    assert_eq!(world.run(&[]).code, Some(0));
    assert_ne!(world.head(), head);
}

#[test]
fn another_committer_still_signs_with_the_same_key() {
    let world = World::new();
    let asked = world.home.join("asked");
    let gpg = world.home.join("gpg");
    script(
        &gpg,
        &format!(
            "echo \"$@\" >> '{}'; cat >/dev/null; printf '\\n[GNUPG:] SIG_CREATED D\\n' >&2; \
             printf -- '-----BEGIN PGP SIGNATURE-----\\n\\nx\\n-----END PGP SIGNATURE-----\\n'",
            asked.display()
        ),
    );
    world.git(&world.mac(), &["config", "commit.gpgsign", "true"]);
    world.git(
        &world.mac(),
        &["config", "gpg.program", gpg.to_str().unwrap()],
    );
    world.write("note.md", "signed\n");
    let ran = world.run(&["--committer", "Cron <cron@local.invalid>"]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    assert!(world.who().starts_with("Cron"));
    let asked_for = fs::read_to_string(&asked).unwrap();
    assert!(
        asked_for.contains("Hibi Backup <x@local.invalid>"),
        "{asked_for}"
    );
}

#[test]
fn the_job_backs_up_only_the_folders_asked_to_stay_backed_up() {
    let world = World::new();
    let key = world.key();
    let gone = world.home.join("gone").to_string_lossy().into_owned();
    let other = world.other().to_string_lossy().into_owned();
    world.write("note.md", "changed\n");
    write(&world.other().join("note.md"), "theirs\n");
    let log = world.home.join("logs/backup.log");
    let log_arg = log.to_str().unwrap().to_owned();
    let head = world.head();
    let theirs = world.git(&world.other(), &["rev-parse", "HEAD"]);
    // On without "when closed", a folder that is gone, and one with backups off.
    world.preferences(&format!(
        r#"{{"workspaces":{{{key:?}:{{"backups":true}},{gone:?}:{{"backups":true,"backupsWhenClosed":true}},{other:?}:{{"backupsWhenClosed":true}}}}}}"#
    ));
    let ran = world.run(&["--closed", "--log", &log_arg]);
    assert_eq!((ran.code, ran.out.as_str()), (Some(0), ""), "{}", ran.err);
    assert_eq!(world.head(), head);
    assert!(!log.exists());
    world.preferences(&format!(
        r#"{{"workspaces":{{{key:?}:{{"backups":true,"backupsWhenClosed":true}}}}}}"#
    ));
    let ran = world.run(&["--closed", "--log", &log_arg]);
    assert_eq!((ran.code, ran.out.as_str()), (Some(0), ""), "{}", ran.err);
    assert_ne!(world.head(), head);
    assert_eq!(world.git(&world.other(), &["rev-parse", "HEAD"]), theirs);
    let said = fs::read_to_string(&log).unwrap();
    assert!(said.contains("Pushed."), "{said}");
    // A log that has grown is put aside.
    write(&log, &"x".repeat(600 * 1024));
    world.write("note.md", "again\n");
    world.overdue();
    world.run(&["--closed", "--log", &log_arg]);
    assert!(fs::metadata(&log).unwrap().len() < 4096);
    assert!(world.home.join("logs/backup.log.1").exists());
}

/// What a config file made by the Home Manager module, and a login job of its, come to.
#[test]
fn a_login_job_pulls_and_settings_over_the_config_file_still_turn_it_off() {
    let world = World::new();
    let key = world.key();
    write(
        &world.home.join(".config/hibi/config.json"),
        &format!(r#"{{"workspaces":{{{key:?}:{{"backups":true,"backupsWhenClosed":true}}}}}}"#),
    );
    let log = world.home.join("logs/backup.log");
    let log_arg = log.to_str().unwrap().to_owned();
    // A run leaves the next one half an hour away.
    world.write("note.md", "changed\n");
    let ran = world.run(&["--closed", "--log", &log_arg]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    world.git(&world.other(), &["pull", "-q"]);
    write(&world.other().join("theirs.md"), "theirs\n");
    world.git(&world.other(), &["add", "-A"]);
    world.git(&world.other(), &["commit", "-qm", "theirs"]);
    world.git(&world.other(), &["push", "-q"]);
    let theirs = world.mac().join("theirs.md");
    world.run(&["--closed", "--log", &log_arg]);
    assert!(!theirs.exists(), "nothing is due");

    // Backups turned off in Settings, over what the file says.
    world.preferences(&format!(
        r#"{{"overConfig":{{"workspaces":{{{key:?}:{{"backups":{{"config":true,"yours":false}}}}}}}}}}"#
    ));
    let ran = world.run(&["--closed", "--pull", "--log", &log_arg]);
    assert_eq!(ran.code, Some(0), "{}", ran.err);
    assert!(!theirs.exists(), "backups are off");

    world.preferences("{}");
    let ran = world.run(&["--closed", "--pull", "--log", &log_arg]);
    assert_eq!((ran.code, ran.out.as_str()), (Some(0), ""), "{}", ran.err);
    assert!(theirs.exists());
    let said = fs::read_to_string(&log).unwrap();
    assert!(said.contains("Pulled changes from the remote."), "{said}");
}
