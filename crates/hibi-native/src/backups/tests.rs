//! The whole feature through `Runtime`, over real temporary repositories with a bare remote on
//! disk. Nothing here reaches the network, the person's configuration or their repositories.

mod connect;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use hibi_workspace::backup::{Status, StatusResult, Summary, now};
use rune::{ElementInfo, Env, Ime, Key, KeyEvent, Mods, Runtime};

use crate::session::State;
use crate::sidebar::View;
use crate::{app, panes};

const DT: f64 = 1.0 / 60.0;
const NAME: &str = "Hibi Backup";
const EMAIL: &str = "hibi-backup@local.invalid";

/// A home of its own, a bare remote, a clone that is the workspace and another that stands for
/// another computer.
struct World {
    _dir: tempfile::TempDir,
    home: PathBuf,
    vault: PathBuf,
    other: PathBuf,
    remote: PathBuf,
}

fn environment(home: &Path) -> Vec<(&'static str, PathBuf)> {
    vec![
        ("HOME", home.to_owned()),
        ("XDG_CONFIG_HOME", home.join("xdg")),
        ("GIT_CONFIG_GLOBAL", home.join("gitconfig")),
        ("GIT_CONFIG_NOSYSTEM", PathBuf::from("1")),
    ]
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        write(
            &home.join("gitconfig"),
            "[init]\n\tdefaultBranch = main\n[advice]\n\tdetachedHead = false\n",
        );
        let world = Self {
            vault: home.join("vault"),
            other: home.join("other"),
            remote: home.join("remote.git"),
            home,
            _dir: dir,
        };
        world.git_at(&world.home, &["init", "-q", "--bare", "remote.git"]);
        world.git_at(&world.home, &["clone", "-q", "remote.git", "vault"]);
        for (key, value) in [("user.name", NAME), ("user.email", EMAIL)] {
            world.git(&["config", key, value]);
        }
        write(&world.vault.join("Note.md"), "one\ntwo\nthree\n");
        world.git(&["add", "-A"]);
        world.git(&["commit", "-q", "-m", "start"]);
        world.git(&["push", "-q", "-u", "origin", "main"]);
        world
    }

    fn git_at(&self, dir: &Path, args: &[&str]) -> String {
        let (ok, said) = self.try_git(dir, args);
        assert!(ok, "git {args:?}: {said}");
        said
    }

    fn try_git(&self, dir: &Path, args: &[&str]) -> (bool, String) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .envs(environment(&self.home))
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .unwrap();
        let mut said = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.status.success() {
            said.push_str(&String::from_utf8_lossy(&out.stderr));
        }
        (out.status.success(), said.trim_end().to_owned())
    }

    fn git(&self, args: &[&str]) -> String {
        self.git_at(&self.vault, args)
    }

    fn write(&self, name: &str, text: &str) {
        write(&self.vault.join(name), text);
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    fn remote_head(&self) -> String {
        self.git_at(&self.remote, &["rev-parse", "main"])
    }

    fn subject(&self) -> String {
        self.git(&["log", "-1", "--format=%s"])
    }

    fn script(&self, path: &Path, body: &str) {
        write(path, &format!("#!/bin/sh\n{body}\n"));
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn hook(&self, body: &str) {
        self.script(&self.vault.join(".git/hooks/pre-commit"), body);
    }

    fn status(&self) -> Option<Status> {
        Status::read(&self.vault.join(".git"))
    }

    /// Makes the next run due now.
    fn overdue(&self) {
        let mut status = self.status().expect("a status");
        status.next = Some(now() - 1);
        status.write(&self.vault.join(".git")).unwrap();
    }

    /// The app over this world's workspace, with its preferences in the world too, and nothing
    /// due for half an hour.
    fn app(&self, on: bool) -> Runtime<State> {
        self.not_due();
        self.app_over(&self.vault, on)
    }

    /// The app over a workspace that has never been backed up, so one is due.
    fn app_due(&self, on: bool) -> Runtime<State> {
        self.app_over(&self.vault, on)
    }

    fn not_due(&self) {
        let status = Status {
            version: 1,
            by: hibi_workspace::backup::HIBI.into(),
            interval: 1800,
            started: now(),
            finished: now(),
            next: Some(now() + 1800),
            result: Some(StatusResult::Ok),
            reason: None,
            message: String::new(),
        };
        status.write(&self.vault.join(".git")).unwrap();
    }

    fn app_over(&self, folder: &Path, on: bool) -> Runtime<State> {
        let mut state = State::load(None)
            .unwrap()
            .with_prefs(Some(self.home.join("app/preferences.json")));
        for (key, value) in environment(&self.home) {
            state.backups.env.push((key.into(), value.into()));
        }
        state.open_workspace(folder).unwrap();
        if on {
            let root = folder.canonicalize().unwrap();
            state.ui.prefs.edit_workspace(&root, |w| w.backups = true);
        }
        runtime(state)
    }
}

fn runtime(state: State) -> Runtime<State> {
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

/// Lets background jobs end and the app take what they found.
fn settle(rt: &mut Runtime<State>) {
    let started = Instant::now();
    loop {
        rt.frame(0.3);
        rt.settle_all();
        rt.frame(DT);
        if !rt.state.backups.busy() {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "backups never settled"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Lets a minute pass, and whatever the check then starts.
fn a_minute(rt: &mut Runtime<State>) {
    rt.frame(61.0);
    settle(rt);
    // What the check queued waits for quiet.
    rt.frame(5.0);
    settle(rt);
}

fn command(rt: &mut Runtime<State>, key: char) {
    rt.key(KeyEvent {
        key: Key::Command(key),
        mods: Mods::CMD,
    });
    rt.frame(DT);
}

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::NONE,
    });
    rt.frame(DT);
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .collect()
}

fn has(rt: &Runtime<State>, text: &str) -> bool {
    texts(rt).iter().any(|shown| shown.contains(text))
}

#[track_caller]
fn shows(rt: &Runtime<State>, text: &str) {
    assert!(has(rt, text), "no {text:?} in {:#?}", texts(rt));
}

fn there(rt: &Runtime<State>, key: &str) -> bool {
    rt.find(key).is_some()
}

#[track_caller]
fn element(rt: &Runtime<State>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("no {key}"))
}

/// Presses the control with this label, as a segment has no key.
fn click_label(rt: &mut Runtime<State>, label: &str) {
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.label.as_deref() == Some(label) || e.text.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("no {label}"))
        .rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(DT);
}

