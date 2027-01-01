//! `config.json` as a person meets it: in Settings, on screen, and edited while Hibi runs.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Mods, Runtime};
use serde_json::{Value, json};

use crate::prefs::{Prefs, Source, read_config};
use crate::session::State;
use crate::{app, color};

const DT: f64 = 1.0 / 60.0;

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    fn write(&self, name: &str, value: &Value) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value.to_string()).unwrap();
    }

    fn kept(&self) -> Value {
        let text = fs::read_to_string(self.path("data/preferences.json")).unwrap_or("{}".into());
        serde_json::from_str(&text).unwrap()
    }

    /// The app over the sample notes, as launched with `config.json` at `name`.
    fn launch(&self, name: &str) -> Runtime<State> {
        let config = self.path(name);
        let prefs = Prefs::load_with(
            Some(self.path("data/preferences.json")),
            read_config(Some(&config), None),
        );
        let mut state = State::load(None).unwrap();
        state.config_file.path = Some(config);
        state.use_prefs(prefs);
        state.samples();
        let mut rt = app(state).headless_runtime((1050.0, 1400.0), Env::new(true, 2.0));
        rt.frame(0.0);
        rt
    }
}

fn command(rt: &mut Runtime<State>, key: char) {
    rt.key(KeyEvent {
        key: Key::Command(key),
        mods: Mods::CMD,
    });
    rt.frame(DT);
}

fn has(rt: &Runtime<State>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

fn help(rt: &Runtime<State>, key: &str) -> Option<String> {
    rt.elements()
        .iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.help.clone())
}

fn click(rt: &mut Runtime<State>, key: &str) {
    rt.click(key);
    rt.frame(DT);
}

/// Draws frames until `done`, as the watching thread takes a moment.
fn until(rt: &mut Runtime<State>, what: &str, done: impl Fn(&Runtime<State>) -> bool) {
    let start = Instant::now();
    let mut time = 1.0;
    while !done(rt) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "waited for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
        time += DT;
        rt.frame(time);
    }
}

#[test]
fn a_row_says_where_its_value_is_from_and_a_change_over_it_can_be_undone() {
    let home = Home::new();
    home.write(
        "config.json",
        &json!({"window": {"statusBar": false, "hideMdIcons": false}}),
    );
    let mut rt = home.launch("config.json");
    command(&mut rt, ',');
    let from = "from-config-window.statusBar";
    assert_eq!(help(&rt, from).as_deref(), Some("From your config file"));
    assert!(!has(&rt, "config-differences"));

    click(&mut rt, "status-bar");
    assert!(rt.state.ui.prefs.status_bar, "nothing is locked");
    let back = "go-back-window.statusBar";
    assert_eq!(
        help(&rt, back).as_deref(),
        Some("Your config file says off")
    );
    assert!(!has(&rt, from) && has(&rt, "config-differences"));
    assert_eq!(
        home.kept()["overConfig"],
        json!({"window.statusBar": {"config": false, "yours": true}})
    );
    // It stays after a restart.
    drop(rt);
    let mut rt = home.launch("config.json");
    assert!(rt.state.ui.prefs.status_bar);
    command(&mut rt, ',');
    click(&mut rt, back);
    assert!(!rt.state.ui.prefs.status_bar && has(&rt, from));
    assert!(home.kept().get("overConfig").is_none());

    // Setting it back by hand does the same.
    click(&mut rt, "status-bar");
    click(&mut rt, "status-bar");
    assert!(has(&rt, from) && !has(&rt, "config-differences"));
}

