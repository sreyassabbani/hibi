//! Captures of the settings over two stand-in folders: one with daily notes, one with a justfile.
//! Run them with a temporary folder as `HOME` to have the paths read as they would for a person.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Section, Ui, workspaces};
use crate::prefs::Prefs;
use crate::session::State;

const JUSTFILE: &str =
    "default:\n  @just --list\n\nbuild:\n  true\n\nclean:\n  true\n\npdfs:\n  true\n";

fn write(path: &Path, text: &str) {
    let _ = std::fs::create_dir_all(path.parent().expect("parent"));
    let _ = std::fs::write(path, text);
}

/// Where a scene keeps its files. Tests run scenes side by side, so each thread has its own.
fn home(name: &str) -> PathBuf {
    if cfg!(test) {
        let thread = format!("{:?}", std::thread::current().id());
        std::env::temp_dir().join(format!("{name}-{}-{thread}", std::process::id()))
    } else {
        std::env::temp_dir().join(name)
    }
}

/// Opens the first folder and leaves the second in the recent list.
fn folders(s: &mut State) -> (PathBuf, PathBuf) {
    let base = home("hibi-scene-home").join("workflow");
    let _ = std::fs::remove_dir_all(&base);
    let thoughts = base.join("thoughts");
    let math = base.join("courses/math-3012");
    let mut day: hibi_workspace::daily::Date = "2026-12-22".parse().expect("date");
    for _ in 0..30 {
        write(&thoughts.join(day.strftime("%Y/%m/%d.md").to_string()), "");
        day = day.yesterday().expect("yesterday");
    }
    write(&thoughts.join("Reading list.md"), "# Reading list\n");
    write(
        &thoughts.join(".hibi/workspace.json"),
        "{\"dailyNotes\": true, \"displayMath\": \"typst\"}\n",
    );
    write(&math.join("justfile"), JUSTFILE);
    write(&math.join("README.md"), "# math-3012\n");
    s.ui = Ui::new(crate::prefs::Prefs::default());
    s.ui.prefs.mode = hibi_theme::Mode::Dark;
    s.ui.prefs.lowercase_ui = true;
    s.daily.clock = "2026-12-22T10:00[UTC]".parse().ok();
    let real = |p: PathBuf| p.canonicalize().unwrap_or(p);
    let (thoughts, math) = (real(thoughts), real(math));
    if let Err(err) = s.open_workspace(&thoughts) {
        s.error = Some(err.to_string());
    }
    s.recent = vec![thoughts.clone(), math.clone()];
    (thoughts, math)
}

fn show(s: &mut State, path: PathBuf) {
    s.ui.open = true;
    s.ui.section = Section::Workspace;
    workspaces::look(s, &path);
    s.ui.selected_workspace = Some(path);
}

pub fn folder(s: &mut State) {
    let (thoughts, _) = folders(s);
    show(s, thoughts);
}

/// A folder whose file can't be read, a twin name and a folder that has gone.
pub fn trouble(s: &mut State) {
    let (thoughts, math) = folders(s);
    let twin = thoughts.with_file_name("archive").join("thoughts");
    write(&twin.join("a.md"), "");
    write(
        &math.join(".hibi/workspace.json"),
        "{\"dailyNotes\": true,,}\n",
    );
    s.recent = vec![thoughts, math.clone(), twin, math.with_file_name("gone")];
    show(s, math);
}

/// Typst math written where `$$` is still LaTeX.
pub fn math_offer(s: &mut State) {
    let (_, math) = folders(s);
    let note = math.join("Gaussians.md");
    write(
        &note,
        "$$\nintegral_(-oo)^oo e^(-x^2) dif x = sqrt(pi)\n$$\n\nThe area under the bell.\n",
    );
    let _ = s.open_workspace(&math);
    if let Err(err) = s.open_file(&note) {
        s.error = Some(err.to_string());
    }
}

/// A config file over two folders, with some of what it says changed in Settings since.
fn configured(s: &mut State) -> PathBuf {
    let (thoughts, _) = folders(s);
    let base = home("hibi-scene-config");
    let _ = std::fs::remove_dir_all(&base);
    let folder = thoughts.to_string_lossy().into_owned();
    let config = json!({
        "colorscheme": {"mode": "dark", "dark": "nord"},
        "window": {"statusBar": false, "hideMdIcons": false},
        "editor": {"keybindings": "vim"},
        "backups": {"committer": "Ada Lovelace <ada@example.com>"},
        "hotkeys": {"quick-open": "super+j", "close-tab": "super+w"},
        "workspaces": {(folder.as_str()): {"backups": true, "backupMinutes": 15,
            "displayMath": "typst", "dailyNotes": true}},
    });
    let over = |config: Value, yours: Value| json!({"config": config, "yours": yours});
    let preferences = json!({"overConfig": {
        "window.statusBar": over(false.into(), true.into()),
        "colorscheme.dark": over("nord".into(), "catppuccin-mocha".into()),
        "hotkeys": {"quick-open": over("super+j".into(), "super+p".into())},
        "workspaces": {(folder.as_str()): {"backupMinutes": over(15.into(), 60.into())}},
    }});
    write(&base.join("config.json"), &config.to_string());
    write(&base.join("preferences.json"), &preferences.to_string());
    let config = crate::prefs::read_config(Some(&base.join("config.json")), None);
    // The app watches this file, so it has to be the one read.
    s.config_file.path = Some(base.join("config.json"));
    s.ui.adopt(Prefs::load_with(
        Some(base.join("preferences.json")),
        config,
    ));
    let _ = s.ui.prefs.read_workspace(&thoughts);
    thoughts
}

