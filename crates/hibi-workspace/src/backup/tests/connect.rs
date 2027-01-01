//! Connecting to a remote, over bare repositories on disk. A stand-in `ssh` serves them, and
//! HTTPS addresses are rewritten to it, so nothing here can reach a network.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::{
    Cancel, Checked, End, Engine, Question, Refusal, Request, Transport, Visibility, parse_address,
};
use super::{OpenNotes, World, write};

/// What `ssh` does for the servers under `$HIBI_TEST_SERVERS`. A file `<host>/ssh.fails` or
/// `<host>/https.fails` is what that way says before giving up, `.readonly` refuses pushes and
/// `.hangs` never answers. `<host>/<path>.public` lets anyone read.
/// The app's tests serve the same way, so it is a file of its own.
const SSH: &str = include_str!("ssh.sh");

pub(in crate::backup) struct Servers {
    pub world: World,
    pub root: PathBuf,
}

impl Servers {
    /// A repository with a note committed and no remote, and nothing on any server.
    pub fn new() -> Self {
        let servers = Self::unborn();
        servers.world.write("note.md", "one\ntwo\nthree\n");
        servers.world.git(&["add", "-A"]);
        servers.world.git(&["commit", "-q", "-m", "start"]);
        servers
    }

    /// The same with nothing committed.
    pub fn unborn() -> Self {
        let world = World::bare();
        world.git(&["remote", "remove", "origin"]);
        let root = world.home().join("servers");
        let path = root.join("bin/ssh");
        write(&path, SSH);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        Self { world, root }
    }

    pub fn engine_in(&self, folder: &Path) -> Engine {
        let ssh = self.root.join("bin/ssh");
        let mut engine = self
            .world
            .engine_in(folder)
            .env("HIBI_TEST_SERVERS", &self.root)
            .env("GIT_SSH_COMMAND", ssh)
            // Whatever goes wrong here, no other transport is ever used.
            .env("GIT_ALLOW_PROTOCOL", "ssh:file");
        let hosts = ["github.com", "example.com"];
        engine = engine.env("GIT_CONFIG_COUNT", hosts.len().to_string());
        for (i, host) in hosts.iter().enumerate() {
            engine = engine
                .env(
                    format!("GIT_CONFIG_KEY_{i}"),
                    format!("url.ssh://https.{host}/.insteadOf"),
                )
                .env(format!("GIT_CONFIG_VALUE_{i}"), format!("https://{host}/"));
        }
        engine
    }

    pub fn engine(&self) -> Engine {
        self.engine_in(&self.world.mac)
    }

    /// A bare repository on a server, empty.
    pub fn repository(&self, at: &str) -> PathBuf {
        let path = self.root.join(at);
        fs::create_dir_all(&path).unwrap();
        self.git(&path, &["init", "-q", "--bare"]);
        path
    }

    pub fn git(&self, at: &Path, args: &[&str]) -> String {
        let (ok, said) = super::git_in(self.world.home(), at, args);
        assert!(ok, "git {args:?}: {said}");
        said
    }

    /// Commits `files` as one commit on `branch` of a repository on a server, over what is
    /// there.
    pub fn commit_there(&self, at: &Path, branch: &str, files: &[(&str, &str)]) {
        let work = self.world.home().join("seed");
        let _ = fs::remove_dir_all(&work);
        self.git(
            self.world.home(),
            &["clone", "-q", at.to_str().unwrap(), "seed"],
        );
        let has = super::git_in(
            self.world.home(),
            &work,
            &["rev-parse", "--verify", "-q", &format!("origin/{branch}")],
        )
        .0;
        if has {
            self.git(&work, &["checkout", "-q", branch]);
        } else {
            self.git(
                &work,
                &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
            );
        }
        for (name, text) in files {
            write(&work.join(name), text);
        }
        self.git(&work, &["add", "-A"]);
        self.git(&work, &["commit", "-q", "-m", "there"]);
        self.git(&work, &["push", "-q", "origin", branch]);
    }

    pub fn says(&self, file: &str, text: &str) {
        write(&self.root.join(file), text);
    }

    pub fn check(&self, address: &str) -> Result<Checked, Refusal> {
        let address = parse_address(address).unwrap();
        self.engine().check(&address, &Cancel::default(), &|_| {})
    }