/// The names in the list, in order.
fn listed(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| {
            e.key
                .as_deref()
                .and_then(|key| key.strip_prefix("backup-row:"))
                .is_some()
        })
        .filter_map(|e| e.label)
        .collect()
}

fn open_view(rt: &mut Runtime<State>) {
    rt.click("view-backups");
    settle(rt);
}

fn open_note(rt: &mut Runtime<State>, world: &World, name: &str) {
    rt.state.open_file(&world.vault.join(name)).unwrap();
    rt.frame(DT);
    let editor = rt.state.editor();
    rt.click(editor);
}

#[test]
fn nothing_shows_or_runs_until_a_workspace_turns_backups_on() {
    let world = World::new();
    world.write("Note.md", "changed\n");
    let head = world.head();
    let mut rt = world.app_due(false);
    open_note(&mut rt, &world, "Note.md");
    for _ in 0..3 {
        a_minute(&mut rt);
    }
    assert!(!there(&rt, "view-backups"));
    assert_eq!(world.head(), head);
    assert!(world.status().is_none());
    command(&mut rt, 'g');
    assert!(rt.state.history.open(), "⌘G is Version History");
    assert_eq!(rt.state.view, View::Workspace);
}

#[test]
fn command_g_shows_backups_and_goes_back_and_history_stays_reachable() {
    let world = World::new();
    let mut rt = world.app(true);
    open_note(&mut rt, &world, "Note.md");
    rt.click("view-outline");
    command(&mut rt, 'g');
    settle(&mut rt);
    assert_eq!(rt.state.view, View::Backups);
    assert!(!rt.state.history.open());
    shows(&rt, "Back up now");
    command(&mut rt, 'g');
    assert_eq!(rt.state.view, View::Outline, "back where it was");

    // With the sidebar closed it is Version History, as before.
    command(&mut rt, '/');
    command(&mut rt, 'g');
    assert!(rt.state.history.open());
    assert!(!rt.state.sidebar);
    press(&mut rt, Key::Escape);
    command(&mut rt, '/');
    assert!(!rt.state.history.open());

    // By name, the palette's "Version history" is the history, backups or not.
    rt.state.view = View::Backups;
    crate::palette::command_palette(&mut rt.state, &mut Default::default());
    rt.frame(DT);
    crate::palette::set_query(&mut rt.state, "version history");
    rt.frame(DT);
    press(&mut rt, Key::Enter);
    assert!(rt.state.history.open());
    press(&mut rt, Key::Escape);
    rt.state.view = View::Workspace;
    crate::palette::command_palette(&mut rt.state, &mut Default::default());
    rt.frame(DT);
    crate::palette::set_query(&mut rt.state, "show backups");
    rt.frame(DT);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.view, View::Backups);
}

#[test]
fn the_panel_lists_what_changed_and_backs_it_up() {
    let world = World::new();
    let mut rt = world.app(true);
    open_view(&mut rt);
    shows(&rt, "Nothing to back up");
    shows(&rt, "Pushed");
    shows(&rt, "in 30 min");

    world.write("Note.md", "one\ntwo\nthree\nfour\n");
    world.write("2026/12/30.md", "a\nb\n");
    world.write("Kite.md", "kite\n");
    fs::write(world.vault.join("picture.png"), [0, 1, 2, 0, 255]).unwrap();
    rt.state.backups.changed();
    settle(&mut rt);
    shows(&rt, "4 changed since");
    assert_eq!(
        listed(&rt),
        ["30, new", "Kite, new", "Note, +1", "picture.png, new"]
    );

    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(world.head(), world.remote_head());
    assert!(world.subject().starts_with("vault backup: "));
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    shows(&rt, "Nothing to back up");
    shows(&rt, "Pushed");
    shows(&rt, "in 30 min");
    assert!(!there(&rt, "backup-line"));
    assert_eq!(world.status().unwrap().result, Some(StatusResult::Ok));
}

#[test]
fn rows_open_the_history_of_a_note_and_nothing_for_a_deleted_file() {
    let world = World::new();
    world.write("Gone.md", "gone\n");
    world.git(&["add", "-A"]);
    world.git(&["commit", "-q", "-m", "more"]);
    fs::remove_file(world.vault.join("Gone.md")).unwrap();
    world.write("Note.md", "changed\n");
    fs::write(world.vault.join("data.bin"), [0, 159, 146, 150]).unwrap();
    let mut rt = world.app(true);
    open_view(&mut rt);
    assert_eq!(
        listed(&rt),
        ["data.bin, new", "Gone, deleted", "Note, +1 −3"]
    );

    rt.click("backup-row:Gone.md");
    assert!(!rt.state.history.open());
    assert!(rt.state.notes.is_empty());
    let help = element(&rt, "backup-row:Gone.md").help.unwrap();
    assert!(help.contains("Earlier backups keep it."), "{help}");

    rt.click("backup-row:Note.md");
    settle(&mut rt);
    assert!(rt.state.history.open(), "a note opens on its history");
    assert_eq!(
        rt.state.notes[rt.state.active_note().unwrap()].title,
        "Note.md"
    );
    press(&mut rt, Key::Escape);

    // A file that isn't a note opens as it does in the tree.
    rt.click("backup-row:data.bin");
    assert!(!rt.state.history.open());
    assert_eq!(rt.state.others.len(), 1);
}

