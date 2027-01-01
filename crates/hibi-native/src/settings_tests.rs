//! Appearance, preferences and the status bar, driven through `Runtime` like a person would.

use std::path::{Path, PathBuf};

use hibi_theme::{Colors, Mode};
use rune::{Color, Env, Ime, Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode as Code, Runtime};

use crate::session::DEMO;
use crate::{State, app, color, prefs, status};

const DT: f64 = 1.0 / 60.0;

fn temp_prefs(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hibi-native-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("Hibi Native/preferences.json")
}

fn cleanup(path: &Path) {
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
}

/// A runtime on the sample notes whose preferences live at `path`, following a dark system.
fn with_prefs(path: &Path) -> Runtime<State> {
    let mut state = State::load(None).unwrap().with_prefs(Some(path.to_owned()));
    state.samples();
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

fn command(rt: &mut Runtime<State>, key: char) {
    rt.key(KeyEvent {
        key: Key::Command(key),
        mods: Mods::CMD,
    });
    rt.frame(DT);
}

fn fill(rt: &Runtime<State>, key: &str) -> Option<Color> {
    rt.elements()
        .iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no element {key}"))
        .effective_fill
}

fn colors(id: &str) -> Colors {
    hibi_theme::colorscheme(id).unwrap().colors
}

/// The title bar, sidebar, editor and status bar all paint this scheme.
fn assert_notes_paint(rt: &Runtime<State>, id: &str) {
    let c = colors(id);
    assert_eq!(
        fill(rt, "toolbar"),
        Some(color(c.background)),
        "{id} title bar"
    );
    assert_eq!(
        fill(rt, "sidebar-slot"),
        Some(color(c.sidebar)),
        "{id} sidebar"
    );
    assert_eq!(
        fill(rt, "document"),
        Some(color(c.background)),
        "{id} editor"
    );
    assert_eq!(
        fill(rt, "word-count"),
        Some(color(c.surface)),
        "{id} status bar"
    );
}

fn choose(rt: &mut Runtime<State>, select: &str, id: &str) {
    rt.click(&format!("{select}-trigger"));
    rt.frame(DT);
    rt.click(&format!("{select}-option-{id}"));
    rt.frame(DT);
}

#[test]
fn settings_open_with_the_shortcut_and_choosing_a_scheme_recolors_everything() {
    let path = temp_prefs("recolor");
    let mut rt = with_prefs(&path);
    assert_notes_paint(&rt, "catppuccin-frappe");

    command(&mut rt, ',');
    assert!(rt.state.ui.open);
    let c = colors("catppuccin-frappe");
    assert_eq!(fill(&rt, "settings-toolbar"), Some(color(c.background)));
    assert_eq!(fill(&rt, "file-controls"), Some(color(c.sidebar)));
    assert_eq!(fill(&rt, "settings-sidebar"), Some(color(c.sidebar)));
    assert_eq!(fill(&rt, "settings-content"), Some(color(c.background)));
    assert_eq!(fill(&rt, "appearance-group"), Some(color(c.surface)));

    // Another dark scheme recolors the title bar, the settings screen and, once back, the notes.
    choose(&mut rt, "dark-scheme", "catppuccin-mocha");
    let c = colors("catppuccin-mocha");
    assert_eq!(fill(&rt, "settings-toolbar"), Some(color(c.background)));
    assert_eq!(fill(&rt, "file-controls"), Some(color(c.sidebar)));
    assert_eq!(fill(&rt, "settings-sidebar"), Some(color(c.sidebar)));
    assert_eq!(fill(&rt, "settings-content"), Some(color(c.background)));
    rt.click("settings-back");
    assert!(!rt.state.ui.open);
    assert_notes_paint(&rt, "catppuccin-mocha");

    // Choosing Light and a light scheme switches the whole window in the same frame.
    command(&mut rt, ',');
    rt.click("mode-light");
    rt.frame(DT);
    assert_eq!(
        fill(&rt, "settings-content"),
        Some(color(colors("hibi-light").background))
    );
    choose(&mut rt, "light-scheme", "catppuccin-latte");
    rt.click("settings-back");
    assert_notes_paint(&rt, "catppuccin-latte");
    assert_eq!(rt.state.ui.prefs.mode, Mode::Light);
    cleanup(&path);
}

#[test]
fn following_the_system_reacts_to_appearance_changes() {
    let path = temp_prefs("system");
    let mut rt = with_prefs(&path);
    assert_notes_paint(&rt, "catppuccin-frappe");
    rt.set_system_dark(false);
    rt.frame(DT);
    assert_notes_paint(&rt, "hibi-light");
    rt.set_system_dark(true);
    rt.frame(DT);
    assert_notes_paint(&rt, "catppuccin-frappe");

    // An explicit mode ignores the system.
    command(&mut rt, ',');
    rt.click("mode-light");
    rt.set_system_dark(true);
    rt.frame(DT);
    rt.click("settings-back");
    assert_notes_paint(&rt, "hibi-light");
    rt.set_system_dark(false);
    command(&mut rt, ',');
    rt.click("mode-dark");
    rt.click("settings-back");
    assert_notes_paint(&rt, "catppuccin-frappe");
    cleanup(&path);
}

#[test]
fn preferences_survive_a_restart_and_tests_never_use_the_real_file() {
    assert!(prefs::Prefs::default_path().is_none());
    let path = temp_prefs("restart");
    let mut rt = with_prefs(&path);
    command(&mut rt, ',');
    rt.click("mode-dark");
    choose(&mut rt, "dark-scheme", "nord");
    rt.click("mode-light");
    choose(&mut rt, "light-scheme", "vscode-light");
    assert!(path.exists());
    drop(rt);

    // A second runtime reading the same file starts with the same appearance.
    let mut rt = with_prefs(&path);
    assert_eq!(rt.state.ui.prefs.mode, Mode::Light);
    assert_notes_paint(&rt, "vscode-light");
    command(&mut rt, ',');
    rt.click("mode-dark");
    rt.click("settings-back");
    assert_notes_paint(&rt, "nord");
    cleanup(&path);
}

#[test]
fn word_and_character_counts_follow_typing() {
    let path = temp_prefs("counts");
    let mut rt = with_prefs(&path);
    let label = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("word-count-label"))
            .and_then(|e| e.text.clone())
            .expect("word count label")
    };
    let before = hibi_semantics::count_text(DEMO);
    assert_eq!(label(&rt), status::label(before));
    rt.click("file-0");
    rt.ime(Ime::Commit("one two three ".into()));
    rt.frame(DT);
    let text = rt.state.notes[0].edit.text.clone();
    let after = hibi_semantics::count_text(&text);
    assert_eq!(after.words, before.words + 3);
    assert_eq!(label(&rt), status::label(after));
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.contains("in memory")))
    );
    cleanup(&path);
}

