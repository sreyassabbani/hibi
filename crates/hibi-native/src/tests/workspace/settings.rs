//! Workspace settings kept in the workspace, as the running app reads and writes them.

use super::*;
use crate::prefs::Keybindings;

const FILE: &str = "workspace/.hibi/workspace.json";

fn choose_keys(rt: &mut Runtime<State>, keys: &str) {
    rt.click("workspace-keys-trigger");
    rt.frame(DT);
    rt.click(&format!("workspace-keys-option-{keys}"));
    rt.frame(DT);
}

/// Settings → Workspace settings → the open workspace.
fn open_page(rt: &mut Runtime<State>) {
    command(rt, ',');
    rt.click("settings-workspace");
    rt.frame(DT);
    rt.click("workspace-item-0");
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

    choose_keys(&mut rt, "__none__");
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
    choose_keys(&mut rt, "vim");
    assert!(
        rt.state
            .ui
            .error
            .as_deref()
            .unwrap()
            .contains("Couldn’t save")
    );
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