#[test]
fn unsaved_typing_counts_and_is_written_before_it_is_backed_up() {
    let world = World::new();
    let mut rt = world.app(true);
    rt.state.ui.prefs.autosave.enabled = false;
    open_view(&mut rt);
    open_note(&mut rt, &world, "Note.md");
    rt.ime(Ime::Commit("typed ".into()));
    rt.frame(DT);
    assert_eq!(listed(&rt), ["Note, changed"]);
    shows(&rt, "1 changed since");
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    let committed = world.git(&["show", "HEAD:Note.md"]);
    assert!(committed.contains("typed"), "{committed}");
    assert!(!rt.state.notes[0].changed());
    assert_eq!(world.head(), world.remote_head());
}

#[test]
fn a_message_is_typed_in_the_popover_and_kept_until_it_is_committed() {
    let world = World::new();
    world.write("Note.md", "changed\n");
    let mut rt = world.app(true);
    open_view(&mut rt);
    assert!(!there(&rt, "backup-message-field"));
    rt.click("backup-more");
    rt.frame(DT);
    assert!(rt.state.backups.popover);
    rt.ime(Ime::Commit("before the trip".into()));
    rt.frame(DT);
    // Escape closes it and keeps the words.
    press(&mut rt, Key::Escape);
    settle(&mut rt);
    assert!(!rt.state.backups.popover);
    assert!(!there(&rt, "backup-message-field"));
    rt.click("backup-more");
    rt.frame(DT);
    shows_field(&rt, "before the trip");

    // A run that fails keeps them too.
    world.hook("echo the hook says no >&2; exit 1");
    let head = world.head();
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    assert!(!rt.state.backups.popover);
    assert_eq!(world.head(), head);
    shows(&rt, "The last backup failed.");
    shows(&rt, "the hook says no");

    fs::remove_file(world.vault.join(".git/hooks/pre-commit")).unwrap();
    rt.click("backup-more");
    rt.frame(DT);
    shows_field(&rt, "before the trip");
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    assert_eq!(world.subject(), "before the trip");
    assert!(!has(&rt, "The last backup failed."));
    rt.click("backup-more");
    rt.frame(DT);
    shows_field(&rt, "");

    // A press elsewhere closes it, and the chevron closes it again itself.
    rt.click("backup-more");
    settle(&mut rt);
    assert!(!rt.state.backups.popover);
}

#[track_caller]
fn shows_field(rt: &Runtime<State>, value: &str) {
    let root = rt.state.workspace.as_ref().unwrap().root.clone();
    let typed = &rt.state.backups.known(&root).unwrap().message.text;
    assert_eq!(typed, value);
    assert!(there(rt, "backup-message-field"), "the field is out");
    assert!(rt.elements().iter().any(|e| e.focused));
}

#[test]
fn a_scheduled_run_happens_when_due_and_leaves_focus_and_view_alone() {
    let world = World::new();
    let mut rt = world.app_due(true);
    world.write("Note.md", "scheduled\n");
    open_note(&mut rt, &world, "Note.md");
    let focused = |rt: &Runtime<State>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key)
    };
    let before = focused(&rt);
    assert!(before.is_some());
    // Never run, so it is due shortly after launch.
    rt.frame(4.0);
    settle(&mut rt);
    assert_eq!(world.head(), world.remote_head());
    assert!(world.subject().starts_with("vault backup: "));
    assert_eq!(focused(&rt), before);
    assert_eq!(rt.state.view, View::Workspace);

    // Not again until its time.
    world.write("Note.md", "later\n");
    let head = world.head();
    a_minute(&mut rt);
    assert_eq!(world.head(), head);
    world.overdue();
    a_minute(&mut rt);
    assert_ne!(world.head(), head);
    assert_eq!(world.git(&["show", "HEAD:Note.md"]), "later");
}

#[test]
fn a_scheduled_run_waits_out_typing_and_composition() {
    let world = World::new();
    let mut rt = world.app_due(true);
    open_note(&mut rt, &world, "Note.md");
    let head = world.head();
    rt.ime(Ime::Preedit("にほ".into(), None, Vec::new()));
    rt.frame(DT);
    for _ in 0..3 {
        a_minute(&mut rt);
    }
    assert_eq!(world.head(), head, "nothing is saved mid-composition");
    rt.ime(Ime::Commit("日本".into()));
    rt.frame(DT);
    rt.ime(Ime::Commit("x".into()));
    rt.frame(DT);
    assert_eq!(world.head(), head, "nor mid-typing");
    // Autosave writes it, and then the run goes.
    for _ in 0..8 {
        rt.frame(1.0);
        settle(&mut rt);
    }
    assert_ne!(world.head(), head);
    assert!(world.git(&["show", "HEAD:Note.md"]).contains("日本x"));
}

#[test]
fn a_note_that_cannot_be_saved_stops_the_run_and_says_so_once() {
    let world = World::new();
    let mut rt = world.app(true);
    rt.state.ui.prefs.autosave.enabled = false;
    open_view(&mut rt);
    open_note(&mut rt, &world, "Note.md");
    rt.ime(Ime::Commit("mine ".into()));
    rt.frame(DT);
    world.write("Note.md", "theirs\n");
    rt.state.reload_from_disk(0);
    rt.frame(DT);
    let head = world.head();
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(world.head(), head);
    assert_eq!(
        fs::read_to_string(world.vault.join("Note.md")).unwrap(),
        "theirs\n"
    );
    shows(&rt, "Nothing was backed up.");
    shows(&rt, "Note.md changed outside Hibi.");
    for _ in 0..3 {
        a_minute(&mut rt);
    }
    assert_eq!(world.head(), head);
    let lines = texts(&rt)
        .iter()
        .filter(|text| text.contains("Nothing was backed up."))
        .count();
    assert_eq!(lines, 1, "one quiet line, not a pile");
}