#[test]
fn a_new_shortcut_runs_its_command_everywhere_and_survives_a_restart() {
    let path = temp_prefs("hotkeys");
    let mut rt = with_prefs(&path);
    command(&mut rt, ',');
    rt.click("settings-hotkeys");
    rt.frame(DT);
    let new_tab = crate::commands::all()
        .iter()
        .position(|c| c.id == "new-tab")
        .unwrap();
    // A recorder reads the keyboard itself, before shortcuts are matched.
    let record = |rt: &mut Runtime<State>, code: Code, key: char| {
        if !rt.state.ui.recording() {
            rt.click("hotkey-new-tab");
            rt.frame(DT);
        }
        assert!(rt.state.ui.recording());
        for pressed in [true, false] {
            let input = PhysicalInput::Key {
                key: code,
                mods: Mods::CMD,
                pressed,
                repeat: false,
                text: None,
                consumed_mods: Mods::default(),
            };
            let event = KeyEvent {
                key: Key::Command(key),
                mods: Mods::CMD,
            };
            rt.physical_key_input(input, event, Some(key));
        }
        rt.frame(DT);
    };
    // Taken by Quick open: refused, and recording it opened nothing.
    record(&mut rt, Code::KeyP, 'p');
    assert!(!rt.state.palette.is_open());
    assert!(rt.state.ui.keymap.is_default(new_tab));
    record(&mut rt, Code::KeyJ, 'j');
    assert_eq!(rt.state.ui.keymap.keycaps(new_tab), ["⌘", "J"]);
    assert!(
        rt.state
            .ui
            .menu_log
            .iter()
            .any(|(title, key)| title == "New Tab"
                && key.as_ref().is_some_and(|k| k.keycaps() == ["⌘", "J"]))
    );

    let mut rt = with_prefs(&path);
    let tabs = rt.state.tabs.len();
    command(&mut rt, 't');
    assert_eq!(rt.state.tabs.len(), tabs, "the old shortcut is free");
    command(&mut rt, 'j');
    assert_eq!(rt.state.tabs.len(), tabs + 1);
    cleanup(&path);
}

