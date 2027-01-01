//! Connecting to a remote and backing up while closed, through `Runtime`. `ssh`, `gh` and
//! `launchctl` are stand-ins and every server is a folder, so nothing reaches a network or
//! launchd.

use std::collections::BTreeMap;

use super::*;
use crate::backups::closed::{Host, Unavailable};
use crate::backups::connect::GhFrom;
use hibi_workspace::agent::{LABEL, Launchd};

const SSH: &str = include_str!("../../../../hibi-workspace/src/backup/tests/ssh.sh");

/// `gh`, which does what `$HIBI_TEST_SERVERS/gh` says it should.
const GH: &str = r#"#!/bin/sh
root="$HIBI_TEST_SERVERS"
echo "gh $*" >>"$root/log"
case "$1 $2" in
    "auth status")
        [ -f "$root/gh.signed-out" ] || exit 0
        echo "You are not logged into any GitHub hosts. To log in, run: gh auth login" >&2
        exit 1 ;;
    "repo create")
        if [ -f "$root/gh.fails" ]; then cat "$root/gh.fails" >&2; exit 1; fi
        git init -q --bare "$root/github.com/you/$3" || exit 1
        echo "https://github.com/you/$3" ;;
    *) exit 2 ;;
esac"#;

/// `launchctl`, keeping what is loaded as files of `$dir/loaded`.
const LAUNCHCTL: &str = r#"dir=$(dirname "$0")
case $1 in
    list)
        printf 'PID\tStatus\tLabel\n'
        for job in "$dir"/loaded/*; do
            [ -f "$job" ] && printf -- '-\t0\t%s\n' "${job##*/}"
        done ;;
    print) cat "$dir/loaded/${2##*/}" 2>/dev/null || exit 113 ;;
    print-disabled) cat "$dir/disabled" 2>/dev/null ;;
    bootstrap) echo "gui = {}" >"$dir/loaded/$(basename "$3" .plist)" ;;
    bootout) rm "$dir/loaded/${2##*/}" ;;
esac
exit 0"#;

/// A world whose workspace has no remote yet, with servers to connect it to.
struct Lone {
    world: World,
    servers: PathBuf,
}

impl Lone {
    fn new() -> Self {
        let world = World::new();
        world.git(&["remote", "remove", "origin"]);
        let servers = world.home.join("servers");
        world.script(
            &servers.join("bin/gh"),
            GH.trim_start_matches("#!/bin/sh\n"),
        );
        write(&servers.join("bin/ssh"), SSH);
        fs::set_permissions(servers.join("bin/ssh"), fs::Permissions::from_mode(0o755)).unwrap();
        Self { world, servers }
    }

    /// A bare repository on a server, empty.
    fn repository(&self, at: &str) -> PathBuf {
        let path = self.servers.join(at);
        fs::create_dir_all(&path).unwrap();
        self.world.git_at(&path, &["init", "-q", "--bare"]);
        path
    }

    fn app(&self, on: bool, gh: bool) -> Runtime<State> {
        let mut rt = self.world.app(on);
        let env = &mut rt.state.backups.env;
        let mut set = |key: &str, value: String| env.push((key.into(), value.into()));
        let at = |path: PathBuf| path.to_string_lossy().into_owned();
        set("HIBI_TEST_SERVERS", at(self.servers.clone()));
        set("GIT_SSH_COMMAND", at(self.servers.join("bin/ssh")));
        // Whatever goes wrong here, no other transport is ever used.
        set("GIT_ALLOW_PROTOCOL", "ssh:file".into());
        set("GIT_CONFIG_COUNT", "1".into());
        set(
            "GIT_CONFIG_KEY_0",
            "url.ssh://https.github.com/.insteadOf".into(),
        );
        set("GIT_CONFIG_VALUE_0", "https://github.com/".into());
        if gh {
            rt.state.backups.gh = GhFrom::At(self.servers.join("bin/gh"));
        }
        rt
    }

    fn log(&self) -> String {
        fs::read_to_string(self.servers.join("log")).unwrap_or_default()
    }
}

fn root(rt: &Runtime<State>) -> PathBuf {
    rt.state.workspace.as_ref().unwrap().root.clone()
}

/// Opens the dialog from the panel.
fn open_dialog(rt: &mut Runtime<State>) {
    open_view(rt);
    shows(rt, "Saved on this Mac only");
    rt.click("backup-connect");
    settle(rt);
    assert!(there(rt, "remote-address"), "{:#?}", texts(rt));
}

fn connect_to(rt: &mut Runtime<State>, address: &str) {
    rt.ime(Ime::Commit(address.into()));
    rt.frame(DT);
    press(rt, Key::Enter);
    settle(rt);
}