#[test]
fn a_push_that_fails_shows_one_line_and_a_dot_while_the_view_is_closed() {
    let world = World::new();
    world.git(&["remote", "set-url", "origin", "/nowhere/at/all.git"]);
    world.write("Note.md", "1\n");
    let mut rt = world.app_due(true);
    rt.frame(4.0);
    settle(&mut rt);
    assert!(there(&rt, "backup-attention"), "a dot while closed");
    for i in 2..4 {
        world.write("Note.md", &format!("{i}\n"));
        world.overdue();
        a_minute(&mut rt);
    }
    open_view(&mut rt);
    assert!(!there(&rt, "backup-attention"), "the view says it instead");
    shows(&rt, "3 backups not pushed");
    shows(&rt, "The remote repository is gone.");
    assert_eq!(
        texts(&rt)
            .iter()
            .filter(|t| t.contains("not pushed"))
            .count(),
        1
    );
    assert!(!has(&rt, "Pushed "), "nothing claims they were pushed");

    world.git(&[
        "remote",
        "set-url",
        "origin",
        world.remote.to_str().unwrap(),
    ]);
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(world.head(), world.remote_head());
    assert!(!has(&rt, "not pushed"));
    rt.click("view-workspace");
    assert!(!there(&rt, "backup-attention"));
}

#[test]
fn a_conflict_with_the_remote_merges_nothing_and_says_what_to_do() {
    let world = World::new();
    world.git_at(&world.home, &["clone", "-q", "remote.git", "other"]);
    for (key, value) in [("user.name", "Other"), ("user.email", "o@x.invalid")] {
        world.git_at(&world.other, &["config", key, value]);
    }
    write(&world.other.join("Note.md"), "theirs\n");
    world.git_at(&world.other, &["commit", "-qam", "elsewhere"]);
    world.git_at(&world.other, &["push", "-q"]);
    world.write("Note.md", "mine\n");
    let mut rt = world.app(true);
    open_view(&mut rt);
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(
        fs::read_to_string(world.vault.join("Note.md")).unwrap(),
        "mine\n"
    );
    shows(&rt, "Changed here and on the remote.");
    shows(&rt, "Nothing was merged. Merge with Git, then back up.");
}