#[test]
fn one_list_holds_every_change_over_the_file() {
    let home = Home::new();
    home.write(
        "config.json",
        &json!({"window": {"statusBar": false, "hideMdIcons": false}}),
    );
    let mut rt = home.launch("config.json");
    command(&mut rt, ',');
    click(&mut rt, "status-bar");
    click(&mut rt, "hide-md-icons");
    let words = |rt: &Runtime<State>, key: &str| {
        let found = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key));
        found.and_then(|e| e.text).unwrap_or_default()
    };
    assert_eq!(
        words(&rt, "config-differences"),
        "2 settings differ from your config file"
    );
    click(&mut rt, "config-differences");
    assert!(rt.state.modal());
    // Named as Settings names it, with the file's spelling only in the tooltip.
    assert_eq!(words(&rt, "difference-0"), "Status bar");
    assert_eq!(words(&rt, "difference-0-page"), "Appearance");
    assert_eq!(
        help(&rt, "difference-0").as_deref(),
        Some("window.statusBar")
    );
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("window.statusBar"))
    );
    assert_eq!(
        words(&rt, "difference-0-words"),
        "Your config file says off. Now on."
    );
    click(&mut rt, "difference-0-back");
    assert_eq!(
        words(&rt, "config-differences"),
        "1 setting differs from your config file"
    );
    assert!(!rt.state.ui.prefs.status_bar && rt.state.ui.prefs.hide_md_icons);
    click(&mut rt, "differences-back-all");
    assert!(!rt.state.ui.prefs.hide_md_icons && !rt.state.modal());
    assert!(!has(&rt, "config-differences"));
}

#[test]
fn an_edit_to_the_file_applies_while_hibi_runs_and_has_the_last_word() {
    let home = Home::new();
    home.write("config.json", &json!({}));
    let mut rt = home.launch("config.json");
    let light = hibi_theme::colorscheme("hibi-light")
        .unwrap()
        .colors
        .background;
    home.write(
        "config.json",
        &json!({"colorscheme": {"mode": "light"}, "window": {"lowercaseUi": true},
            "hotkeys": {"quick-open": "super+j"}}),
    );
    until(&mut rt, "the theme", |rt| {
        rt.state.ui.prefs.mode == hibi_theme::Mode::Light
    });
    rt.frame(100.0);
    let fill = |rt: &Runtime<State>| {
        let toolbar = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("toolbar"));
        toolbar.unwrap().effective_fill
    };
    assert_eq!(fill(&rt), Some(color(light)));
    assert!(rt.state.ui.prefs.lowercase_ui);
    command(&mut rt, 'j');
    assert!(rt.state.palette.is_open(), "the new shortcut works");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(101.0);

    // A change in Settings holds over the same value, and not over a new one.
    command(&mut rt, ',');
    click(&mut rt, "mode-dark");
    assert_eq!(
        rt.state.ui.prefs.source("colorscheme.mode"),
        Source::Changed
    );
    home.write("config.json", &json!({"colorscheme": {"mode": "system"}}));
    until(&mut rt, "the new word", |rt| {
        rt.state.ui.prefs.mode == hibi_theme::Mode::System
    });
    assert!(home.kept().get("overConfig").is_none());
    assert!(!rt.state.ui.prefs.lowercase_ui);
}

#[test]
fn a_linked_file_is_followed_when_the_link_or_its_folder_changes() {
    let home = Home::new();
    home.write("one/config.json", &json!({"editor": {"padding": 8}}));
    home.write("two/config.json", &json!({"editor": {"padding": 12}}));
    // As Home Manager does it: a link to a link to a generation.
    symlink("one", home.path("current")).unwrap();
    fs::create_dir(home.path("etc")).unwrap();
    symlink("../current/config.json", home.path("etc/config.json")).unwrap();
    let mut rt = home.launch("etc/config.json");
    let padding = |rt: &Runtime<State>| rt.state.ui.prefs.editor.padding;
    assert_eq!(padding(&rt), 8);
    symlink("two", home.path("next")).unwrap();
    fs::rename(home.path("next"), home.path("current")).unwrap();
    until(&mut rt, "the swapped link", |rt| padding(rt) == 12);
    // And the file it now leads to is the one watched, in place or replaced.
    home.write("two/config.json", &json!({"editor": {"padding": 16}}));
    until(&mut rt, "a write in place", |rt| padding(rt) == 16);
    home.write("two/new.json", &json!({"editor": {"padding": 20}}));
    fs::rename(home.path("two/new.json"), home.path("two/config.json")).unwrap();
    until(&mut rt, "a replaced file", |rt| padding(rt) == 20);
    fs::remove_file(home.path("etc/config.json")).unwrap();
    until(&mut rt, "no file", |rt| padding(rt) != 20);
    home.write("etc/config.json", &json!({"editor": {"padding": 24}}));
    until(&mut rt, "a new file", |rt| padding(rt) == 24);
}