fn said(rt: &Runtime<State>, key: &str) -> String {
    element(rt, key).text.unwrap_or_default()
}

#[test]
fn a_repository_is_connected_from_the_panel_and_pushed_to() {
    let lone = Lone::new();
    let at = lone.repository("github.com/you/notes");
    let mut rt = lone.app(true, false);
    open_dialog(&mut rt);
    // Without gh, only the address, and one way to make a repository in the browser.
    assert!(!there(&rt, "remote-create"));
    assert!(there(&rt, "remote-on-github"));
    shows(&rt, "warns you if the repository is public");
    connect_to(&mut rt, "you/notes");
    assert!(there(&rt, "remote-done"), "{:#?}", texts(&rt));
    assert_eq!(said(&rt, "remote-connected"), "Connected, via SSH.");
    assert_eq!(
        lone.world.git_at(&at, &["rev-parse", "main"]),
        lone.world.head()
    );
    assert_eq!(
        lone.world.git(&["remote", "get-url", "origin"]),
        "git@github.com:you/notes.git"
    );
    rt.click("remote-close");
    settle(&mut rt);
    assert!(!there(&rt, "remote-done"));
    shows(&rt, "Pushed");
    shows(&rt, "via SSH");
    assert!(!there(&rt, "backup-connect"));

    // `via SSH` opens it again, with the quiet way to the other one.
    rt.click("backup-via");
    settle(&mut rt);
    assert_eq!(said(&rt, "remote-connected"), "Connected, via SSH.");
    rt.click("remote-switch");
    settle(&mut rt);
    assert_eq!(said(&rt, "remote-connected"), "Connected, via HTTPS.");
    assert_eq!(
        lone.world.git(&["remote", "get-url", "origin"]),
        "https://github.com/you/notes.git"
    );
    assert!(lone.log().contains("https git-receive-pack"));
}

#[test]
fn a_way_that_does_not_work_is_not_switched_to() {
    let lone = Lone::new();
    lone.repository("github.com/you/notes");
    let mut rt = lone.app(true, false);
    open_dialog(&mut rt);
    connect_to(&mut rt, "you/notes");
    write(
        &lone.servers.join("github.com/https.fails"),
        "fatal: Authentication failed\n",
    );
    let url = lone.world.git(&["remote", "get-url", "origin"]);
    rt.click("remote-switch");
    settle(&mut rt);
    assert_eq!(
        said(&rt, "remote-switch-failed"),
        "HTTPS isn’t set up on this Mac, so backups still use SSH."
    );
    assert_eq!(said(&rt, "remote-connected"), "Connected, via SSH.");
    assert_eq!(lone.world.git(&["remote", "get-url", "origin"]), url);

    // Nothing changed, so it isn't said again once the dialog has been left.
    rt.click("remote-close");
    settle(&mut rt);
    rt.click("backup-via");
    settle(&mut rt);
    assert!(!there(&rt, "remote-switch-failed"));
    rt.click("remote-close");

    // The same in Settings.
    let root = rt.state.workspace.as_ref().unwrap().root.clone();
    crate::backups::settings::open(&mut rt.state, root.clone(), &mut Default::default());
    settle(&mut rt);
    rt.click("remote");
    settle(&mut rt);
    rt.click("remote-switch");
    settle(&mut rt);
    shows(&rt, "so backups still use SSH");
    rt.click("remote-close");
    rt.state.ui.open = false;
    settle(&mut rt);
    crate::backups::settings::open(&mut rt.state, root, &mut Default::default());
    settle(&mut rt);
    rt.click("remote");
    settle(&mut rt);
    assert!(there(&rt, "remote-done"));
    assert!(!there(&rt, "remote-switch-failed"));
}

#[test]
fn a_public_repository_is_warned_about_before_anything_is_written() {
    let lone = Lone::new();
    let at = lone.repository("github.com/you/notes");
    write(&at.with_file_name("notes.public"), "");
    let mut rt = lone.app(true, false);
    open_dialog(&mut rt);
    connect_to(&mut rt, "you/notes");
    shows(&rt, "Anyone can read this repository.");
    shows(&rt, "Connect anyway");
    assert_eq!(lone.world.git(&["remote"]), "");
    rt.click("remote-back");
    settle(&mut rt);
    assert!(there(&rt, "remote-address"));
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    rt.click("remote-agree");
    settle(&mut rt);
    assert!(there(&rt, "remote-done"), "{:#?}", texts(&rt));
    assert_eq!(
        lone.world.git_at(&at, &["rev-parse", "main"]),
        lone.world.head()
    );
}

