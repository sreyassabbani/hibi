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