#[test]
fn settings_search_finds_rows_on_every_page_and_window_settings_apply() {
    let path = temp_prefs("search");
    let mut rt = with_prefs(&path);
    command(&mut rt, ',');
    rt.click("settings-search");
    rt.ime(Ime::Commit("status".into()));
    rt.frame(DT);
    rt.click("search-hit-setting-status-bar");
    rt.frame(DT);
    rt.click("status-bar");
    rt.click("settings-back");
    rt.frame(DT);
    assert!(rt.find("statusbar").is_none());
    assert!(!prefs::Prefs::load(Some(path.clone())).status_bar);
    cleanup(&path);
}

#[test]
fn every_page_opens_and_a_failed_save_keeps_the_old_choice() {
    let path = temp_prefs("unwritable");
    let mut rt = with_prefs(&path);
    command(&mut rt, ',');
    for page in ["workspace", "editor", "appearance", "hotkeys", "about"] {
        rt.click(&format!("settings-{page}"));
        rt.frame(DT);
        assert!(rt.state.ui.error.is_none(), "{page}");
    }
    rt.click("settings-about");
    rt.frame(DT);
    rt.click("about-credits");
    rt.frame(DT);
    // A file where the preferences folder should be makes saving fail.
    std::fs::create_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    std::fs::write(path.parent().unwrap(), "").unwrap();
    rt.click("settings-editor");
    rt.frame(DT);
    rt.click("spell-check");
    rt.frame(DT);
    assert!(rt.state.ui.prefs.editor.spell_check);
    assert!(rt.find("settings-error").is_some());
    let _ = std::fs::remove_file(path.parent().unwrap());
    cleanup(&path);
}

#[test]
fn electron_shortcuts_come_over_once() {
    let path = temp_prefs("import");
    let support = path.parent().unwrap().parent().unwrap();
    std::fs::create_dir_all(support.join("hibi-dev")).unwrap();
    let saved = r#"{"quick-open":"meta+o","open":"meta+alt+o","next-tab":"meta+alt+arrowright","new-tab":"","close-tab":"meta+w","_version":2}"#;
    std::fs::write(support.join("hibi-dev/hotkeys.json"), saved).unwrap();
    let mut prefs = prefs::Prefs::load(Some(path.clone()));
    prefs.import_electron_hotkeys(support);
    let keys = |prefs: &prefs::Prefs, id: &str| {
        let map = crate::commands::Keymap::new(&prefs.hotkeys);
        let at = crate::commands::all().iter().position(|c| c.id == id);
        map.keycaps(at.unwrap()).concat()
    };
    assert_eq!(keys(&prefs, "quick-open"), "⌘O");
    assert_eq!(keys(&prefs, "open"), "⌥⌘O");
    assert_eq!(keys(&prefs, "new-tab"), "", "left unassigned");
    // Only the differences from the defaults are kept.
    assert_eq!(prefs.hotkeys.len(), 3);

    // Later choices here win: the file isn't read again.
    let mut prefs = prefs::Prefs::load(Some(path.clone()));
    prefs.hotkeys.clear();
    prefs.import_electron_hotkeys(support);
    assert_eq!(keys(&prefs, "quick-open"), "⌘P");
    cleanup(&path);
}

