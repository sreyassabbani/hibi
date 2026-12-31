//! Context menus and what their actions do to files and open notes.

use super::*;
use crate::sidebar::View;

/// Right-clicks the element keyed `key`.
fn right_click(rt: &mut Runtime<State>, key: &str) {
    settle(rt);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

fn choose(rt: &mut Runtime<State>, item: &str) {
    rt.click(&format!("menu-{item}"));
    settle(rt);
}

fn menu_items(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|e| e.key.as_deref()?.strip_prefix("menu-").map(str::to_owned))
        .collect()
}

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::NONE,
    });
    settle(rt);
}

/// Moves files into a folder beside the workspace, never into the real Trash.
fn fake_trash(path: &Path) -> std::io::Result<()> {
    let bin = path.ancestors().find(|p| p.ends_with("workspace")).unwrap();
    let bin = bin.with_file_name("trash");
    std::fs::create_dir_all(&bin)?;
    std::fs::rename(path, bin.join(path.file_name().unwrap()))
}

#[test]
fn right_clicking_a_file_lists_its_actions_and_escape_closes_the_menu() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    right_click(&mut rt, "Alpha.md");
    let file = [
        "history",
        "rename",
        "duplicate",
        "copy",
        "move",
        "copy-path",
        "copy-absolute-path",
        "reveal",
        "copy-wikilinks",
        "open-linked",
        "switch-linked",
        "delete",
    ];
    assert_eq!(menu_items(&rt), file);
    assert_eq!(rt.state.active_note(), None, "a right click opens nothing");
    press(&mut rt, Key::Escape);
    assert!(!rt.state.modal());
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert!(menu_items(&rt).is_empty());

    right_click(&mut rt, "notes");
    assert_eq!(menu_items(&rt)[..2], ["new-file", "new-folder"]);
    // A folder has no file history and nothing to link to or open the links of.
    let folder: Vec<_> = (file.iter().copied())
        .filter(|key| !["history", "copy-wikilinks", "open-linked", "switch-linked"].contains(key))
        .collect();
    assert_eq!(menu_items(&rt)[2..], folder);
    press(&mut rt, Key::Escape);

    // The space below the last row belongs to the workspace.
    rt.secondary_down(100.0, 600.0);
    rt.secondary_up(100.0, 600.0);
    settle(&mut rt);
    assert_eq!(menu_items(&rt), ["new-file", "new-folder", "reveal"]);
}

#[test]
fn renaming_keeps_the_open_note_its_edits_and_its_undo_history() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    type_text(&mut rt, "Mine ");
    let edited = rt.state.notes[0].edit.text.clone();

    right_click(&mut rt, "Alpha.md");
    choose(&mut rt, "rename");
    type_text(&mut rt, "Omega");
    press(&mut rt, Key::Enter);
    assert!(dir.0.join("workspace/Omega.md").exists());
    assert!(!dir.0.join("workspace/Alpha.md").exists());
    let note = &rt.state.notes[0];
    assert_eq!(
        (note.title.as_str(), &note.edit.text),
        ("Omega.md", &edited)
    );
    assert_eq!(note.conflict, None);
    assert!(rt.find("Omega.md").is_some());

    command(&mut rt, 's');
    assert_eq!(dir.read("workspace/Omega.md"), edited);

    // A name that is taken changes nothing and says why.
    dir.file("workspace/Taken.md", "taken");
    wait_for(&mut rt, "the new row", |rt| rt.find("Taken.md").is_some());
    right_click(&mut rt, "Omega.md");
    choose(&mut rt, "rename");
    type_text(&mut rt, "Taken");
    press(&mut rt, Key::Enter);
    assert_eq!(dir.read("workspace/Taken.md"), "taken");
    assert_eq!(dir.read("workspace/Omega.md"), edited);
    assert!(rt.state.error.as_ref().unwrap().contains("exists"));
}

#[test]
fn renaming_a_folder_moves_its_open_notes_and_keeps_it_expanded() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("notes");
    settle(&mut rt);
    rt.click("notes/Beta.md");
    right_click(&mut rt, "notes");
    choose(&mut rt, "rename");
    type_text(&mut rt, "ideas");
    press(&mut rt, Key::Enter);
    assert!(rt.find("ideas/Beta.md").is_some(), "still expanded");
    type_into_editor(&mut rt, "More ");
    command(&mut rt, 's');
    assert!(dir.read("workspace/ideas/Beta.md").contains("More "));
}

fn type_into_editor(rt: &mut Runtime<State>, text: &str) {
    rt.click(EDITOR);
    type_text(rt, text);
}