fn page(s: &mut State, section: Section) {
    configured(s);
    s.ui.open = true;
    s.ui.section = section;
}

pub fn config_appearance(s: &mut State) {
    page(s, Section::Appearance);
}

pub fn config_general(s: &mut State) {
    page(s, Section::Workspace);
}

pub fn config_hotkeys(s: &mut State) {
    page(s, Section::Hotkeys);
    s.ui.hotkey_filter = rune::TextEdit::new("open");
}

pub fn config_list(s: &mut State) {
    page(s, Section::Appearance);
    s.ui.differences_open = true;
}

pub fn config_folder(s: &mut State) {
    let thoughts = configured(s);
    show(s, thoughts);
}

/// A file with a stray comma.
pub fn config_broken(s: &mut State) {
    let base = home("hibi-scene-broken");
    let config = base.join("config.json");
    write(&config, "{\n  \"editor\": {\"padding\": 40,},\n}\n");
    s.ui.adopt(Prefs::load_with(
        None,
        crate::prefs::read_config(Some(&config), None),
    ));
    s.config_file.path = Some(config);
    s.ui.open = true;
    s.ui.section = Section::Appearance;
}

/// A general page of settings with sentences, with their switches on or off.
fn sentences(s: &mut State, section: Section, on: bool) {
    s.ui = Ui::new(Prefs::default());
    s.ui.prefs.mode = hibi_theme::Mode::Dark;
    s.ui.prefs.autosave.enabled = on;
    s.ui.prefs.recovery.keep = on;
    s.ui.prefs.editor.keys = if on {
        crate::prefs::Keybindings::Vim
    } else {
        crate::prefs::Keybindings::Standard
    };
    s.ui.open = true;
    s.ui.section = section;
    s.samples();
}

pub fn saving_on(s: &mut State) {
    sentences(s, Section::Workspace, true);
}

pub fn saving_off(s: &mut State) {
    sentences(s, Section::Workspace, false);
}

pub fn saving_lower(s: &mut State) {
    saving_on(s);
    s.ui.prefs.lowercase_ui = true;
}

pub fn keys_on(s: &mut State) {
    sentences(s, Section::Editor, true);
}

pub fn keys_off(s: &mut State) {
    sentences(s, Section::Editor, false);
}

pub fn keys_lower(s: &mut State) {
    keys_on(s);
    s.ui.prefs.lowercase_ui = true;
}

/// A folder with daily notes and backups to GitHub, everything on or off.
fn folder_sentences(s: &mut State, on: bool, low: bool) {
    let (thoughts, _) = folders(s);
    s.ui.prefs.lowercase_ui = low;
    s.ui.prefs.edit_workspace(&thoughts, |w| {
        w.daily_notes = on;
        w.daily_log = true;
        w.backups = on;
        w.backups_when_closed = on;
    });
    crate::backups::scenes::fake_repository(s, &thoughts);
    show(s, thoughts);
}

pub fn folder_on(s: &mut State) {
    folder_sentences(s, true, false);
}

pub fn folder_off(s: &mut State) {
    folder_sentences(s, false, false);
}

pub fn folder_lower(s: &mut State) {
    folder_sentences(s, true, true);
}

/// A folder with a justfile, using it or not.
fn justfile(s: &mut State, on: bool, low: bool) {
    let (_, math) = folders(s);
    s.ui.prefs.lowercase_ui = low;
    s.ui.prefs
        .edit_workspace(&math, |w| w.justfile_enabled = on);
    show(s, math);
}

pub fn justfile_on(s: &mut State) {
    justfile(s, true, false);
}

pub fn justfile_off(s: &mut State) {
    justfile(s, false, false);
}

pub fn justfile_lower(s: &mut State) {
    justfile(s, true, true);
}

/// A search that finds a word of a sentence that is off.
pub fn search_word(s: &mut State) {
    sentences(s, Section::Workspace, false);
    s.ui.search = rune::TextEdit::new("size limit");
    s.ui.picked = Some((Section::Workspace, "setting-recovery-megabytes".into()));
    s.ui.picked_word = Some("recovery.megabytes");
}