#[test]
fn a_change_pulled_into_an_open_note_arrives_in_its_tab() {
    let world = World::new();
    world.git_at(&world.home, &["clone", "-q", "remote.git", "other"]);
    for (key, value) in [("user.name", "Other"), ("user.email", "o@x.invalid")] {
        world.git_at(&world.other, &["config", key, value]);
    }
    write(
        &world.other.join("Note.md"),
        "one\ntwo\nthree\nfrom elsewhere\n",
    );
    world.git_at(&world.other, &["commit", "-qam", "elsewhere"]);
    world.git_at(&world.other, &["push", "-q"]);
    world.write("Mine.md", "mine\n");
    let mut rt = world.app(true);
    open_view(&mut rt);
    open_note(&mut rt, &world, "Note.md");
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(world.head(), world.remote_head());
    let deadline = Instant::now();
    while !rt.state.notes[0].edit.text.contains("from elsewhere") {
        assert!(deadline.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
        rt.frame(DT);
    }
    assert!(!rt.state.notes[0].changed());
}

#[test]
fn a_merge_under_way_blocks_and_clears_by_itself() {
    let world = World::new();
    let head = world.head();
    fs::write(world.vault.join(".git/MERGE_HEAD"), format!("{head}\n")).unwrap();
    let mut rt = world.app(true);
    open_view(&mut rt);
    shows(&rt, "A merge is under way.");
    shows(&rt, "Finish it with Git, then back up.");
    assert!(element(&rt, "backup-now").disabled);
    assert!(element(&rt, "backup-more").disabled);
    assert!(!has(&rt, "soon"));

    // Git's folder is watched, so finishing it outside is noticed.
    fs::remove_file(world.vault.join(".git/MERGE_HEAD")).unwrap();
    let deadline = Instant::now();
    while has(&rt, "A merge is under way.") {
        assert!(deadline.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(50));
        settle(&mut rt);
    }
    assert!(!element(&rt, "backup-now").disabled);
}

#[test]
fn a_folder_without_a_repository_makes_one_and_asks_who_commits() {
    let world = World::new();
    let folder = world.home.join("plain");
    write(&folder.join("A.md"), "a\n");
    let mut rt = world.app_over(&folder, true);
    open_view(&mut rt);
    shows(&rt, "Not a Git repository yet.");
    assert!(!there(&rt, "backup-now"));
    rt.click("backup-init");
    rt.frame(DT);
    settle(&mut rt);
    assert!(folder.join(".git").is_dir());
    shows(&rt, "Backups need a name and email.");
    shows(&rt, "Saved on this Mac only");
    assert!(element(&rt, "backup-now").disabled);

    rt.click("backup-add-identity");
    rt.frame(DT);
    settle(&mut rt);
    assert!(rt.state.ui.open);
    shows(&rt, "Committed as");
    rt.click("ws-backup-identity-save");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(
        world.git_at(&folder, &["config", "--local", "user.name"]),
        NAME
    );
    assert_eq!(
        world.git_at(&folder, &["config", "--local", "user.email"]),
        EMAIL
    );
    assert!(!there(&rt, "ws-setting-backup-identity"));

    rt.click("settings-back");
    open_view(&mut rt);
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(world.git_at(&folder, &["log", "--format=%an"]), NAME);
    shows(&rt, "Saved on this Mac only, ");
    assert!(!has(&rt, "not pushed"));
}

fn many_notes(world: &World, count: usize) {
    for i in 0..count {
        world.write(&format!("notes/{i}.md"), &format!("note {i}\nof many\n"));
    }
    world.git(&["add", "-A"]);
    world.git(&["commit", "-q", "-m", "notes"]);
    world.git(&["push", "-q"]);
}

#[test]
fn many_deletions_are_held_until_a_person_agrees() {
    let world = World::new();
    many_notes(&world, 30);
    fs::remove_dir_all(world.vault.join("notes")).unwrap();
    let head = world.head();
    let mut rt = world.app_due(true);
    // The schedule commits nothing, and says so with a dot.
    rt.frame(4.0);
    settle(&mut rt);
    assert_eq!(world.head(), head);
    assert_eq!(world.status().unwrap().reason.as_deref(), Some("held"));
    assert!(there(&rt, "backup-attention"));
    open_view(&mut rt);
    shows(&rt, "30 notes are gone. Back up anyway?");
    assert!(!has(&rt, "in 30 min"), "no countdown to nothing");
    assert!(!has(&rt, "The last backup failed."));

    // "Back up now" asks first.
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    shows(&rt, "30 notes are gone");
    assert!(there(&rt, "backup-confirm"));
    rt.click("backup-cancel");
    settle(&mut rt);
    assert!(!there(&rt, "backup-confirm"));
    assert_eq!(world.head(), head);

    rt.click("backup-anyway");
    rt.frame(DT);
    settle(&mut rt);
    assert_ne!(world.head(), head);
    assert_eq!(world.head(), world.remote_head());
    assert!(!has(&rt, "are gone"));
    assert_eq!(world.git(&["ls-files"]), "Note.md");
}

#[test]
fn deletions_after_the_last_look_still_ask_before_they_are_backed_up() {
    let world = World::new();
    many_notes(&world, 30);
    let mut rt = world.app(true);
    open_view(&mut rt);
    let head = world.head();
    fs::remove_dir_all(world.vault.join("notes")).unwrap();
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(world.head(), head);
    assert!(there(&rt, "backup-confirm"));
    rt.click("backup-confirm");
    rt.frame(DT);
    settle(&mut rt);
    assert_ne!(world.head(), head);
}

#[test]
fn a_secret_is_left_out_until_it_is_backed_up_from_its_menu() {
    let world = World::new();
    world.write(".env", "TOKEN=1\n");
    let mut rt = world.app(true);
    open_view(&mut rt);
    assert_eq!(listed(&rt), [".env, left out"]);
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(world.git(&["ls-files"]), "Note.md");

    let [x, y, w, h] = element(&rt, "backup-row:.env").rect;
    rt.secondary_down(x + w / 2.0, y + h / 2.0);
    rt.secondary_up(x + w / 2.0, y + h / 2.0);
    settle(&mut rt);
    rt.click("menu-backup-include");
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(world.git(&["ls-files"]), ".env\nNote.md");
    assert_eq!(listed(&rt), Vec::<String>::new());
}

#[test]
fn thousands_of_changes_stay_a_short_list_of_rows() {
    let world = World::new();
    for i in 0..1200 {
        world.write(&format!("inbox/{i}.md"), "x\n");
    }
    let mut rt = world.app(true);
    open_view(&mut rt);
    shows(&rt, "1,200 changed since");
    let rows = listed(&rt).len();
    assert!(rows < 60, "only what can be seen is built: {rows}");
    rt.state.backups.changed();
    settle(&mut rt);
    rt.wheel(100.0, 400.0, -100_000.0);
    settle(&mut rt);
    shows(&rt, "and 700 more");
}

#[test]
fn switching_the_switch_in_settings_turns_it_on_for_this_mac_only() {
    let world = World::new();
    let mut rt = world.app_due(false);
    let root = rt.state.workspace.as_ref().unwrap().root.clone();
    crate::backups::settings::open(&mut rt.state, root.clone(), &mut Default::default());
    settle(&mut rt);
    shows(&rt, "Saves this folder with Git while Hibi is open.");
    // What only matters with backups on is closed up under the switch, out of reach.
    assert!(element(&rt, "ws-backup-every").inert);
    rt.click("ws-backups");
    settle(&mut rt);
    assert!(!element(&rt, "ws-backup-every").inert);
    shows(&rt, "How often");
    shows(&rt, "Not run yet.");
    // There is time to choose before anything is committed or pushed.
    let head = world.head();
    world.write("Note.md", "changed before choosing\n");
    a_minute(&mut rt);
    a_minute(&mut rt);
    assert_eq!(world.head(), head);
    assert!(rt.state.ui.prefs.workspace_prefs(&root).backups);
    assert!(
        !root.join(".hibi/workspace.json").exists(),
        "nothing travels"
    );

    assert_eq!(world.status().unwrap().interval, 1800);

    click_label(&mut rt, "15 min");
    settle(&mut rt);
    assert_eq!(
        rt.state.ui.prefs.workspace_prefs(&root).backup_minutes,
        Some(15)
    );
    // Written where every waker reads it, and the shorter wait starts at once.
    let status = world.status().unwrap();
    assert_eq!(status.interval, 900);
    assert!(status.next.unwrap() <= now() + 900);
    assert!(!root.join(".hibi/workspace.json").exists());

    // Read back by another launch.
    let again = State::load(None)
        .unwrap()
        .with_prefs(Some(world.home.join("app/preferences.json")));
    let mut prefs = again.ui.prefs.clone();
    prefs.read_workspace(&root).unwrap();
    let kept = prefs.workspace_prefs(&root);
    assert!(kept.backups && kept.backup_minutes == Some(15));

    // Off again, the daily settings are untouched and nothing runs.
    rt.click("ws-backups");
    settle(&mut rt);
    assert!(element(&rt, "ws-backup-every").inert);
    let head = world.head();
    world.write("Note.md", "x\n");
    a_minute(&mut rt);
    assert_eq!(world.head(), head);
}

#[test]
fn the_interval_in_the_repository_goes_before_what_was_chosen_here() {
    let world = World::new();
    let mut rt = world.app(true);
    let root = rt.state.workspace.as_ref().unwrap().root.clone();
    rt.state
        .ui
        .prefs
        .edit_workspace(&root, |w| w.backup_minutes = Some(15));
    let mut status = world.status().unwrap();
    status.interval = 3600;
    status.next = Some(now() + 3000);
    status.write(&world.vault.join(".git")).unwrap();
    open_view(&mut rt);
    shows(&rt, "in 50 min");
    world.write("Note.md", "x\n");
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    // A run keeps it.
    assert_eq!(world.status().unwrap().interval, 3600);
    crate::backups::settings::open(&mut rt.state, root, &mut Default::default());
    settle(&mut rt);
    let tree = rt.accessibility_tree();
    let chosen: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| format!("{:?}", node.toggled()) == "Some(True)")
        .filter_map(|(_, node)| node.label())
        .filter(|label| label.ends_with(" min"))
        .collect();
    assert_eq!(chosen, ["60 min"]);
}