#[test]
fn the_about_page_names_both_versions() {
    let path = temp_prefs("versions");
    let mut rt = with_prefs(&path);
    command(&mut rt, ',');
    rt.click("settings-about");
    rt.frame(DT);
    let manifest = include_str!("../../../Cargo.toml");
    let revision = manifest.split("rev = \"").nth(1).unwrap();
    let line = format!(
        "Native preview {} · Rune {}",
        env!("CARGO_PKG_VERSION"),
        &revision[..7]
    );
    let elements = rt.elements();
    assert!(elements.iter().any(|e| e.text.as_deref() == Some(&*line)));
    cleanup(&path);
}

#[test]
fn workspace_settings_pane_detects_justfile_and_persists_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("math-test");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("justfile"),
        "build:\n\techo ok\nclean:\n\techo clean\n",
    )
    .unwrap();
    let prefs_path = dir.path().join("preferences.json");
    let mut rt = with_prefs(&prefs_path);
    rt.update(|s: &mut State, tx| {
        s.switch_workspace(&ws, tx);
    });
    rt.frame(DT);

    // Open Settings and the folder at the foot of the sidebar.
    command(&mut rt, ',');
    rt.click("settings-ws-0");
    rt.frame(DT);
    assert!(rt.find("workspace-detail").is_some());
    assert!(rt.find("ws-different").is_some());
    assert!(rt.find("ws-justfile-group").is_some());

    // Pick a Build recipe and verify it persists in the workspace, not in preferences.json.
    rt.update(|_: &mut State, tx| {
        tx.scroll_into_view_in("settings-content", "ws-justfile-row");
    });
    rt.frame(DT);
    rt.settle_all();
    rt.click("buildRecipe");
    rt.frame(DT);
    rt.click(&item(&rt, "build"));
    rt.frame(DT);
    let mut saved = prefs::Prefs::load(Some(prefs_path.clone()));
    saved.read_workspace(&ws).unwrap();
    assert_eq!(
        saved.workspace_prefs(&ws).build_recipe.as_deref(),
        Some("build")
    );
    assert_eq!(
        std::fs::read_to_string(ws.join(".hibi/workspace.json")).unwrap(),
        "{\n  \"buildRecipe\": \"build\"\n}\n"
    );
}

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(DT);
}

fn typed(rt: &mut Runtime<State>, text: &str) {
    rt.ime(Ime::Commit(text.into()));
    rt.frame(DT);
}

#[test]
fn find_and_slash_move_to_the_settings_search() {
    let path = temp_prefs("search-keys");
    let mut rt = with_prefs(&path);
    let slash = || Key::Text("/".into());
    command(&mut rt, ',');
    rt.click("settings-hotkeys");
    rt.frame(DT);
    press(&mut rt, slash(), Mods::default());
    typed(&mut rt, "status");
    assert_eq!(rt.state.ui.search.text, "status", "the slash isn’t typed");

    // From another field, Find selects the old query and a slash is only text.
    rt.click("hotkey-filter");
    rt.frame(DT);
    press(&mut rt, slash(), Mods::default());
    typed(&mut rt, "tab");
    assert_eq!(rt.state.ui.search.text, "status");
    assert!(rt.state.ui.hotkey_filter.text.ends_with("tab"));
    command(&mut rt, 'f');
    typed(&mut rt, "zen");
    assert_eq!(rt.state.ui.search.text, "zen");
    assert!(rt.state.ui.open && rt.find("editor-find").is_none());

    // An open menu closes rather than staying up behind the field.
    for find in [slash(), Key::Command('f')] {
        rt.click("search-section-settings-appearance");
        rt.frame(DT);
        rt.click("dark-scheme-trigger");
        rt.frame(DT);
        assert!(rt.find("dark-scheme-option-nord").is_some());
        let mods = match find {
            Key::Command(_) => Mods::CMD,
            _ => Mods::default(),
        };
        press(&mut rt, find, mods);
        typed(&mut rt, "zen");
        rt.settle_all();
        assert!(rt.find("dark-scheme-option-nord").is_none());
        assert_eq!(rt.state.ui.search.text, "zen");
    }

    // Neither key does this over a note.
    rt.click("settings-back");
    rt.frame(DT);
    command(&mut rt, 'f');
    assert!(rt.find("editor-find").is_some());
    assert_eq!(rt.state.ui.search.text, "zen");
    cleanup(&path);
}