#[test]
fn new_files_open_and_start_with_their_name_selected() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("new-file");
    settle(&mut rt);
    assert_eq!(dir.read("workspace/untitled.md"), "");
    type_text(&mut rt, "Plans");
    press(&mut rt, Key::Enter);
    assert!(dir.0.join("workspace/Plans.md").exists());
    let active = rt.state.active_note().unwrap();
    assert_eq!(rt.state.notes[active].title, "Plans.md");

    right_click(&mut rt, "notes");
    choose(&mut rt, "new-folder");
    type_text(&mut rt, "drafts");
    press(&mut rt, Key::Enter);
    assert!(dir.0.join("workspace/notes/drafts").is_dir());
}

#[test]
fn copying_and_moving_ask_for_a_path_and_refuse_to_replace() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    right_click(&mut rt, "Alpha.md");
    choose(&mut rt, "duplicate");
    assert_eq!(dir.read("workspace/Alpha copy.md"), "# Alpha\n");

    right_click(&mut rt, "Alpha.md");
    choose(&mut rt, "move");
    command(&mut rt, 'a');
    type_text(&mut rt, "notes/Beta.md");
    press(&mut rt, Key::Enter);
    assert!(rt.find("prompt-error").is_some(), "the dialog stays open");
    assert_eq!(dir.read("workspace/notes/Beta.md"), "# Beta\n");

    command(&mut rt, 'a');
    type_text(&mut rt, "notes/Alpha.md");
    rt.click("prompt-confirm");
    settle(&mut rt);
    assert!(rt.find("prompt-confirm").is_none());
    assert_eq!(dir.read("workspace/notes/Alpha.md"), "# Alpha\n");
    assert!(!dir.0.join("workspace/Alpha.md").exists());
}

#[test]
fn paths_go_to_the_clipboard_and_finder() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.click("notes");
    right_click(&mut rt, "notes/Beta.md");
    choose(&mut rt, "copy-path");
    let copied = clipboard.text();
    assert_eq!(copied.as_deref().map(String::as_str), Some("notes/Beta.md"));
    right_click(&mut rt, "notes/Beta.md");
    choose(&mut rt, "reveal");
    assert_eq!(rt.take_path_requests().len(), 1);
}

#[test]
fn trashing_asks_first_and_never_loses_unsaved_text() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.state.trash = fake_trash;
    rt.click("Alpha.md");
    right_click(&mut rt, "Alpha.md");
    choose(&mut rt, "delete");
    rt.click("prompt-cancel");
    settle(&mut rt);
    assert!(dir.0.join("workspace/Alpha.md").exists());

    right_click(&mut rt, "Alpha.md");
    choose(&mut rt, "delete");
    rt.click("prompt-confirm");
    settle(&mut rt);
    assert!(dir.0.join("trash/Alpha.md").exists());
    assert!(
        rt.state.tabs.is_empty(),
        "a saved note closes with its file"
    );

    rt.click("notes");
    settle(&mut rt);
    rt.click("notes/Beta.md");
    type_text(&mut rt, "Unsaved ");
    right_click(&mut rt, "notes");
    choose(&mut rt, "delete");
    rt.click("prompt-confirm");
    settle(&mut rt);
    assert!(!dir.0.join("workspace/notes").exists());
    let active = rt.state.active_note().expect("the edited note stays open");
    assert!(rt.state.notes[active].edit.text.contains("Unsaved "));
}

#[test]
fn tab_menus_close_the_right_tabs() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    for _ in 0..3 {
        rt.click("new-tab");
    }
    settle(&mut rt);
    let tabs = rt.state.tabs.clone();
    right_click(&mut rt, &format!("t-{}", tabs[1].key()));
    assert_eq!(
        menu_items(&rt),
        [
            "close",
            "close-others",
            "close-right",
            "close-left",
            "split-right",
            "pin",
            "group",
            "copy-wikilinks",
            "save-tabs",
            "reopen"
        ]
    );
    choose(&mut rt, "close-right");
    assert_eq!(rt.state.tabs, tabs[..2]);
    assert_eq!(rt.state.active, Some(tabs[1]));
    right_click(&mut rt, &format!("t-{}", tabs[1].key()));
    choose(&mut rt, "close-left");
    assert_eq!(rt.state.tabs, tabs[1..2]);
    // Every other choice is unavailable for the only tab left.
    right_click(&mut rt, &format!("t-{}", tabs[1].key()));
    choose(&mut rt, "close-others");
    assert_eq!(rt.state.tabs, tabs[1..2]);
}

#[test]
fn the_workspaces_view_switches_and_forgets_folders() {
    let dir = fixture();
    dir.file("second/Other.md", "# Other\n");
    let mut rt = open(&dir, false);
    let second = dir.0.join("second");
    rt.state.open_workspace(&second).unwrap();
    rt.click("view-workspaces");
    settle(&mut rt);
    assert_eq!(rt.state.recent.len(), 2);
    rt.click("workspace-1");
    settle(&mut rt);
    assert_eq!(rt.state.workspace.as_ref().unwrap().name, "workspace");
    assert_eq!(rt.state.view, View::Workspace);

    rt.click("view-workspaces");
    right_click(&mut rt, "workspace-1");
    choose(&mut rt, "forget");
    assert_eq!(rt.state.recent, [dir.0.join("workspace")]);
    assert!(second.exists());
}