    pub fn connect(&self, address: &str) -> Checked {
        let checked = self.check(address).unwrap();
        self.engine()
            .connect(&checked, &Cancel::default(), &|_| {})
            .unwrap();
        checked
    }

    /// One backup, as the app runs right after connecting.
    pub fn back_up(&self) -> End {
        let request = Request {
            pull: true,
            ..Request::default()
        };
        self.engine().run(OpenNotes::unseen(), &request).end
    }

    fn config(&self) -> String {
        fs::read_to_string(self.world.mac.join(".git/config")).unwrap()
    }

    fn url(&self) -> String {
        self.world.git(&["config", "remote.origin.url"])
    }

    fn there(&self, at: &Path, branch: &str) -> String {
        self.git(at, &["rev-parse", branch])
    }
}

#[test]
fn a_name_is_enough_and_ssh_is_preferred() {
    let s = Servers::new();
    let there = s.repository("github.com/you/notes");
    let before = s.config();
    let checked = s.check("you/notes").unwrap();
    assert_eq!(checked.transport, Transport::Ssh);
    assert_eq!(checked.url, "git@github.com:you/notes.git");
    assert_eq!(checked.visibility, Visibility::Private);
    assert_eq!(checked.questions, []);
    // Looking changes nothing here or there.
    assert_eq!(s.config(), before);
    assert_eq!(s.git(&there, &["for-each-ref"]), "");

    let checked = s.connect("you/notes");
    assert_eq!(s.url(), checked.url);
    assert_eq!(
        s.git(&there, &["for-each-ref"]),
        "",
        "nothing is pushed yet"
    );
    assert_eq!(s.back_up(), End::Pushed);
    assert_eq!(s.there(&there, "main"), s.world.head());
    let link = s.engine().link();
    assert_eq!(
        link.to,
        Some(("github.com/you/notes".to_owned(), Transport::Ssh))
    );
    assert_eq!(link.other, Some(Transport::Https));
}

#[test]
fn https_is_taken_when_ssh_has_no_key() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.says(
        "github.com/ssh.fails",
        "git@github.com: Permission denied (publickey).\n",
    );
    let checked = s.check("git@github.com:you/notes.git").unwrap();
    assert_eq!(checked.transport, Transport::Https);
    assert_eq!(checked.url, "https://github.com/you/notes.git");
}

#[test]
fn a_way_that_can_read_but_not_push_is_not_taken() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.says("github.com/ssh.readonly", "");
    assert_eq!(s.check("you/notes").unwrap().transport, Transport::Https);
    s.says("github.com/https.readonly", "");
    assert_eq!(
        s.check("you/notes"),
        Err(Refusal::NoPermission("github.com".into()))
    );
}

#[test]
fn every_failure_says_which_it_is() {
    let s = Servers::new();
    assert_eq!(s.check("you/missing"), Err(Refusal::NotFound));
    s.repository("github.com/you/notes");
    let host = || "github.com".to_owned();
    for (ssh, https, meant) in [
        (
            "git@github.com: Permission denied (publickey).\n",
            "fatal: Authentication failed for 'https://github.com/you/notes.git/'\n",
            Refusal::NoAccess(host()),
        ),
        (
            "Host key verification failed.\n",
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled\n",
            Refusal::UnknownHost(host()),
        ),
        (
            "ssh: Could not resolve hostname github.com: nodename nor servname provided\n",
            "fatal: unable to access 'x': Could not resolve host: github.com\n",
            Refusal::Offline(host()),
        ),
    ] {
        s.says("github.com/ssh.fails", ssh);
        s.says("github.com/https.fails", https);
        assert_eq!(s.check("you/notes"), Err(meant), "{ssh}");
    }
}

#[test]
fn a_server_that_never_answers_is_given_up_on_and_a_check_can_be_stopped() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.says("github.com/ssh.hangs", "");
    s.says("github.com/https.hangs", "");
    let mut engine = s.engine();
    engine.limits.network = Duration::from_secs(1);
    let address = parse_address("you/notes").unwrap();
    assert_eq!(
        engine.check(&address, &Cancel::default(), &|_| {}),
        Err(Refusal::TimedOut("github.com".into()))
    );
    let cancel = Cancel::default();
    let stop = cancel.clone();
    let stopping = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        stop.cancel();
    });
    let started = std::time::Instant::now();
    assert_eq!(
        s.engine().check(&address, &cancel, &|_| {}),
        Err(Refusal::Cancelled)
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    stopping.join().unwrap();
}