#[test]
fn a_broken_file_keeps_the_last_values_and_says_so_once() {
    let home = Home::new();
    let mut rt = home.launch("made/later/config.json");
    home.write(
        "made/later/config.json",
        &json!({"editor": {"padding": 8, "colour": 1}}),
    );
    until(&mut rt, "a file in a new folder", |rt| {
        rt.state.ui.prefs.editor.padding == 8
    });
    command(&mut rt, ',');
    assert!(has(&rt, "config-problem-0"));
    fs::write(home.path("made/later/config.json"), "{\n \"editor\": {,\n").unwrap();
    until(&mut rt, "the notice", |rt| has(rt, "config-toast"));
    assert_eq!(rt.state.ui.prefs.editor.padding, 8);
    assert!(has(&rt, "config-broken"));
    rt.frame(1000.0);
    rt.frame(2000.0);
    assert!(!has(&rt, "config-toast"), "it goes away");
    home.write("made/later/config.json", &json!({}));
    until(&mut rt, "the fix", |rt| !has(rt, "config-broken"));
}

#[test]
fn a_file_that_cannot_be_read_never_stops_the_app_opening() {
    let home = Home::new();
    fs::write(home.path("config.json"), "nonsense").unwrap();
    let rt = home.launch("config.json");
    assert!(!rt.state.ui.prefs.autosave.enabled);
    assert_eq!(
        fs::read_to_string(home.path("config.json")).unwrap(),
        "nonsense"
    );
}

#[test]
fn shortcuts_change_over_the_file_one_by_one_and_reset_returns_to_it() {
    let home = Home::new();
    home.write(
        "config.json",
        &json!({"hotkeys": {"quick-open": "super+j", "open": "nope+x"}}),
    );
    let mut rt = home.launch("config.json");
    command(&mut rt, ',');
    click(&mut rt, "settings-hotkeys");
    click(&mut rt, "hotkey-filter");
    rt.ime(rune::Ime::Commit("quick open".into()));
    rt.frame(DT);
    assert!(has(&rt, "config-problem-0"));
    assert_eq!(
        help(&rt, "from-config-hotkeys.quick-open").as_deref(),
        Some("From your config file")
    );
    click(&mut rt, "hotkey-clear-quick-open");
    let back = "go-back-hotkeys.quick-open";
    assert_eq!(help(&rt, back).as_deref(), Some("Your config file says ⌘J"));
    click(&mut rt, back);
    command(&mut rt, ',');
    command(&mut rt, 'j');
    assert!(rt.state.palette.is_open());
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(DT);
    command(&mut rt, ',');
    click(&mut rt, "hotkey-clear-quick-open");
    click(&mut rt, "hotkey-reset-all");
    click(&mut rt, "hotkey-confirm-reset");
    assert!(rt.state.ui.prefs.differences().is_empty());
    assert_eq!(rt.state.ui.prefs.hotkeys["quick-open"], "super+j");
}

#[test]
fn turning_backups_off_over_the_file_stops_them() {
    let home = Home::new();
    let notes = home.path("notes");
    fs::create_dir(&notes).unwrap();
    let key = notes.to_str().unwrap();
    home.write(
        "config.json",
        &json!({"workspaces": {key: {"backups": true}}}),
    );
    let mut rt = home.launch("config.json");
    assert!(crate::backups::enabled_for(&rt.state, Path::new(key)));
    rt.state.open_workspace(&notes).unwrap();
    rt.state.ui.open = true;
    rt.state.ui.section = crate::settings::Section::Workspace;
    rt.state.ui.selected_workspace = Some(notes.clone());
    rt.frame(DT);
    assert!(has(&rt, "from-config-workspace.backups"));
    click(&mut rt, "ws-backups");
    assert!(!crate::backups::enabled_for(&rt.state, Path::new(key)));
    assert!(has(&rt, "go-back-workspace.backups"));
    assert!(!notes.join(".hibi").exists());
}