#[test]
fn every_file_is_listed_and_one_that_is_not_text_says_so() {
    let dir = fixture();
    dir.file("workspace/data.csv", "a,b\n1,*2*\n");
    dir.file("workspace/.env", "KEY=1\n");
    std::fs::write(dir.0.join("workspace/song.mp3"), [0u8, 255, 1, 2]).unwrap();
    let mut rt = open(&dir, false);
    settle(&mut rt);
    for file in ["data.csv", ".env", "song.mp3", "image.png"] {
        assert!(rt.find(file).is_some(), "{file}");
    }
    assert!(rt.find(".git").is_none());

    // Text of any kind opens as it is, and saves.
    rt.click("data.csv");
    settle(&mut rt);
    let i = rt.state.active_note().unwrap();
    assert!(!rt.state.notes[i].is_formatted());
    type_text(&mut rt, "x,y\n");
    command(&mut rt, 's');
    assert!(dir.read("workspace/data.csv").contains("x,y\n"));

    rt.click("song.mp3");
    settle(&mut rt);
    assert!(rt.find("open-elsewhere").is_some());
    assert_eq!(rt.state.active_note(), None);
    rt.click("show-in-finder");
    assert_eq!(rt.take_path_requests().len(), 1);
    let tabs = rt.state.tabs.len();
    rt.click("song.mp3");
    assert_eq!(rt.state.tabs.len(), tabs, "one tab per file");

    // Turned off, the sidebar lists notes only, at once.
    command(&mut rt, ',');
    rt.click("settings-workspace");
    rt.frame(DT);
    rt.click("show-all-files");
    rt.click("settings-back");
    settle(&mut rt);
    assert!(rt.find("data.csv").is_none() && rt.find("Alpha.md").is_some());
}

#[test]
fn typeset_documents_without_a_compiler_lead_to_settings() {
    use crate::preview::typeset::Engine;

    for (title, body, engine) in [
        ("Desk.typ", "= Desk\n", Engine::Typst),
        ("Desk.tex", "\\documentclass{article}\n", Engine::Latex),
        ("Desk.org", "* Desk\n", Engine::Pandoc),
    ] {
        let dir = fixture();
        dir.file(&format!("workspace/{title}"), body);
        let mut rt = open(&dir, false);
        let program = engine.command();
        *engine.pref(&mut rt.state.ui.prefs) = Some(dir.0.join("nowhere").join(program));
        rt.click(title);
        settle(&mut rt);
        rt.click(&format!("set-up-{program}"));
        settle(&mut rt);
        assert!(rt.find(&format!("setting-{program}")).is_some());
        rt.click(&format!("{program}-automatic"));
        assert_eq!(engine.chosen(&rt.state.ui.prefs), None);
    }
}

#[test]
fn saved_history_survives_reopening_and_restore_is_undoable() {
    let dir = fixture();
    let open_with_history = || {
        let mut rt = open(&dir, false);
        rt.state.history.folder = Some(dir.support().join("history"));
        rt.click("Alpha.md");
        settle(&mut rt);
        rt
    };
    let mut rt = open_with_history();
    type_text(&mut rt, "Revised ");
    command(&mut rt, 's');
    let saved = dir.read("workspace/Alpha.md");
    assert_ne!(saved, "# Alpha\n");
    drop(rt);

    let mut rt = open_with_history();
    rt.update(crate::history::show);
    settle(&mut rt);
    open_days(&mut rt);
    rt.click("history-version-1");
    settle(&mut rt);
    rt.click("history-restore");
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "# Alpha\n");
    assert_eq!(dir.read("workspace/Alpha.md"), saved);
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, saved);
}

#[test]
fn saved_undo_history_reopens_and_all_steps_moves_the_live_stack() {
    let dir = fixture();
    let open_with_history = || {
        let mut rt = open(&dir, false);
        rt.state.use_history(dir.support().join("history"));
        rt.click("Alpha.md");
        settle(&mut rt);
        rt
    };
    let mut rt = open_with_history();
    type_text(&mut rt, "More ");
    command(&mut rt, 's');
    let saved = dir.read("workspace/Alpha.md");
    assert_ne!(saved, "# Alpha\n");
    drop(rt);

    let mut rt = open_with_history();
    assert_eq!(rt.state.notes[0].edit.history_len(), (1, 0));
    rt.update(crate::history::show);
    settle(&mut rt);
    rt.click("history-undo-tree");
    settle(&mut rt);
    rt.click("history-step--1");
    settle(&mut rt);
    rt.click("history-jump");
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "# Alpha\n");
    assert_eq!(rt.state.notes[0].edit.history_len(), (0, 1));
    assert_eq!(dir.read("workspace/Alpha.md"), saved);
}