#[test]
fn settings_saved_for_a_command_are_ignored() {
    let world = World::new();
    let root = world.vault.clone();
    let prefs = serde_json::json!({ "workspaces": { root.to_str().unwrap(): {
        "backups": true,
        "backupByCommand": true,
        "backupCommand": "my-job sync",
    } } });
    write(&world.home.join("app/preferences.json"), &prefs.to_string());
    world.not_due();
    world.write("Note.md", "by Hibi\n");
    let mut rt = world.app_over(&root, false);
    assert!(rt.state.ui.error.is_none(), "{:?}", rt.state.ui.error);
    world.overdue();
    a_minute(&mut rt);
    assert_eq!(world.head(), world.remote_head());
    assert_eq!(world.git(&["show", "HEAD:Note.md"]), "by Hibi");
}

/// The `hibi-backup` built beside these tests, if this run built the whole workspace.
fn hibi_backup(world: &World, args: &[&str]) -> Option<Command> {
    let exe = std::env::current_exe().ok()?;
    let program = exe.parent()?.parent()?.join("hibi-backup");
    if !program.is_file() {
        eprintln!("skipped: {} isn’t built", program.display());
        return None;
    }
    let mut command = Command::new(program);
    command
        .args(args)
        .arg(&world.vault)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .envs(environment(&world.home));
    Some(command)
}

#[test]
fn hibi_backup_runs_beside_the_app_and_the_view_shows_it() {
    let world = World::new();
    let mut rt = world.app(true);
    open_view(&mut rt);
    world.write("Note.md", "from a job\n");
    world.overdue();
    let Some(mut job) = hibi_backup(&world, &["--due"]) else {
        return;
    };
    let mut job = job.stdout(std::process::Stdio::null()).spawn().unwrap();
    // The app looks while the job runs: whoever gets the lock backs up, once.
    a_minute(&mut rt);
    assert!(job.wait().unwrap().success());
    rt.state.backups.changed();
    settle(&mut rt);
    assert_eq!(world.head(), world.remote_head());
    assert_eq!(world.git(&["rev-list", "--count", "HEAD"]), "2");
    shows(&rt, "Nothing to back up");
    assert!(!has(&rt, "failed"));
}

#[test]
fn what_is_typed_and_unsaved_survives_a_pull_by_hibi_backup() {
    let world = World::new();
    world.git_at(&world.home, &["clone", "-q", "remote.git", "other"]);
    for (key, value) in [("user.name", "Other"), ("user.email", "o@x.invalid")] {
        world.git_at(&world.other, &["config", key, value]);
    }
    write(&world.other.join("Note.md"), "theirs\ntwo\nthree\n");
    world.git_at(&world.other, &["commit", "-qam", "elsewhere"]);
    world.git_at(&world.other, &["push", "-q"]);
    let mut rt = world.app(true);
    rt.state.ui.prefs.autosave.enabled = false;
    open_note(&mut rt, &world, "Note.md");
    rt.ime(Ime::Commit("typed here ".into()));
    rt.frame(DT);
    let typed = rt.state.notes[0].edit.text.clone();
    assert!(typed.contains("typed here"));
    let Some(mut job) = hibi_backup(&world, &["--pull"]) else {
        return;
    };
    assert!(job.output().unwrap().status.success());
    let on_disk = fs::read_to_string(world.vault.join("Note.md")).unwrap();
    assert_eq!(on_disk, "theirs\ntwo\nthree\n");
    let deadline = Instant::now();
    while rt.state.notes[0].conflict.is_none() {
        assert!(deadline.elapsed() < Duration::from_secs(10), "no conflict");
        std::thread::sleep(Duration::from_millis(20));
        rt.frame(0.1);
    }
    assert_eq!(rt.state.notes[0].edit.text, typed);
    assert_eq!(
        fs::read_to_string(world.vault.join("Note.md")).unwrap(),
        on_disk,
        "neither side is written over"
    );
}

#[test]
fn two_workspaces_in_one_repository_both_have_their_turn() {
    let world = World::new();
    world.write("a/A.md", "a\n");
    world.write("b/B.md", "b\n");
    world.git(&["add", "-A"]);
    world.git(&["commit", "-q", "-m", "folders"]);
    world.git(&["push", "-q"]);
    let (a, b) = (world.vault.join("a"), world.vault.join("b"));
    let mut rt = world.app_over(&a, true);
    rt.state.recent = vec![a.clone(), b.clone()];
    rt.state.ui.prefs.edit_workspace(&b, |w| w.backups = true);
    world.write("a/A.md", "a changed\n");
    world.write("b/B.md", "b changed\n");
    world.write("Note.md", "outside both\n");
    rt.frame(4.0);
    settle(&mut rt);
    rt.frame(5.0);
    settle(&mut rt);
    assert_eq!(world.git(&["show", "HEAD:b/B.md"]), "b changed");
    assert_eq!(world.git(&["show", "HEAD~1:a/A.md"]), "a changed");
    assert_eq!(world.git(&["status", "--porcelain"]), " M Note.md");
    assert_eq!(world.head(), world.remote_head());
}

#[test]
fn switching_workspaces_during_a_run_leaves_each_its_own_state() {
    let world = World::new();
    let plain = world.home.join("plain");
    write(&plain.join("P.md"), "p\n");
    let started = world.home.join("started");
    let go = world.home.join("go");
    world.hook(&format!(
        "touch '{}'; while [ ! -e '{}' ]; do sleep 0.02; done",
        started.display(),
        go.display()
    ));
    world.write("Note.md", "slow\n");
    let mut rt = world.app(true);
    open_view(&mut rt);
    rt.click("backup-now");
    rt.frame(DT);
    while !started.exists() {
        rt.frame(0.1);
        std::thread::sleep(Duration::from_millis(5));
    }
    shows(&rt, "Backing up…");
    assert!(element(&rt, "backup-now").disabled);
    let first = rt.state.workspace.as_ref().unwrap().root.clone();
    // A workspace without backups has no view, so the sidebar leaves it.
    rt.state.open_workspace(&plain).unwrap();
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.view, View::Workspace);
    assert!(!there(&rt, "view-backups"));
    fs::write(&go, "").unwrap();
    settle(&mut rt);
    assert_eq!(world.head(), world.remote_head());
    rt.state.open_workspace(&first).unwrap();
    rt.frame(DT);
    open_view(&mut rt);
    shows(&rt, "Nothing to back up");
    assert!(!has(&rt, "Backing up…"));
}

