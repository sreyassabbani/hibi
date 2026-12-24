//! Workspace settings kept in the workspace, as the running app reads and writes them.

use super::*;
use crate::prefs::Keybindings;

const FILE: &str = "workspace/.hibi/workspace.json";

fn choose_keys(rt: &mut Runtime<State>, keys: &str) {
    // A folder lists only what it answers differently, so the setting is added first.
    if rt.find("workspace-keys-trigger").is_none() {
        rt.click("ws-add-trigger");
        rt.frame(DT);
        rt.click("ws-add-option-keys");
        rt.frame(DT);
    }
    rt.click("workspace-keys-trigger");
    rt.frame(DT);
    rt.click(&format!("workspace-keys-option-{keys}"));
    rt.frame(DT);
}

/// Settings → the open folder.
fn open_page(rt: &mut Runtime<State>) {
    command(rt, ',');
    rt.click("settings-ws-0");
    rt.frame(DT);
}

#[test]
fn the_settings_page_writes_the_file_and_shows_outside_edits() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    assert!(!dir.0.join("workspace/.hibi").exists());
    open_page(&mut rt);
    choose_keys(&mut rt, "vim");
    assert_eq!(dir.read(FILE), "{\n  \"keybindings\": \"vim\"\n}\n");
    assert_eq!(rt.state.editing_keys(), Keybindings::Vim);

    // A pull changes the file while Settings is closed.
    command(&mut rt, ',');
    dir.file(FILE, r#"{"keybindings":"helix"}"#);
    assert_eq!(rt.state.editing_keys(), Keybindings::Vim, "not watched");
    // Settings comes back to the workspace's page.
    command(&mut rt, ',');
    rt.frame(DT);
    assert_eq!(rt.state.editing_keys(), Keybindings::Helix);

    rt.click("ws-keys-reset");
    rt.frame(DT);
    assert!(!dir.0.join("workspace/.hibi").exists());
    assert_eq!(rt.state.ui.error, None);
}

#[test]
fn opening_a_workspace_reads_its_file() {
    let dir = fixture();
    dir.file(FILE, r#"{"keybindings":"vim"}"#);
    let rt = open(&dir, false);
    assert_eq!(rt.state.editing_keys(), Keybindings::Vim);
    assert_eq!(rt.state.error, None);
}

#[test]
fn a_malformed_file_is_reported_and_left_alone() {
    let dir = fixture();
    dir.file(FILE, "{ broken");
    dir.file("other/Note.md", "x");
    let mut rt = open(&dir, false);
    let error = rt.state.error.clone().expect("an error");
    assert!(error.contains("workspace.json"), "{error}");

    // Switching to it from elsewhere keeps the message past the change of tab.
    let root = dir.0.join("workspace");
    rt.update(|s: &mut State, tx| s.switch_workspace(&dir.0.join("other"), tx));
    rt.frame(DT);
    rt.update(|s: &mut State, tx| s.switch_workspace(&root, tx));
    rt.frame(DT);
    assert_eq!(rt.state.error.as_deref(), Some(&*error));

    open_page(&mut rt);
    assert!(
        rt.state
            .ui
            .error
            .as_deref()
            .unwrap()
            .contains("workspace.json")
    );
    // The page says so itself, and offers nothing that would write over the file.
    assert!(rt.find("ws-notice").is_some() && rt.find("ws-reveal").is_some());
    assert!(rt.find("settings-error").is_none());
    assert!(rt.find("ws-add-trigger").is_none());
    assert_eq!(dir.read(FILE), "{ broken");
}

#[test]
fn the_settings_folder_is_not_part_of_the_notes() {
    let dir = fixture();
    dir.file(FILE, r#"{"buildRecipe":"build"}"#);
    dir.file("workspace/.hibi/Hidden note.md", "needle");
    let mut state = State::load(None).unwrap();
    state.ui.prefs.all_files = true;
    state.open_workspace(&dir.0.join("workspace")).unwrap();
    let mut rt = runtime(state);
    let hidden = |path: &String| path.contains(".hibi");
    // Search, backlinks and website export all start from these lists.
    assert!(!rt.state.listed_files().iter().any(hidden));
    assert!(!rt.state.workspace_files().iter().any(hidden));
    let linkable = hibi_workspace::vault_files(&dir.0.join("workspace")).unwrap();
    assert!(!linkable.iter().any(hidden));
    assert!(rt.find(".hibi").is_none());
    rt.frame(DT);
}

#[test]
fn what_replaces_something_is_simply_there_on_the_next_frame() {
    let mut rt = samples();
    let mut at_once = |name: &str, act: &dyn Fn(&mut Runtime<State>)| {
        settle(&mut rt);
        act(&mut rt);
        // One frame to make the change, one more for anything unwanted to be under way.
        rt.frame(DT);
        rt.frame(DT);
        let fading: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| e.exiting)
            .filter_map(|e| e.key)
            .collect();
        assert!(fading.is_empty(), "{name} left these fading: {fading:?}");
        // Within a screen a highlight may still be gliding. A whole screen arrives at rest.
        if ["open-settings", "settings-back"].contains(&name) {
            assert!(!rt.animating(), "{name} left something moving");
        }
    };
    for key in [
        "open-settings",
        "settings-editor",
        "settings-about",
        "settings-back",
        "view-search",
        "view-workspace",
        "new-tab",
    ] {
        at_once(key, &|rt| rt.click(key));
    }
    // Zen mode is reached from the menu and the palette, so ask for their motion.
    for name in ["zen on", "zen off"] {
        at_once(name, &|rt| {
            rt.update(|s: &mut State, tx: &mut rune::Tx| {
                tx.animated();
                s.toggle_zen(tx);
            })
        });
    }
}

#[test]
fn settings_keeps_the_sidebar_as_wide_as_the_notes_have_it() {
    let width = |rt: &Runtime<State>, key: &str| {
        let elements = rt.elements().into_iter();
        let mut found = elements.filter(|e| e.key.as_deref() == Some(key));
        found.next().unwrap_or_else(|| panic!("no {key}")).rect[2]
    };
    let mut rt = samples();
    rt.update(|s: &mut State, _: &mut rune::Tx| s.ui.prefs.sidebar_width = Some(320));
    settle(&mut rt);
    command(&mut rt, ',');
    // Not settled: the two screens have the same edge, so nothing has to travel to it.
    assert_eq!(width(&rt, "settings-sidebar"), 320.0);
    assert_eq!(width(&rt, "file-controls"), 320.0);
}
