//! Restart to update with stand-ins in temporary folders: bundles whose program is a shell
//! script, signed as a real app is, an `open` that runs them, and real processes throughout.
//! Nothing here touches the installed app, the person's data or Launch Services.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};

use super::bundle::{self, Look};
use super::handover::{self, Arrival};
use super::{Host, IDENTIFIER};
use crate::app;
use crate::panes::View;
use crate::session::{State, Tab};

const DT: f64 = 1.0 / 60.0;

// ---- Stand-ins ----------------------------------------------------------------------------

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().canonicalize().unwrap().join(rel)
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.path(rel)).unwrap_or_default()
    }

    fn script(&self, rel: &str, body: &str) -> PathBuf {
        let path = self.write(rel, &format!("#!/bin/sh\n{body}\n"));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
}

fn run(program: &str, args: &[&std::ffi::OsStr]) {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn sign(app: &Path) {
    let args = ["--force", "--sign", "-"].map(std::ffi::OsStr::new);
    let mut args = args.to_vec();
    args.push(app.as_os_str());
    run("/usr/bin/codesign", &args);
}

/// An app at `at` whose program is the script `body`, signed.
fn make(at: &Path, body: &str, handover: bool) {
    let program = at.join("Contents/MacOS/hibi-native");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let handover = if handover {
        "<key>HibiHandover</key><integer>1</integer>"
    } else {
        ""
    };
    fs::write(
        at.join("Contents/Info.plist"),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{IDENTIFIER}</string>
<key>CFBundleExecutable</key><string>hibi-native</string>
<key>CFBundlePackageType</key><string>APPL</string>
{handover}
</dict></plist>"#
        ),
    )
    .unwrap();
    sign(at);
}

/// Replaces the app as tools/install-native does: the new one built beside it, then moved in.
fn install(dir: &Dir, at: &Path, body: &str) {
    let next = dir.path("scratch/Next.app");
    let _ = fs::remove_dir_all(next.parent().unwrap());
    make(&next, body, true);
    bundle::swap(&next, at).unwrap();
}

const OLD: &str = "exit 0 # old";

/// What a new build does: passes the try, then takes the session up and stays a moment.
fn working(dir: &Dir) -> String {
    format!(
        r#"case "$*" in *--snap*) exit 0 ;; esac
echo "$0" >>'{}'
[ -n "$HIBI_HANDOVER" ] || exit 0
echo $$ >"$HIBI_HANDOVER/claim"
: >"$HIBI_HANDOVER/ready"
sleep 1"#,
        dir.path("launched").display()
    )
}

/// `open -n --env K=V... APP`, without Launch Services: runs the app's program on the side.
fn stand_in_open(dir: &Dir) -> PathBuf {
    dir.script(
        "bin/open",
        &format!(
            r#"shift
while [ "$1" = --env ]; do export "$2"; shift 2; done
echo "$1" >>'{}'
[ -x "$1/Contents/MacOS/hibi-native" ] || exit 1
"$1/Contents/MacOS/hibi-native" >/dev/null 2>&1 </dev/null &"#,
            dir.path("opened").display()
        ),
    )
}

fn stand_in_notify(dir: &Dir) -> PathBuf {
    dir.script(
        "bin/notify",
        &format!("echo \"$*\" >>'{}'", dir.path("notified").display()),
    )
}

/// A process standing for the running Hibi, which the helper waits for.
struct Old(Child);