#[test]
fn a_repository_anyone_can_read_is_asked_about() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.says("github.com/you/notes.public", "");
    let checked = s.check("you/notes").unwrap();
    assert_eq!(checked.visibility, Visibility::Public);
    assert_eq!(checked.questions, [Question::Public]);
    // An alias in `~/.ssh/config` for GitHub is still GitHub.
    s.repository("github-work/you/notes");
    s.says("alias/github-work", "hostname github.com\n");
    let checked = s.check("github-work:you/notes").unwrap();
    assert_eq!(checked.questions, [Question::Public]);
    // The anonymous look carries no key of anyone's.
    let log = fs::read_to_string(s.root.join("log")).unwrap();
    assert!(
        log.contains("anonymous git-upload-pack github.com/you/notes"),
        "{log}"
    );
}

#[test]
fn an_alias_that_looks_like_a_domain_is_still_the_forge_it_names() {
    let s = Servers::new();
    // The usual way of naming a second account in `~/.ssh/config`.
    for (alias, address) in [
        ("github.com-work", "github.com-work:you/notes"),
        ("github.work", "git@github.work:you/notes.git"),
    ] {
        s.repository(&format!("{alias}/you/notes"));
        s.says(&format!("alias/{alias}"), "hostname github.com\n");
        s.repository("github.com/you/notes");
        s.says("github.com/you/notes.public", "");
        let checked = s.check(address).unwrap();
        assert_eq!(checked.questions, [Question::Public], "{address}");
    }
}

#[test]
fn a_shorthand_git_rewrites_is_looked_at_where_it_leads() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.says("github.com/you/notes.public", "");
    let engine = s
        .engine()
        // Beside the two rewrites that keep the test off the network.
        .env("GIT_CONFIG_COUNT", "3")
        .env("GIT_CONFIG_KEY_2", "url.git@github.com:.insteadOf")
        .env("GIT_CONFIG_VALUE_2", "gh:");
    let address = parse_address("gh:you/notes").unwrap();
    let checked = engine.check(&address, &Cancel::default(), &|_| {}).unwrap();
    assert_eq!(checked.questions, [Question::Public]);
}

#[test]
fn a_push_address_of_its_own_is_not_taken_for_the_repository_named() {
    let s = Servers::new();
    let there = s.repository("github.com/you/notes");
    let elsewhere = s.repository("github.com/other/public");
    s.world
        .git(&["remote", "add", "origin", "git@github.com:you/notes.git"]);
    s.world.git(&[
        "config",
        "remote.origin.pushurl",
        "git@github.com:other/public.git",
    ]);
    let checked = s.check("you/notes").unwrap();
    assert_eq!(
        checked.questions,
        [Question::ReplaceOrigin(
            "git@github.com:other/public.git".into()
        )]
    );
    s.connect("you/notes");
    s.back_up();
    assert_eq!(s.there(&there, "main"), s.world.git(&["rev-parse", "HEAD"]));
    let (pushed, _) = super::git_in(s.world.home(), &elsewhere, &["rev-parse", "main"]);
    assert!(!pushed, "the other repository was pushed to");
}

#[test]
fn an_origin_is_never_replaced_unasked() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.world.git(&[
        "remote",
        "add",
        "origin",
        "https://token@github.com/you/old.git",
    ]);
    s.world.git(&[
        "config",
        "remote.origin.pushurl",
        "git@github.com:you/old.git",
    ]);
    let checked = s.check("you/notes").unwrap();
    assert_eq!(
        checked.questions,
        [Question::ReplaceOrigin(
            "https://github.com/you/old.git".into()
        )]
    );
    assert_eq!(s.url(), "https://token@github.com/you/old.git");
    s.engine()
        .connect(&checked, &Cancel::default(), &|_| {})
        .unwrap();
    assert_eq!(s.url(), "git@github.com:you/notes.git");
    assert!(!s.world.try_git(&["config", "remote.origin.pushurl"]).0);
}