#[test]
fn the_committer_is_typed_on_the_general_page_over_the_file() {
    let home = Home::new();
    home.write(
        "config.json",
        &json!({"backups": {"committer": "Nix <n@local.invalid>"}}),
    );
    let mut rt = home.launch("config.json");
    command(&mut rt, ',');
    click(&mut rt, "settings-workspace");
    assert_eq!(
        help(&rt, "backups.committer").as_deref(),
        Some("From your config file")
    );
    let type_in = |rt: &mut Runtime<State>, text: &str| {
        click(rt, "backups.committer");
        rt.frame(DT);
        command(rt, 'a');
        rt.ime(rune::Ime::Commit(text.into()));
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(DT);
    };
    type_in(&mut rt, "Ada");
    assert!(has(&rt, "committer-ask-error"));
    assert_eq!(
        rt.state.ui.prefs.committer.as_deref(),
        Some("Nix <n@local.invalid>")
    );
    // The dialog stayed open on the mistake, so the field is still there to put right.
    click(&mut rt, "committer-cancel");
    type_in(&mut rt, "Ada <ada@local.invalid>");
    assert!(!has(&rt, "committer-ask"));
    assert_eq!(
        rt.state.ui.prefs.committer.as_deref(),
        Some("Ada <ada@local.invalid>")
    );
    click(&mut rt, "go-back-backups.committer");
    assert_eq!(
        rt.state.ui.prefs.committer.as_deref(),
        Some("Nix <n@local.invalid>")
    );
}

fn copied(rt: &mut Runtime<State>) -> Option<String> {
    rt.take_copy_request()
        .map(|write| write.content().text().to_owned())
}

fn label(rt: &Runtime<State>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.label.or(e.text))
        .unwrap_or_default()
}

#[test]
fn the_differences_are_copied_and_end_once_they_are_in_the_file() {
    let home = Home::new();
    home.write(
        "config.json",
        &json!({"window": {"statusBar": false, "hideMdIcons": false}}),
    );
    let mut rt = home.launch("config.json");
    command(&mut rt, ',');
    click(&mut rt, "status-bar");
    click(&mut rt, "config-differences");
    click(&mut rt, "copy-differences-nix");
    assert_eq!(
        copied(&mut rt).as_deref(),
        Some("programs.hibi = {\n  settings.window.statusBar = true;\n};\n")
    );
    assert_eq!(label(&rt, "copy-differences-nix"), "Copied");
    assert_eq!(label(&rt, "copy-differences-json"), "Copy as JSON");
    // It says so only briefly.
    rt.frame(1.0);
    rt.frame(4.0);
    assert_eq!(label(&rt, "copy-differences-nix"), "Copy as Nix");

    click(&mut rt, "copy-differences-json");
    let text = copied(&mut rt).unwrap();
    let pasted: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(pasted, json!({"window": {"statusBar": true}}));
    // Pasted into the file, as after a rebuild, the list empties by itself.
    home.write(
        "config.json",
        &json!({"window": {"statusBar": true, "hideMdIcons": false}}),
    );
    until(&mut rt, "the file to be read", |rt| {
        !has(rt, "config-differences")
    });
    assert!(rt.state.ui.prefs.differences().is_empty());
    assert!(has(&rt, "from-config-window.statusBar"));
    assert!(home.kept().get("overConfig").is_none());
}

#[test]
fn everything_chosen_is_copied_from_the_general_page() {
    let home = Home::new();
    let mut rt = home.launch("config.json");
    command(&mut rt, ',');
    rt.click("settings-workspace");
    rt.frame(DT);
    click(&mut rt, "copy-changed-nix");
    assert_eq!(copied(&mut rt), None);
    assert_eq!(label(&rt, "copy-changed-nix"), "Nothing to copy");

    click(&mut rt, "show-all-files");
    click(&mut rt, "copy-changed-nix");
    assert_eq!(
        copied(&mut rt).as_deref(),
        Some("programs.hibi = {\n  settings.workspace.showAllFiles = false;\n};\n")
    );
    click(&mut rt, "copy-changed-json");
    assert_eq!(
        copied(&mut rt).as_deref(),
        Some("{\n  \"workspace\": {\n    \"showAllFiles\": false\n  }\n}\n")
    );
}