impl Old {
    fn start() -> Self {
        Self(
            Command::new("/bin/sleep")
                .arg("120")
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    fn quit(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Old {
    fn drop(&mut self) {
        self.quit();
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let since = Instant::now();
    while !done() {
        assert!(
            since.elapsed() < Duration::from_secs(30),
            "waited for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// An app installed at `Apps/Hibi.app`, and a Hibi running the old build of it over a
/// workspace, with its data in `data`.
struct Running {
    rt: Runtime<State>,
    dir: Dir,
    app: PathBuf,
    old: Old,
}

fn load(dir: &Dir) -> State {
    let mut state = State::load(None).unwrap();
    state.use_history(dir.path("data/history"));
    state.remote.folder = Some(dir.path("data"));
    state
}

fn host(dir: &Dir, app: &Path, pid: u32) -> Host {
    Host {
        bundles: vec![app.to_owned()],
        running: bundle::build(app).unwrap(),
        pid,
        folder: dir.path("data"),
        open: stand_in_open(dir),
        notify: stand_in_notify(dir),
        patience: Duration::from_secs(10),
    }
}

fn start_with(change: impl FnOnce(&mut State)) -> Running {
    let dir = Dir::new();
    fs::create_dir_all(dir.path("data")).unwrap();
    for (name, text) in [
        ("Alpha.md", "# Alpha\n\nfirst line\nsecond line\n"),
        ("Beta.md", "# Beta\n"),
        ("Gamma.md", "# Gamma\n"),
        ("sub/Delta.md", "# Delta\n"),
    ] {
        dir.write(&format!("notes/{name}"), text);
    }
    let app = dir.path("Apps/Hibi.app");
    make(&app, OLD, true);
    let old = Old::start();
    let mut state = load(&dir);
    state.update.host = Some(host(&dir, &app, old.0.id()));
    state.open_workspace(&dir.path("notes")).unwrap();
    state.use_open_tabs(dir.path("data/tabs"));
    state.use_recovery(dir.path("data/recovery"));
    change(&mut state);
    let mut rt = app_runtime(state);
    rt.update(|s, tx| s.focus_active(tx));
    settle(&mut rt);
    Running { rt, dir, app, old }
}

fn start() -> Running {
    start_with(|_| {})
}

fn app_runtime(state: State) -> Runtime<State> {
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

fn settle(rt: &mut Runtime<State>) {
    rt.settle_all();
    rt.frame(DT);
}

/// Runs frames, and the clock with them, until `done`.
fn wait(rt: &mut Runtime<State>, what: &str, done: impl Fn(&State) -> bool) {
    until(what, || {
        rt.frame(0.25);
        done(&rt.state)
    });
    rt.frame(DT);
}

fn shows(rt: &Runtime<State>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

const ROW: &str = "restart-to-update";

impl Running {
    fn offered(&mut self) {
        wait(&mut self.rt, "the offer", |s| s.update.offer().is_some());
    }

    /// Replaces the app with `body` and waits for the offer of it.
    fn update_to(&mut self, body: &str) {
        install(&self.dir, &self.app, body);
        let build = bundle::build(&self.app).unwrap();
        wait(&mut self.rt, "the offer", |s| {
            s.update.offer().is_some_and(|o| o.build == build)
        });
    }

    fn quit_asked(&mut self) {
        wait(&mut self.rt, "the restart", |s| {
            s.update.leaving() || s.error.is_some()
        });
        assert_eq!(self.rt.state.error, None);
    }

    fn refused(&mut self) -> String {
        wait(&mut self.rt, "a reason", |s| s.error.is_some());
        assert!(!self.rt.state.update.leaving());
        self.rt.state.error.clone().unwrap()
    }

    fn session_folder(&self) -> PathBuf {
        handover::folder(&self.dir.path("data"), self.old.0.id())
    }

    /// The old Hibi as its process ends, and the next one taking its session up.
    fn next(&mut self) -> Runtime<State> {
        let dir = self.session_folder();
        // The run's recovery lock goes with it.
        self.rt.state.recovery = Default::default();
        let data = self.dir.path("data");
        let Arrival::Restart(_, Some(session)) = handover::arrive(&data, Some(dir)) else {
            panic!("no session to take up");
        };
        let mut state = load(&self.dir);
        handover::take_up(
            &mut state,
            &session,
            Some(data.join("recovery")),
            Some(data.join("tabs")),
        );
        let mut rt = app_runtime(state);
        rt.update(|s, tx| s.focus_active(tx));
        settle(&mut rt);
        rt
    }
}

// ---- Noticing -----------------------------------------------------------------------------

#[test]
fn a_build_is_told_apart_by_its_signature_and_only_offered_whole() {
    let dir = Dir::new();
    let app = dir.path("Hibi.app");
    make(&app, OLD, true);
    let running = bundle::build(&app).unwrap();
    let look = |running: &str| bundle::look(&app, running, IDENTIFIER);
    assert_eq!(look(&running), Look::Same);

    // A time alone changes nothing.
    let program = app.join("Contents/MacOS/hibi-native");
    run("/usr/bin/touch", &[program.as_os_str()]);
    assert_eq!(look(&running), Look::Same);

    make(&app, "exit 0 # new", true);
    let next = bundle::build(&app).unwrap();
    assert_ne!(next, running);
    assert_eq!(look(&running), Look::Other(next.clone()));

    // Half of it.
    let whole = fs::read(&program).unwrap();
    fs::write(&program, "#!/bin/sh\n").unwrap();
    assert_eq!(look(&running), Look::Unready);
    fs::write(&program, whole).unwrap();
    fs::remove_file(app.join("Contents/Info.plist")).unwrap();
    assert_eq!(look(&running), Look::Unready);
    fs::remove_dir_all(&app).unwrap();
    assert_eq!(look(&running), Look::Unready);

    // One that couldn't take a session up, and another app.
    make(&app, "exit 0 # before restarts", false);
    assert_eq!(look(&running), Look::Same);
    make(&app, "exit 0 # other", true);
    assert_eq!(bundle::look(&app, &running, "is.example.other"), Look::Same);
}

#[test]
fn the_kernel_and_codesign_agree_on_the_running_build() {
    let exe = std::env::current_exe().unwrap();
    assert_eq!(bundle::running(), bundle::build(&exe));
}

#[test]
fn only_an_app_is_watched_and_links_to_a_nix_build_are_found() {
    let dir = Dir::new();
    let home = dir.path("home");
    let origins = |exe: &Path| bundle::origins(exe, &home, "someone");
    // `cargo run` and the tests.
    assert!(origins(Path::new("/w/target/release/hibi-native")).is_empty());
    assert!(
        origins(Path::new(
            "/private/var/folders/x/AppTranslocation/y/d/Hibi.app/Contents/MacOS/hibi-native"
        ))
        .is_empty()
    );
    let app = dir.path("Apps/Hibi.app");
    make(&app, OLD, true);
    assert_eq!(
        origins(&app.join("Contents/MacOS/hibi-native")),
        [app.clone()]
    );
    // Started through a link: the link is what is repointed.
    let link = dir.path("Linked.app");
    symlink(&app, &link).unwrap();
    assert_eq!(
        origins(&link.join("Contents/MacOS/hibi-native")),
        [link.clone()]
    );
}

#[test]
fn a_replaced_app_is_offered_and_withdrawn_when_it_is_the_running_one_again() {
    let mut running = start();
    assert!(!shows(&running.rt, ROW));
    // Moved aside and replaced, as the installer does.
    running.update_to("exit 0 # two");
    assert!(shows(&running.rt, ROW));
    let item = |s: &State| s.ui.menu_log.iter().any(|(t, _)| t == "Restart to Update");
    wait(&mut running.rt, "the menu item", item);

    // Put back to the same build.
    install(&running.dir, &running.app, OLD);
    wait(&mut running.rt, "the offer to go", |s| {
        s.update.offer().is_none()
    });
    assert!(!shows(&running.rt, ROW));
    wait(&mut running.rt, "the menu item to go", |s| !item(s));

    // Missing for a moment, then half copied, then whole.
    fs::remove_dir_all(&running.app).unwrap();
    let next = running.dir.path("next/Hibi.app");
    make(&next, "exit 0 # three", true);
    let program = next.join("Contents/MacOS/hibi-native");
    let whole = fs::read(&program).unwrap();
    fs::write(&program, "#!").unwrap();
    fs::rename(&next, &running.app).unwrap();
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(30));
        running.rt.frame(0.25);
    }
    assert!(running.rt.state.update.offer().is_none());
    // Finished in place, where the folders watched see nothing new.
    fs::write(running.app.join("Contents/MacOS/hibi-native"), whole).unwrap();
    running.offered();
}

#[test]
fn an_app_replaced_in_place_or_through_a_link_is_noticed() {
    let mut running = start();
    // In place.
    make(&running.app, "exit 0 # in place", true);
    running.offered();

    let dir = Dir::new();
    let (one, two) = (
        dir.path("store/one/Hibi.app"),
        dir.path("store/two/Hibi.app"),
    );
    make(&one, OLD, true);
    make(&two, "exit 0 # two", true);
    let link = dir.path("Apps/Hibi.app");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    symlink(&one, &link).unwrap();
    let mut state = load(&dir);
    state.update.host = Some(host(&dir, &link, std::process::id()));
    let mut rt = app_runtime(state);
    // As Nix does: a new link renamed over the old.
    let next = dir.path("Apps/next");
    symlink(&two, &next).unwrap();
    fs::rename(&next, &link).unwrap();
    wait(&mut rt, "the offer", |s| s.update.offer().is_some());
}

// ---- The offer ----------------------------------------------------------------------------

#[test]
fn the_offer_waits_for_a_pause_and_is_in_the_palette_and_a_hidden_sidebars_bar() {
    let mut running = start();
    let rt = &mut running.rt;
    rt.update(|s, tx| {
        s.open_file(&s.workspace.as_ref().unwrap().root.join("Alpha.md"))
            .unwrap();
        s.focus_active(tx);
    });
    settle(rt);
    let command = |rt: &mut Runtime<State>, query: &str| {
        rt.key(KeyEvent {
            key: Key::Command('k'),
            mods: Mods::CMD,
        });
        settle(rt);
        rt.ime(Ime::Commit(query.into()));
        settle(rt);
    };
    command(rt, "restart to");
    let listed = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Restart to update"))
    };
    assert!(!listed(rt), "nothing is waiting");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    settle(rt);

    // Typing all the while: the offer stays off the screen.
    install(&running.dir, &running.app, "exit 0 # two");
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(3) {
        rt.ime(Ime::Commit("a".into()));
        rt.frame(0.3);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        !shows(rt, ROW),
        "{:?} {:?}",
        rt.state.remote.typed_at,
        rt.state.notes[0].edit.text
    );
    let focus = rt.state.notes[0].edit.clone().focus;
    running.offered();
    let rt = &mut running.rt;
    assert!(shows(rt, ROW));
    assert_eq!(rt.state.notes[0].edit.focus, focus, "the caret stays");
    assert!(rt.state.notes[0].edit.focused, "and so does the keyboard");

    command(rt, "restart to");
    assert!(listed(rt));
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    settle(rt);

    // With the sidebar hidden, its words are in the bar under the page.
    rt.click("files-toggle");
    settle(rt);
    let bar = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(ROW))
        .expect("the words in the bar");
    assert!(bar.rect[1] > 680.0, "{:?}", bar.rect);

    rt.update(|s, _| s.ui.prefs.lowercase_ui = true);
    settle(rt);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("restart to update"))
    );
}

// ---- Trying the new build -----------------------------------------------------------------

#[test]
fn a_new_build_that_crashes_or_hangs_leaves_this_one_running() {
    let mut running = start();
    running.update_to("exit 134");
    running.rt.click(ROW);
    assert_eq!(
        running.refused(),
        "Didn’t restart: the new version didn’t start."
    );
    assert!(shows(&running.rt, ROW), "it is still offered");
    assert!(!running.session_folder().exists());

    running.update_to("sleep 30");
    let host = running.rt.state.update.host.as_mut().unwrap();
    host.patience = Duration::from_secs(1);
    running.rt.click(ROW);
    assert_eq!(
        running.refused(),
        "Didn’t restart: the new version took too long to start."
    );
}

#[test]
fn a_second_press_does_nothing_more() {
    let mut running = start();
    let tried = running.dir.path("tried");
    let body = format!("echo run >>'{}'\nsleep 1", tried.display());
    running.update_to(&body);
    running.rt.click(ROW);
    running.rt.frame(DT);
    assert!(
        running
            .rt
            .elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Restarting…"))
    );
    running.rt.click(ROW);
    running.rt.update(super::restart);
    running.quit_asked();
    assert_eq!(running.dir.read("tried"), "run\n");
}

// ---- The whole restart --------------------------------------------------------------------

#[test]
fn a_restart_brings_back_what_was_on_screen_and_the_unsaved_text() {
    let mut running = start_with(|s| s.ui.prefs.autosave.enabled = false);
    let root = running.dir.path("notes");
    let rt = &mut running.rt;
    rt.update({
        let root = root.clone();
        move |s, tx| {
            for name in ["Alpha.md", "Beta.md", "Gamma.md"] {
                s.open_file(&root.join(name)).unwrap();
            }
            s.focus_active(tx);
            s.open_note(0);
            s.focus_active(tx);
        }
    });
    settle(rt);
    rt.update(|s, tx| {
        // Unsaved text, with a selection inside it, and undo to go back over.
        s.notes[0].edit.set_caret(0);
        s.focus_active(tx);
    });
    rt.ime(Ime::Commit("unsaved ".into()));
    settle(rt);
    rt.update(|s, tx| {
        s.notes[0].edit.set_selection(2, 5);
        s.set_pinned(&[Tab::Note(2)], true);
        s.add_group("Reading".into(), Default::default(), false, &[Tab::Note(1)]);
        s.split_right(Tab::Note(0), tx);
        s.show_view(View::Source, tx);
        s.new_note(tx);
    });
    settle(rt);
    rt.ime(Ime::Commit("a draft".into()));
    settle(rt);
    rt.update(|s, tx| {
        s.new_tab(tx);
        let ws = s.workspace.as_mut().unwrap();
        ws.tree.set_expanded("sub", true);
        s.right_sidebar = true;
        s.view = crate::sidebar::View::Search;
        s.open_note(0);
        s.focus_active(tx);
        s.notes[0].edit.set_selection(2, 5);
    });
    settle(rt);
    running.update_to(&working(&running.dir));

    let before = picture(&running.rt.state);
    let place = rune::WindowPlacement {
        position: (40, 50),
        content_position: (40, 60),
        content_size: (2000, 1400),
        scale: 2.0,
        ..Default::default()
    };
    running.rt.state.update.placement = Some(place);
    running.rt.click(ROW);
    running.quit_asked();
    assert_eq!(running.dir.read("notes/Alpha.md").find("unsaved"), None);

    let mut next = running.next();
    let after = picture(&next.state);
    assert_eq!(after, before);
    assert_eq!(next.state.update.placement, Some(place));
    assert!(next.state.recovery.waiting.is_empty(), "nothing is asked");
    assert_eq!(next.state.error, None);
    // Undo goes back past the restart.
    next.update(|s, tx| {
        s.open_note(0);
        s.focus_active(tx);
    });
    settle(&mut next);
    next.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods::CMD,
    });
    settle(&mut next);
    assert!(!next.state.notes[0].edit.text.contains("unsaved"));
}

/// What a person would see as the same: tabs and their notes, and everything around them.
fn picture(s: &State) -> String {
    let name = |tab: Tab| match tab {
        Tab::Blank(_) => "blank".to_owned(),
        tab => s.tab_title(tab).0,
    };
    let notes: Vec<String> = s
        .notes
        .iter()
        .map(|n| {
            format!(
                "{} {:?} {:?} changed={}",
                n.title,
                n.edit.text,
                (n.edit.anchor, n.edit.focus),
                n.changed()
            )
        })
        .collect();
    let tabs: Vec<String> = s.tabs.iter().map(|&t| name(t)).collect();
    let pinned: Vec<String> = s
        .tabs
        .iter()
        .filter(|&&t| s.is_pinned(t))
        .map(|&t| name(t))
        .collect();
    let groups: Vec<(String, Vec<String>)> = s
        .tab_groups()
        .iter()
        .map(|g| {
            let tabs = g.tabs.iter().map(|&t| name(t)).collect();
            (g.look.name.clone(), tabs)
        })
        .collect();
    let splits: Vec<[String; 2]> = s.panes.splits().map(|p| p.tabs.map(name)).collect();
    format!(
        "{notes:#?}\ntabs {tabs:?}\nactive {:?}\npinned {pinned:?}\ngroups {groups:?}\n\
         splits {splits:?}\nviews {:?}\nfolders {:?}\nsidebar {} {} {:?} zen {}",
        s.active.map(name),
        s.panes.views().map(View::id),
        s.expanded_folders(),
        s.sidebar,
        s.right_sidebar,
        s.view,
        s.zen,
    )
}

#[test]
fn a_restart_saves_what_autosave_would_and_keeps_a_conflicted_note_as_it_was() {
    let mut running = start_with(|s| s.ui.prefs.autosave.enabled = true);
    let root = running.dir.path("notes");
    let rt = &mut running.rt;
    rt.update({
        let root = root.clone();
        move |s, tx| {
            s.open_file(&root.join("Beta.md")).unwrap();
            s.open_file(&root.join("Alpha.md")).unwrap();
            s.focus_active(tx);
        }
    });
    settle(rt);
    rt.ime(Ime::Commit("typed ".into()));
    rt.frame(DT);
    // Beta's file goes while its note is open.
    fs::remove_file(root.join("Beta.md")).unwrap();
    wait(rt, "the file to be missed", |s| {
        s.notes[0].conflict.is_some()
    });
    running.update_to(&working(&running.dir));
    let text = running.rt.state.notes[0].edit.text.clone();
    running.rt.click(ROW);
    running.quit_asked();
    assert!(running.dir.read("notes/Alpha.md").contains("typed "));
    let next = running.next();
    assert_eq!(next.state.notes[0].edit.text, text);
    assert_eq!(
        next.state.notes[0].conflict,
        Some(crate::session::Conflict::Missing)
    );
    assert_eq!(next.state.tabs.len(), 2);
}

#[test]
fn unsaved_text_that_cannot_be_kept_stops_the_restart() {
    let mut running = start_with(|s| {
        s.ui.prefs.autosave.enabled = false;
        s.ui.prefs.recovery.keep = false;
    });
    running.rt.update(|s, tx| s.new_note(tx));
    settle(&mut running.rt);
    running.rt.ime(Ime::Commit("only here".into()));
    settle(&mut running.rt);
    running.update_to("exit 0 # two");
    running.rt.click(ROW);
    assert!(running.refused().contains("recovery copies, which are off"));

    // A disk that takes no more.
    running.rt.state.ui.prefs.recovery.keep = true;
    let recovery = running.dir.path("data/recovery");
    fs::set_permissions(&recovery, fs::Permissions::from_mode(0o500)).unwrap();
    running.rt.state.error = None;
    wait(&mut running.rt, "typing to pause", |_| true);
    running.rt.click(ROW);
    let why = running.refused();
    fs::set_permissions(&recovery, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(why.contains("recovery copy couldn’t be written"), "{why}");
    assert_eq!(running.rt.state.notes[0].edit.text, "only here");
}

#[test]
fn a_session_that_cannot_be_written_stops_the_restart() {
    let mut running = start();
    running.update_to("exit 0 # two");
    // As a full disk would: nothing can be made there.
    running.dir.write("data/restart", "in the way");
    running.rt.click(ROW);
    let why = running.refused();
    assert!(why.contains("couldn’t write down what is open"), "{why}");
    assert!(running.old.0.try_wait().unwrap().is_none());
}

// ---- The helper ---------------------------------------------------------------------------

/// Presses the offer of a build running `body`, and then ends the old process.
fn handed_over(body: impl FnOnce(&Dir) -> String) -> Running {
    let mut running = start();
    let body = body(&running.dir);
    running.update_to(&body);
    running.rt.click(ROW);
    running.quit_asked();
    running
}

#[test]
fn the_new_build_starts_only_once_the_old_process_is_gone() {
    let mut running = handed_over(working);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(running.dir.read("opened"), "", "the old one is still here");
    running.old.quit();
    let session = running.session_folder();
    until("the helper to finish", || !session.exists());
    assert_eq!(running.dir.read("opened").lines().count(), 1);
    assert_eq!(running.dir.read("launched").lines().count(), 1);
    assert_eq!(running.dir.read("notified"), "");
}

#[test]
fn a_build_that_dies_is_tried_without_the_session_and_then_said() {
    // It passes the try and dies when started for real.
    let mut running = handed_over(|dir| {
        format!(
            r#"case "$*" in *--snap*) exit 0 ;; esac
[ -e "$HIBI_HANDOVER/plain" ] && echo plain >>'{0}' || echo session >>'{0}'
echo $$ >"$HIBI_HANDOVER/claim"
exit 1"#,
            dir.path("launched").display()
        )
    });
    running.old.quit();
    until("the notice", || !running.dir.read("notified").is_empty());
    assert_eq!(running.dir.read("launched"), "session\nplain\n");
    assert!(running.dir.read("notified").contains("Nothing is lost"));
    // Opening Hibi then takes the session up.
    let data = running.dir.path("data");
    assert!(matches!(
        handover::arrive(&data, None),
        Arrival::Restart(_, Some(_))
    ));
}

#[test]
fn a_slow_new_build_is_waited_for_and_not_started_twice() {
    let mut running = handed_over(|dir| {
        format!(
            r#"case "$*" in *--snap*) exit 0 ;; esac
echo run >>'{}'
echo $$ >"$HIBI_HANDOVER/claim"
sleep 3
: >"$HIBI_HANDOVER/ready""#,
            dir.path("launched").display()
        )
    });
    running.old.quit();
    let session = running.session_folder();
    until("the helper to finish", || !session.exists());
    assert_eq!(running.dir.read("launched"), "run\n");
}

#[test]
fn whoever_opens_hibi_first_takes_the_session_and_no_second_one_starts() {
    let mut running = handed_over(working);
    let session = running.session_folder();
    // Somebody opened it between the old one going and the helper starting it.
    fs::write(session.join("claim"), std::process::id().to_string()).unwrap();
    running.old.quit();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(running.dir.read("opened"), "");
    fs::write(session.join("ready"), "").unwrap();
    until("the helper to finish", || !session.exists());
    assert_eq!(running.dir.read("opened"), "");
}

#[test]
fn with_no_helper_left_the_next_launch_takes_the_session_up_once() {
    let mut running = handed_over(working);
    let session = running.session_folder();
    let data = running.dir.path("data");
    // The helper is killed while it waits.
    let helper: i32 = running
        .dir
        .read_at(&session.join("helper"))
        .parse()
        .unwrap();
    // SAFETY: a signal to a process this test started.
    unsafe { libc::kill(helper, libc::SIGKILL) };
    // While the old Hibi is there, nobody takes it.
    assert!(matches!(handover::arrive(&data, None), Arrival::None));
    running.old.quit();
    assert!(matches!(
        handover::arrive(&data, None),
        Arrival::Restart(_, Some(_))
    ));
    // The one the helper would have started finds it taken by a living process.
    fs::write(session.join("claim"), "1").unwrap();
    assert!(matches!(
        handover::arrive(&data, Some(session)),
        Arrival::Duplicate
    ));
}

#[test]
fn an_old_hibi_that_does_not_go_is_left_alone() {
    let dir = Dir::new();
    let session = dir.path("data/restart/1");
    fs::create_dir_all(&session).unwrap();
    let old = Old::start();
    let status = Command::new("/bin/sh")
        .arg("-c")
        .arg(super::SCRIPT)
        .arg("hibi-restart")
        .arg(old.0.id().to_string())
        .arg(&session)
        .arg(stand_in_open(&dir))
        .arg(dir.path("Hibi.app"))
        .arg("")
        .arg(stand_in_notify(&dir))
        .arg("1")
        .status()
        .unwrap();
    assert!(!status.success());
    assert!(!session.exists());
    assert_eq!(dir.read("opened"), "");
}

#[test]
fn an_old_build_still_on_disk_is_the_last_resort() {
    let dir = Dir::new();
    let session = dir.path("data/restart/1");
    fs::create_dir_all(&session).unwrap();
    let (broken, kept) = (dir.path("new/Hibi.app"), dir.path("old/Hibi.app"));
    make(&broken, "echo $$ >\"$HIBI_HANDOVER/claim\"\nexit 1", true);
    make(&kept, &working(&dir), true);
    let mut gone = Old::start();
    gone.quit();
    let status = Command::new("/bin/sh")
        .arg("-c")
        .arg(super::SCRIPT)
        .arg("hibi-restart")
        .arg(gone.0.id().to_string())
        .arg(&session)
        .arg(stand_in_open(&dir))
        .arg(&broken)
        .arg(&kept)
        .arg(stand_in_notify(&dir))
        .arg("5")
        .arg(format!("HIBI_HANDOVER={}", session.display()))
        .status()
        .unwrap();
    assert!(status.success());
    assert!(dir.read("launched").contains("old/Hibi.app"));
    assert_eq!(dir.read("notified"), "");
}

// ---- The command line during a restart ----------------------------------------------------

#[test]
fn a_command_during_a_restart_waits_instead_of_starting_a_second_hibi() {
    let mut running = handed_over(working);
    let data = running.dir.path("data");
    assert!(handover::under_way(&data));
    let asking = std::thread::spawn({
        let data = data.clone();
        move || {
            crate::remote::deliver_past_restart(
                &data,
                &["open".into(), "Alpha".into()],
                &data,
                || panic!("a second Hibi"),
                Duration::from_millis(100),
            )
        }
    });
    std::thread::sleep(Duration::from_millis(500));
    // The new one comes up and listens.
    let listener = std::os::unix::net::UnixListener::bind(data.join("hibi.sock")).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(&stream), &mut line).unwrap();
    std::io::Write::write_all(&mut &stream, b"{\"ok\":true,\"message\":\"opened\"}\n").unwrap();
    assert_eq!(asking.join().unwrap(), Ok((true, "opened".into())));
    running.old.quit();
}

impl Dir {
    fn read_at(&self, path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }
}

mod install;