#[test]
fn each_failure_is_one_line_and_leaves_the_folder_as_it_was() {
    let lone = Lone::new();
    let mut rt = lone.app(true, false);
    open_dialog(&mut rt);
    for (typed, expected) in [
        ("-oProxyCommand=id", "That isn’t a repository address."),
        ("you/nothing", "No repository there"),
    ] {
        for _ in 0..80 {
            press(&mut rt, Key::Backspace);
        }
        connect_to(&mut rt, typed);
        let line = said(&rt, "remote-failed");
        assert!(line.contains(expected), "{typed}: {line}");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.focused && e.label.as_deref() == Some("Repository address"))
        );
    }
    assert_eq!(lone.world.git(&["remote"]), "");
}

#[test]
fn a_password_in_a_pasted_address_is_dropped_and_said() {
    let lone = Lone::new();
    let mut rt = lone.app(true, false);
    open_dialog(&mut rt);
    connect_to(&mut rt, "https://me:hunter2@github.com/you/nothing");
    assert!(there(&rt, "remote-note"), "{:#?}", texts(&rt));
    let shown = rt
        .elements()
        .into_iter()
        .map(|e| format!("{:?}{:?}{:?}", e.text, e.label, e.help))
        .collect::<String>();
    assert!(!shown.contains("hunter2"), "{shown}");
    let typed = &rt.state.backups.remote.as_ref().unwrap().address.text;
    assert!(!typed.contains("hunter2"), "{typed}");
    assert!(!lone.log().contains("hunter2"));
}

#[test]
fn gh_makes_a_private_repository_and_connects_to_it() {
    let lone = Lone::new();
    let mut rt = lone.app(true, true);
    open_dialog(&mut rt);
    assert!(there(&rt, "remote-create"), "{:#?}", texts(&rt));
    assert!(!there(&rt, "remote-on-github"));
    write(
        &lone.servers.join("gh.fails"),
        "GraphQL: Name already exists on this account (createRepository)\n",
    );
    rt.click("remote-create");
    settle(&mut rt);
    assert!(said(&rt, "remote-create-failed").starts_with("vault already exists."));
    fs::remove_file(lone.servers.join("gh.fails")).unwrap();
    rt.click("remote-create");
    settle(&mut rt);
    assert!(there(&rt, "remote-done"), "{:#?}", texts(&rt));
    assert!(lone.log().contains("gh repo create vault --private"));
    assert_eq!(
        lone.world.git_at(
            &lone.servers.join("github.com/you/vault"),
            &["rev-parse", "main"]
        ),
        lone.world.head()
    );
}

#[test]
fn signed_out_of_gh_is_like_not_having_it() {
    let lone = Lone::new();
    write(&lone.servers.join("gh.signed-out"), "");
    let mut rt = lone.app(true, true);
    open_dialog(&mut rt);
    assert!(!there(&rt, "remote-create"));
    assert!(there(&rt, "remote-on-github"));
}

#[test]
fn the_dialog_goes_with_its_folder_and_its_switch() {
    let lone = Lone::new();
    let mut rt = lone.app(true, false);
    open_dialog(&mut rt);
    let root = root(&rt);
    rt.state
        .ui
        .prefs
        .edit_workspace(&root, |w| w.backups = false);
    settle(&mut rt);
    assert!(rt.state.backups.remote.is_none());
    assert!(!there(&rt, "remote-address"));
}

/// A launchd of its own, and an app that could be what its jobs run.
struct Machine {
    dir: PathBuf,
}

impl Machine {
    fn new(world: &World) -> Self {
        let dir = world.home.join("machine");
        fs::create_dir_all(dir.join("loaded")).unwrap();
        world.script(&dir.join("launchctl"), LAUNCHCTL);
        Self { dir }
    }

    fn host(&self, program: Result<PathBuf, Unavailable>) -> Host {
        Host {
            launchd: Some(Launchd {
                launchctl: self.dir.join("launchctl"),
                agents: self.dir.join("agents"),
            }),
            program,
            log: self.dir.join("log/backup.log"),
            env: BTreeMap::new(),
        }
    }

    fn installed(&self) -> Host {
        self.host(Ok(
            "/Applications/Hibi.app/Contents/MacOS/hibi-backup".into()
        ))
    }

    fn plist(&self) -> Option<String> {
        fs::read_to_string(self.dir.join(format!("agents/{LABEL}.plist"))).ok()
    }

    fn loaded(&self) -> bool {
        self.dir.join("loaded").join(LABEL).exists()
    }