#[test]
fn code_in_a_sentence_has_room_and_a_path_has_no_chip() {
    let mut rt = Runtime::new(
        (),
        |_: &(), _| {
            let theme = colors("catppuccin-frappe");
            let row = |key: &str| rune::text("No justfile here").key(key.to_owned());
            rune::col()
                .items_start()
                .child(crate::ui::code(row("code"), 3..11, &theme))
                .child(crate::ui::path(row("path"), 3..11, &theme))
        },
        (400.0, 100.0),
        Env::new(true, 2.0),
    );
    rt.frame(0.0);
    let width = |key: &str| {
        let elements = rt.elements();
        let el = elements.iter().find(|e| e.key.as_deref() == Some(key));
        el.unwrap().text_size.unwrap()[0]
    };
    // The same letters in the same face, so the difference is the chip's padding.
    let room = width("code") - width("path");
    assert!((room - 8.0).abs() < 0.6, "the chip reserved {room} pt");
}

/// A folder with a justfile, open, with a second one in the recent list.
fn two_folders(dir: &Path) -> (Runtime<State>, PathBuf, PathBuf) {
    let dir = dir.canonicalize().unwrap();
    let (math, notes) = (dir.join("math"), dir.join("notes"));
    for folder in [&math, &notes] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(math.join("justfile"), "build:\n\ttrue\n\npdfs:\n\ttrue\n").unwrap();
    let mut rt = with_prefs(&dir.join("preferences.json"));
    rt.update(|s: &mut State, tx| s.switch_workspace(&math, tx));
    rt.frame(DT);
    rt.state.recent = vec![math.clone(), notes.clone()];
    (rt, math, notes)
}

#[test]
fn the_folders_wait_at_the_foot_and_each_row_opens_its_page() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, math, notes) = two_folders(dir.path());
    command(&mut rt, ',');
    let top = |rt: &Runtime<State>, key: &str| {
        let elements = rt.elements();
        let el = elements.iter().find(|e| e.key.as_deref() == Some(key));
        el.unwrap_or_else(|| panic!("no element {key}")).rect[1]
    };
    // About ends the pages, well above the folders, and Credits has no row.
    assert!(top(&rt, "settings-workspaces") - top(&rt, "settings-about") > 100.0);
    assert!(rt.find("settings-credits").is_none() && rt.find("settings-versions").is_none());

    rt.click("settings-ws-1");
    rt.frame(DT);
    assert_eq!(rt.state.ui.selected_workspace.as_deref(), Some(&*notes));
    assert!(rt.find("ws-display-math").is_some() && rt.find("ws-justfile-group").is_none());
    assert!(rt.find("ws-open").is_some());

    // General is the way back, and holds autosave.
    rt.click("settings-workspace");
    rt.frame(DT);
    assert!(rt.state.ui.selected_workspace.is_none());
    assert!(rt.find("autosave-enabled").is_some());

    // A difference is named under the app's setting and leads to the folder.
    rt.update(|s: &mut State, _| {
        s.ui.prefs
            .edit_workspace(&math, |w| w.keys = Some(prefs::Keybindings::Vim));
    });
    rt.click("settings-editor");
    rt.frame(DT);
    rt.update(|_: &mut State, tx| {
        tx.scroll_into_view_in("settings-content", "setting-keybindings")
    });
    rt.frame(DT);
    rt.settle_all();
    rt.click("exception-0");
    rt.frame(DT);
    assert_eq!(rt.state.ui.selected_workspace.as_deref(), Some(&*math));

    rt.click("settings-about");
    rt.frame(DT);
    rt.click("about-credits");
    rt.frame(DT);
    assert_eq!(rt.state.ui.section, crate::settings::Section::Credits);
}