#[test]
fn a_run_finishing_under_the_popover_keeps_what_is_being_typed() {
    let world = World::new();
    world.write("Note.md", "one\n");
    let mut rt = world.app_due(true);
    open_view(&mut rt);
    rt.click("backup-more");
    rt.frame(DT);
    rt.ime(Ime::Commit("half a".into()));
    rt.frame(DT);
    // The schedule runs meanwhile, without the message.
    rt.frame(4.0);
    settle(&mut rt);
    assert!(world.subject().starts_with("vault backup: "));
    assert!(rt.state.backups.popover);
    rt.ime(Ime::Commit(" thought".into()));
    rt.frame(DT);
    shows_field(&rt, "half a thought");
}

#[test]
fn a_folder_that_disappears_says_so_and_commits_nothing() {
    let world = World::new();
    world.write("sub/S.md", "s\n");
    world.git(&["add", "-A"]);
    world.git(&["commit", "-q", "-m", "sub"]);
    let sub = world.vault.join("sub");
    let mut rt = world.app_over(&sub, true);
    open_view(&mut rt);
    let head = world.head();
    fs::remove_dir_all(&sub).unwrap();
    rt.state.backups.changed();
    settle(&mut rt);
    shows(&rt, "This folder isn’t there.");
    assert!(!there(&rt, "backup-now"));
    a_minute(&mut rt);
    assert_eq!(world.head(), head);
}