    /// A job someone else made, backing up `folder`.
    fn theirs(&self, folder: &Path) {
        write(
            &self.dir.join("loaded/org.example.backup"),
            &format!(
                "gui/501/org.example.backup = {{\n\tprogram = /bin/hibi-backup\n\targuments = {{\n\
                 \t\t/bin/hibi-backup\n\t\t--due\n\t\t{}\n\t}}\n\trun interval = 60 seconds\n}}\n",
                folder.display()
            ),
        );
    }
}

/// Says the other thing in "even when Hibi is closed" or "while Hibi is open".
fn flip_closed(rt: &mut Runtime<State>) {
    let value = if when_closed(rt) {
        "while Hibi is open"
    } else {
        "even when Hibi is closed"
    };
    choose(rt, "backupsWhenClosed", value);
}

/// The folder's page of the settings.
fn open_page(rt: &mut Runtime<State>) {
    let root = root(rt);
    rt.state.recent = vec![root.clone()];
    crate::backups::settings::open(&mut rt.state, root, &mut Default::default());
    settle(rt);
    rt.frame(DT);
}

fn when_closed(rt: &Runtime<State>) -> bool {
    let root = root(rt);
    rt.state.ui.prefs.workspace_prefs(&root).backups_when_closed
}

#[test]
fn the_switch_adds_the_job_and_takes_it_away() {
    let world = World::new();
    let machine = Machine::new(&world);
    let mut rt = world.app(true);
    rt.state.backups.closed.host = Some(machine.installed());
    open_page(&mut rt);
    assert!(!machine.loaded());
    flip_closed(&mut rt);
    assert!(when_closed(&rt));
    assert!(machine.loaded());
    assert!(
        machine
            .plist()
            .unwrap()
            .contains("<string>--closed</string>")
    );
    flip_closed(&mut rt);
    assert!(!machine.loaded());
    assert_eq!(machine.plist(), None);

    // Turning backups off takes it away too, and on again brings it back.
    flip_closed(&mut rt);
    rt.click("ws-backups");
    settle(&mut rt);
    assert!(!machine.loaded());
    rt.click("ws-backups");
    settle(&mut rt);
    assert!(machine.loaded());

    // A folder taken off the list isn't backed up behind the person's back.
    let root = root(&rt);
    rt.state.forget_workspace(&root);
    settle(&mut rt);
    assert!(!machine.loaded());
    assert!(!rt.state.ui.prefs.workspace_prefs(&root).backups_when_closed);
}

#[test]
fn another_job_for_the_folder_is_said_and_nothing_is_added() {
    let world = World::new();
    let machine = Machine::new(&world);
    machine.theirs(&world.vault.canonicalize().unwrap());
    let mut rt = world.app(true);
    rt.state.backups.closed.host = Some(machine.installed());
    open_page(&mut rt);
    let word = element(&rt, "backupsWhenClosed");
    assert!(word.label.unwrap().ends_with("even when Hibi is closed"));
    let help = word.help.unwrap();
    assert_eq!(help, "The launchd job org.example.backup does it");
    // Someone else's job can't be turned off from here, and choosing what it does adds nothing.
    choose(&mut rt, "backupsWhenClosed", "while Hibi is open");
    choose(&mut rt, "backupsWhenClosed", "even when Hibi is closed");
    assert!(!when_closed(&rt));
    assert_eq!(machine.plist(), None);
}

#[test]
fn a_job_that_reads_the_settings_leaves_the_switch_working() {
    let world = World::new();
    let machine = Machine::new(&world);
    // As the Home Manager module declares it, here with a development build of the app.
    write(
        &machine
            .dir
            .join("loaded/org.nix-community.home.hibi-backup"),
        "gui/501/x = {\n\tprogram = /bin/sh\n\targuments = {\n\t\t/bin/sh\n\t\t-c\n\
         \t\t/bin/wait4path /nix/store && exec /nix/store/x/bin/hibi-backup --closed --notify\n\
         \t}\n\trun interval = 60 seconds\n}\n",
    );
    let mut rt = world.app(true);
    rt.state.backups.closed.host = Some(machine.host(Err(Unavailable::Development)));
    open_page(&mut rt);
    assert!(!texts(&rt).iter().any(|text| text.contains("launchd job")));
    flip_closed(&mut rt);
    assert!(when_closed(&rt));
    assert_eq!(
        element(&rt, "backupsWhenClosed").help.as_deref(),
        Some("The launchd job org.nix-community.home.hibi-backup does it")
    );
    flip_closed(&mut rt);
    assert!(!when_closed(&rt));
    flip_closed(&mut rt);
    assert!(when_closed(&rt), "and on again");
    assert_eq!(machine.plist(), None);
}