#[test]
fn an_origin_for_the_same_repository_keeps_its_address() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.world
        .git(&["remote", "add", "origin", "https://github.com/you/notes"]);
    let checked = s.connect("you/notes");
    assert_eq!(checked.questions, []);
    assert_eq!(checked.transport, Transport::Https);
    assert_eq!(s.url(), "https://github.com/you/notes");
    assert_eq!(s.back_up(), End::Pushed);
}

#[test]
fn what_looked_fine_and_then_changed_is_looked_at_again() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    let checked = s.check("you/notes").unwrap();
    s.world
        .git(&["remote", "add", "origin", "git@github.com:you/other.git"]);
    let connected = s.engine().connect(&checked, &Cancel::default(), &|_| {});
    assert_eq!(connected, Err(Refusal::Changed));
    assert_eq!(s.url(), "git@github.com:you/other.git");
}

#[test]
fn the_same_history_there_is_connected_ahead_behind_or_apart() {
    // Behind: the other side has what this Mac doesn't, and the first backup takes it in.
    let s = Servers::new();
    let there = s.repository("github.com/you/notes");
    s.world
        .git(&["push", "-q", there.to_str().unwrap(), "main"]);
    s.commit_there(&there, "main", &[("elsewhere.md", "theirs\n")]);
    s.connect("you/notes");
    assert_eq!(s.back_up(), End::Nothing);
    assert_eq!(s.world.read("elsewhere.md"), "theirs\n");

    // Ahead.
    let s = Servers::new();
    let there = s.repository("github.com/you/notes");
    s.world
        .git(&["push", "-q", there.to_str().unwrap(), "main"]);
    s.world.write("note.md", "more\n");
    s.connect("you/notes");
    assert_eq!(s.back_up(), End::Pushed);
    assert_eq!(s.there(&there, "main"), s.world.head());

    // Apart, on the same lines: connected, and nothing merged.
    let s = Servers::new();
    let there = s.repository("github.com/you/notes");
    s.world
        .git(&["push", "-q", there.to_str().unwrap(), "main"]);
    s.commit_there(&there, "main", &[("note.md", "theirs\n")]);
    s.world.write("note.md", "mine\n");
    let tip = s.there(&there, "main");
    s.connect("you/notes");
    assert!(matches!(s.back_up(), End::Conflict(_)));
    assert_eq!(s.there(&there, "main"), tip);
    assert_eq!(s.world.read("note.md"), "mine\n");
}

#[test]
fn a_branch_of_another_name_follows_the_repository_s_own() {
    let s = Servers::new();
    let there = s.repository("github.com/you/notes");
    s.world
        .git(&["push", "-q", there.to_str().unwrap(), "main"]);
    s.world.git(&["branch", "-m", "master"]);
    s.world.write("note.md", "more\n");
    s.connect("you/notes");
    assert_eq!(
        s.world.git(&["config", "branch.master.merge"]),
        "refs/heads/main"
    );
    assert_eq!(s.back_up(), End::Pushed);
    assert_eq!(s.there(&there, "main"), s.world.head());
    assert!(!s.world.try_git(&["rev-parse", "origin/master"]).0);
}

#[test]
fn a_repository_that_started_with_a_readme_or_with_something_else_is_left_alone() {
    let s = Servers::new();
    let there = s.repository("github.com/you/notes");
    s.commit_there(
        &there,
        "main",
        &[("README.md", "# notes\n"), ("LICENSE", "x")],
    );
    assert_eq!(
        s.check("you/notes"),
        Err(Refusal::HasStarter(vec![
            "LICENSE".into(),
            "README.md".into()
        ]))
    );
    s.commit_there(&there, "main", &[("other.md", "not yours\n")]);
    let before = s.config();
    let tip = s.there(&there, "main");
    assert_eq!(s.check("you/notes"), Err(Refusal::Unrelated));
    assert_eq!(s.config(), before);
    assert_eq!(s.there(&there, "main"), tip);
    assert!(!s.world.mac.join("other.md").exists());
}