#[test]
fn quitting_lets_a_commit_finish_without_waiting_for_long() {
    let world = World::new();
    let started = world.home.join("started");
    world.hook(&format!("touch '{}'; sleep 1", started.display()));
    world.write("Note.md", "quit\n");
    let mut rt = world.app(true);
    open_view(&mut rt);
    let remote = world.remote_head();
    rt.click("backup-now");
    rt.frame(DT);
    while !started.exists() {
        rt.frame(0.1);
        std::thread::sleep(Duration::from_millis(5));
    }
    let asked = Instant::now();
    crate::backups::quit(&mut rt.state);
    assert!(asked.elapsed() < Duration::from_millis(2500));
    assert_eq!(world.git(&["show", "HEAD:Note.md"]), "quit");
    assert_eq!(world.remote_head(), remote, "the push waits for next time");
    // And it is still owed.
    let status = world.status().unwrap();
    assert!(status.next.unwrap() <= now());

    // The schedule would take that up at once, under the hook below.
    world.not_due();
    // A commit that takes longer than that doesn't hold the app.
    let go = world.home.join("go");
    fs::remove_file(&started).unwrap();
    world.hook(&format!(
        "touch '{}'; while [ ! -e '{}' ]; do sleep 0.02; done",
        started.display(),
        go.display()
    ));
    world.write("Note.md", "slow quit\n");
    rt.state.backups.changed();
    settle(&mut rt);
    rt.click("backup-now");
    rt.frame(DT);
    while !started.exists() {
        rt.frame(0.1);
        std::thread::sleep(Duration::from_millis(5));
    }
    let asked = Instant::now();
    crate::backups::quit(&mut rt.state);
    assert!(asked.elapsed() < Duration::from_millis(2500));
    fs::write(&go, "").unwrap();
    let deadline = Instant::now();
    while world.git(&["show", "HEAD:Note.md"]) != "slow quit" {
        assert!(deadline.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    // The thread tidies up after itself before the test's folder goes.
    while world.vault.join(".git/hibi-backup.lock").exists() {
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_title_bar_makes_room_only_with_backups_and_keeps_the_saved_width() {
    let world = World::new();
    for on in [false, true] {
        let mut rt = world.app(on);
        rt.state.ui.prefs.sidebar_width = Some(256);
        rt.frame(DT);
        settle(&mut rt);
        let sidebar = element(&rt, "files").rect;
        let min = if on {
            crate::sidebar::resize::LEFT_MIN_WIDTH_WITH_BACKUPS
        } else {
            crate::sidebar::resize::LEFT_MIN_WIDTH
        };
        assert_eq!(sidebar[2], min);
        assert_eq!(rt.state.ui.prefs.sidebar_width, Some(256), "kept");
        let toggle = element(&rt, "files-toggle").rect;
        assert!(toggle[0] + toggle[2] <= sidebar[2] - 7.0, "{toggle:?}");
        let last = if on { "view-backups" } else { "view-search" };
        let last = element(&rt, last).rect;
        assert!(last[0] + last[2] <= toggle[0], "{last:?} {toggle:?}");
    }
}

#[test]
fn lowercase_interface_applies() {
    let world = World::new();
    world.write("Note.md", "x\n");
    let mut rt = world.app(true);
    rt.state.ui.prefs.lowercase_ui = true;
    open_view(&mut rt);
    for text in ["backups", "back up now", "1 changed since", "pushed "] {
        shows(&rt, text);
    }
    assert!(has(&rt, "Note"), "names stay as they are");
    let summary = rt
        .state
        .backups
        .known(&world.vault)
        .unwrap()
        .summary
        .as_ref();
    assert!(matches!(summary, Some(Summary::Repository(_))));
    let _ = panes::View::default();
}

#[test]
fn a_question_about_deletions_is_withdrawn_with_its_workspace() {
    let world = World::new();
    many_notes(&world, 30);
    fs::remove_dir_all(world.vault.join("notes")).unwrap();
    let plain = world.home.join("plain");
    write(&plain.join("P.md"), "p\n");
    let mut rt = world.app(true);
    open_view(&mut rt);
    let head = world.head();
    rt.click("backup-now");
    rt.frame(DT);
    assert!(there(&rt, "backup-confirm"));
    assert!(rt.state.modal(), "shortcuts wait for the answer");
    rt.state.open_workspace(&plain).unwrap();
    rt.frame(DT);
    rt.frame(DT);
    assert!(!there(&rt, "backup-confirm"));
    assert!(!rt.state.modal());
    assert_eq!(world.head(), head);
}

#[test]
fn a_scheduled_backup_leaves_unsaved_notes_alone_with_autosave_off() {
    let world = World::new();
    world.write("Other.md", "on disk\n");
    let mut rt = world.app(true);
    rt.state.ui.prefs.autosave.enabled = false;
    open_view(&mut rt);
    open_note(&mut rt, &world, "Note.md");
    rt.ime(Ime::Commit("typed ".into()));
    rt.frame(DT);

    let head = world.head();
    world.overdue();
    a_minute(&mut rt);
    assert_ne!(world.head(), head, "what is on disk is backed up");
    assert_eq!(world.git(&["show", "HEAD:Other.md"]), "on disk");
    assert_eq!(world.git(&["show", "HEAD:Note.md"]), "one\ntwo\nthree");
    assert_eq!(
        fs::read_to_string(world.vault.join("Note.md")).unwrap(),
        "one\ntwo\nthree\n"
    );
    assert!(rt.state.notes[0].changed(), "still unsaved");
    assert_eq!(listed(&rt), ["Note, changed"]);
    assert!(!has(&rt, "Nothing was backed up."));

    // Asking saves first.
    rt.click("backup-now");
    rt.frame(DT);
    settle(&mut rt);
    assert!(!rt.state.notes[0].changed());
    assert!(world.git(&["show", "HEAD:Note.md"]).contains("typed"));
}

#[test]
fn a_file_that_is_not_backed_up_says_left_out_and_why() {
    let world = World::new();
    world.write(".env", "TOKEN=1\n");
    fs::File::create(world.vault.join("film.bin"))
        .unwrap()
        .set_len(101 * 1024 * 1024)
        .unwrap();
    world.git_at(&world.vault, &["init", "-q", "inner"]);
    world.write("inner/Inside.md", "theirs\n");
    let mut rt = world.app(true);
    open_view(&mut rt);
    // They aren't counted among what will be backed up.
    shows(&rt, "Nothing to back up");
    for (row, why) in [
        (".env", "Looks like a secret"),
        ("film.bin", "Too large to back up"),
        ("inner/", "An embedded repository"),
    ] {
        let row = element(&rt, &format!("backup-row:{row}"));
        assert!(row.label.unwrap().ends_with(", left out"));
        let help = row.help.unwrap();
        assert!(help.contains(why), "{help}");
    }
}

/// Frames come only when the app asked to be woken, as in a window nobody is touching.
fn idle(rt: &mut Runtime<State>, seconds: f64) {
    let mut left = seconds;
    rt.frame(DT);
    while left > 0.0 {
        let next = rt.wake_deadline().map(|at| at - rt.clock());
        let Some(wait) = next.map(|wait| wait.max(DT)).filter(|&wait| wait <= left) else {
            return;
        };
        std::thread::sleep(Duration::from_millis(20));
        rt.frame(wait);
        left -= wait;
    }
}

#[test]
fn the_settings_page_reads_the_folder_again_without_being_touched() {
    let world = World::new();
    world.git(&["config", "--unset", "user.name"]);
    let mut rt = world.app(true);
    let root = rt.state.workspace.as_ref().unwrap().root.clone();
    crate::backups::settings::open(&mut rt.state, root, &mut Default::default());
    settle(&mut rt);
    assert!(
        there(&rt, "ws-setting-backup-identity"),
        "{:#?}",
        texts(&rt)
    );
    rt.click("ws-backup-identity-save");
    idle(&mut rt, 20.0);
    assert!(
        !there(&rt, "ws-setting-backup-identity"),
        "the name was written, and the page still asks for it: {:#?}",
        texts(&rt)
    );
}

#[test]
fn a_backup_comes_due_and_runs_in_a_window_left_alone() {
    let world = World::new();
    world.write("Note.md", "changed\n");
    let head = world.head();
    let mut rt = world.app_due(true);
    idle(&mut rt, 45.0);
    assert_ne!(world.head(), head, "nothing ran");
    assert_eq!(world.remote_head(), world.head());
}

#[test]
fn picking_the_config_files_interval_again_ends_the_change() {
    for stated in [30, 15] {
        let world = World::new();
        world.not_due();
        let root = world.vault.canonicalize().unwrap();
        let config = world.home.join("config.json");
        let said = serde_json::json!({ "workspaces": { root.to_str().unwrap(): {
            "backups": true, "backupMinutes": stated,
        } } });
        write(&config, &said.to_string());
        let mut state = State::load(None).unwrap();
        state.use_prefs(crate::prefs::Prefs::load_with(
            Some(world.home.join("app/preferences.json")),
            crate::prefs::read_config(Some(&config), None),
        ));
        for (key, value) in environment(&world.home) {
            state.backups.env.push((key.into(), value.into()));
        }
        state.open_workspace(&world.vault).unwrap();
        let mut rt = runtime(state);
        crate::backups::settings::open(&mut rt.state, root.clone(), &mut Default::default());
        settle(&mut rt);
        let (first, back) = if stated == 30 {
            ("15 min", "30 min")
        } else {
            ("30 min", "15 min")
        };
        click_label(&mut rt, first);
        settle(&mut rt);
        assert_eq!(rt.state.ui.prefs.differences().len(), 1, "{stated}");
        let minutes = if stated == 30 { 15 } else { 30 };
        assert_eq!(world.status().unwrap().interval, minutes * 60, "{stated}");
        click_label(&mut rt, back);
        settle(&mut rt);
        assert!(rt.state.ui.prefs.differences().is_empty(), "{stated}");
        assert_eq!(world.status().unwrap().interval, stated * 60, "{stated}");
    }
}