#[test]
fn a_folder_that_has_gone_can_be_removed_and_short_windows_keep_every_page() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, _, notes) = two_folders(dir.path());
    std::fs::remove_dir_all(&notes).unwrap();
    command(&mut rt, ',');
    rt.click("settings-ws-1");
    rt.frame(DT);
    rt.click("ws-forget");
    rt.frame(DT);
    assert!(rt.find("settings-ws-1").is_none());
    assert!(rt.state.ui.selected_workspace.is_none());

    // With several folders, the shortest window scrolls them instead of squeezing the pages.
    rt.state
        .recent
        .extend((0..4).map(|i| dir.path().join(i.to_string())));
    rt.state.ui.window_height.set(420.0);
    assert!(!crate::settings::folders_pinned(&rt.state));
}

#[test]
fn typst_math_read_as_latex_is_offered_once_for_five_seconds() {
    use crate::settings::offer::reads_as_typst;
    assert!(reads_as_typst("integral_(-oo)^oo x dif x"));
    assert!(reads_as_typst("sqrt(2)"));
    for latex in ["\\int x \\, dx", "E = mc^2", "x_{foo} + moo", "summary(x)"] {
        assert!(!reads_as_typst(latex), "{latex}");
    }

    let dir = tempfile::tempdir().unwrap();
    let (mut rt, math, _) = two_folders(dir.path());
    let note = math.join("Gauss.md");
    std::fs::write(&note, "$$\nintegral x dif x\n$$\n").unwrap();
    rt.update(|s: &mut State, _| s.open_file(&note).unwrap());
    rt.frame(DT);
    rt.frame(DT);
    assert!(rt.find("math-toast").is_some());
    for _ in 0..30 {
        rt.frame(0.25);
    }
    assert!(rt.find("math-toast").is_none(), "gone after five seconds");
    assert!(!rt.state.ui.prefs.workspace_prefs(&math).typst_display_math);
}

#[test]
fn a_recipe_is_found_by_name_or_asked_for_where_you_are() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, math, _) = two_folders(dir.path());
    let run = |rt: &mut Runtime<State>, id: &str| {
        let command = crate::commands::all()
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .run;
        rt.update(command);
        rt.frame(DT);
    };
    // Nothing is called "export", so the palette asks and keeps the answer.
    run(&mut rt, "workspace-export-just");
    let mode = crate::palette::Mode::Recipe(crate::justfile::Action::Export);
    assert_eq!(rt.state.palette.mode(), Some(mode));
    press(&mut rt, Key::Enter, Mods::default());
    let prefs = rt.state.ui.prefs.workspace_prefs(&math);
    assert_eq!(prefs.export_recipe.as_deref(), Some("pdfs"));
    // "build" needs no question.
    assert_eq!(prefs.build_recipe, None);
    run(&mut rt, "workspace-build");
    assert_eq!(rt.state.palette.mode(), None);
}

#[test]
fn the_tab_limit_is_chosen_in_settings_and_survives_a_restart() {
    let path = temp_prefs("tab-limit");
    let mut rt = with_prefs(&path);
    command(&mut rt, ',');
    rt.click("settings-editor");
    rt.settle_all();
    rt.update(|_: &mut State, tx| tx.scroll_into_view_in("settings-content", "setting-tab-limit"));
    rt.settle_all();
    choose(&mut rt, "tab-limit", "10");
    assert_eq!(rt.state.ui.prefs.editor.tab_limit, 10);
    rt.settle_all();
    drop(rt);
    assert_eq!(with_prefs(&path).state.ui.prefs.editor.tab_limit, 10);
    cleanup(&path);
}

/// The key of the entry of the open word menu that says `label`.
fn item(rt: &Runtime<State>, label: &str) -> String {
    rt.elements()
        .into_iter()
        .filter(|e| e.label.as_deref() == Some(label))
        .filter_map(|e| e.key)
        .find(|key| key.starts_with("word-menu-"))
        .unwrap_or_else(|| panic!("no {label} in the menu"))
}