#[test]
fn a_development_build_says_why_it_cannot() {
    let world = World::new();
    let machine = Machine::new(&world);
    let mut rt = world.app(true);
    rt.state.backups.closed.host = Some(machine.host(Err(Unavailable::Development)));
    open_page(&mut rt);
    // The menu says why, under the choice that can't be made.
    rt.click("backupsWhenClosed");
    settle(&mut rt);
    shows(&rt, "This is a development build.");
    click_label(&mut rt, "even when Hibi is closed");
    settle(&mut rt);
    assert!(!when_closed(&rt));
    assert_eq!(machine.plist(), None);
}

#[test]
fn a_job_turned_off_in_system_settings_is_said() {
    let world = World::new();
    let machine = Machine::new(&world);
    write(
        &machine.dir.join("disabled"),
        &format!("disabled services = {{\n\t\"{LABEL}\" => disabled\n}}\n"),
    );
    let mut rt = world.app(true);
    rt.state.backups.closed.host = Some(machine.installed());
    open_page(&mut rt);
    flip_closed(&mut rt);
    shows(&rt, "Turned off in System Settings, under Login Items");
    assert_eq!(machine.plist(), None);
}

#[test]
fn a_repository_is_connected_from_the_folders_page() {
    let lone = Lone::new();
    lone.repository("github.com/you/notes");
    let mut rt = lone.app(true, false);
    open_page(&mut rt);
    shows(&rt, "on this Mac only.");
    rt.click("remote");
    settle(&mut rt);
    connect_to(&mut rt, "you/notes");
    assert!(there(&rt, "remote-done"), "{:#?}", texts(&rt));
    rt.click("remote-close");
    settle(&mut rt);
    assert!(rt.state.ui.open, "still in Settings");
    rt.click("remote");
    settle(&mut rt);
    assert_eq!(said(&rt, "remote-connected"), "Connected, via SSH.");
    rt.click("remote-switch");
    settle(&mut rt);
    assert_eq!(said(&rt, "remote-connected"), "Connected, via HTTPS.");
}

#[test]
fn words_go_with_their_switch_keep_their_value_and_leave_focus() {
    let world = World::new();
    let machine = Machine::new(&world);
    let mut rt = world.app(true);
    rt.state.backups.closed.host = Some(machine.installed());
    open_page(&mut rt);
    flip_closed(&mut rt);

    rt.click("ws-backups");
    settle(&mut rt);
    shows(&rt, "Saves this folder with Git");
    assert!(!there(&rt, "backupMinutes") && !there(&rt, "backupsWhenClosed"));
    for _ in 0..60 {
        press(&mut rt, Key::Tab);
        let inside = rt.elements().into_iter().any(|e| {
            e.focused
                && e.key
                    .as_deref()
                    .is_some_and(|key| key == "backupMinutes" || key == "backupsWhenClosed")
        });
        assert!(!inside, "focus reached a word that isn't said");
    }
    rt.click("ws-backups");
    settle(&mut rt);
    assert!(there(&rt, "backupMinutes"));
    assert!(when_closed(&rt), "the value was kept");
}

#[test]
fn a_word_of_a_row_that_is_off_is_found_by_its_old_name_and_marked() {
    let world = World::new();
    let mut rt = world.app(false);
    rt.state.ui.prefs.autosave.enabled = false;
    command(&mut rt, ',');
    rt.click("settings-search");
    rt.ime(Ime::Commit("save after".into()));
    settle(&mut rt);
    assert!(!there(&rt, "autosave.delay"));
    rt.click("search-hit-setting-autosave-delay");
    settle(&mut rt);
    shows(&rt, "When on, saves 2 seconds after you stop typing");
    assert!(there(&rt, "autosave.delay"));
    let row = element(&rt, "setting-autosave-enabled").rect;
    assert!(row[1] >= 0.0 && row[1] < 720.0, "{row:?}");

    rt.click("autosave-enabled");
    settle(&mut rt);
    shows(&rt, "Saves 2 seconds after you stop typing");
}

#[test]
fn modal_options_show_wherever_modal_keys_are_used() {
    let world = World::new();
    let mut rt = world.app(false);
    command(&mut rt, ',');
    rt.click("settings-editor");
    settle(&mut rt);
    assert!(!there(&rt, "editor.vimStartInInsert"));
    // A folder with Vim keys of its own is reason enough.
    let root = root(&rt);
    rt.update(move |s: &mut State, _| {
        s.ui.prefs.edit_workspace(&root, |w| {
            w.keys = Some(crate::prefs::Keybindings::Vim);
        });
    });
    settle(&mut rt);
    assert!(there(&rt, "editor.vimStartInInsert"));
}