#[test]
fn a_folder_with_nothing_committed_takes_up_what_a_forge_started_with() {
    let s = Servers::unborn();
    let there = s.repository("github.com/you/notes");
    s.commit_there(&there, "trunk", &[("README.md", "# notes\n")]);
    s.world.write("note.md", "mine\n");
    s.connect("you/notes");
    assert_eq!(s.world.read("README.md"), "# notes\n");
    assert_eq!(s.world.git(&["symbolic-ref", "--short", "HEAD"]), "trunk");
    assert_eq!(s.back_up(), End::Pushed);
    assert_eq!(s.git(&there, &["show", "trunk:note.md"]), "mine");

    // With a README of its own in the folder, nothing is written over it.
    let s = Servers::unborn();
    let there = s.repository("github.com/you/notes");
    s.commit_there(&there, "main", &[("README.md", "# theirs\n")]);
    s.world.write("README.md", "# mine\n");
    assert_eq!(
        s.check("you/notes"),
        Err(Refusal::InTheWay(vec!["README.md".into()]))
    );
    assert_eq!(s.world.read("README.md"), "# mine\n");
}

#[test]
fn notes_there_are_taken_up_only_into_an_empty_folder() {
    let s = Servers::unborn();
    let there = s.repository("github.com/you/notes");
    s.commit_there(&there, "main", &[("a.md", "a\n"), ("b.md", "b\n")]);
    s.world.write("mine.md", "mine\n");
    assert_eq!(s.check("you/notes"), Err(Refusal::HasContent));
    fs::remove_file(s.world.mac.join("mine.md")).unwrap();
    s.connect("you/notes");
    assert_eq!(s.world.read("a.md"), "a\n");
}

#[test]
fn an_empty_folder_and_an_empty_repository_wait_for_the_first_note() {
    let s = Servers::unborn();
    let there = s.repository("github.com/you/notes");
    s.connect("you/notes");
    assert_eq!(s.back_up(), End::Nothing);
    s.world.write("note.md", "first\n");
    assert_eq!(s.back_up(), End::Pushed);
    assert_eq!(s.git(&there, &["show", "main:note.md"]), "first");
}

#[test]
fn switching_looks_before_it_changes_anything() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.connect("you/notes");
    let engine = s.engine();
    s.says(
        "github.com/https.fails",
        "fatal: could not read Username for 'https://github.com': terminal prompts disabled\n",
    );
    let switch = || engine.switch_transport(&Cancel::default(), &|_| {});
    assert_eq!(switch(), Err(Refusal::NoAccess("github.com".into())));
    assert_eq!(s.url(), "git@github.com:you/notes.git");
    fs::remove_file(s.root.join("github.com/https.fails")).unwrap();
    assert_eq!(switch(), Ok(Transport::Https));
    assert_eq!(s.url(), "https://github.com/you/notes.git");
    assert_eq!(switch(), Ok(Transport::Ssh));
    assert_eq!(s.url(), "git@github.com:you/notes.git");
}

#[test]
fn a_token_in_a_pasted_address_reaches_no_file() {
    let s = Servers::new();
    s.repository("example.com/you/notes");
    s.says("example.com/ssh.fails", "Host key verification failed.\n");
    s.connect("https://me:sesame@example.com/you/notes.git");
    assert_eq!(s.url(), "https://example.com/you/notes.git");
    let kept = [".git/config", ".git/FETCH_HEAD"];
    for file in kept {
        let text = fs::read_to_string(s.world.mac.join(file)).unwrap_or_default();
        assert!(!text.contains("sesame"), "{file}: {text}");
    }
}

#[test]
fn a_folder_on_a_disk_is_a_remote_too() {
    let s = Servers::new();
    let disk = s.repository("disk/notes.git");
    let address = disk.to_str().unwrap();
    let checked = s.connect(address);
    assert_eq!(checked.transport, Transport::Folder);
    assert_eq!(s.back_up(), End::Pushed);
    assert_eq!(s.there(&disk, "main"), s.world.head());
    let inside = s.world.mac.join(".git");
    let inside = parse_address(inside.to_str().unwrap()).unwrap();
    assert!(matches!(
        s.engine().check(&inside, &Cancel::default(), &|_| {}),
        Err(Refusal::Address(_))
    ));
}

#[test]
fn a_folder_inside_a_larger_repository_says_what_goes() {
    let s = Servers::new();
    s.repository("github.com/you/notes");
    s.world.write("notes/a.md", "a\n");
    let address = parse_address("you/notes").unwrap();
    let checked = s
        .engine_in(&s.world.mac.join("notes"))
        .check(&address, &Cancel::default(), &|_| {})
        .unwrap();
    assert_eq!(checked.questions, [Question::Whole(s.world.mac.clone())]);
}
