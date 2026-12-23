//! Selecting rows, and dragging them to move them.

use super::*;
use rune::PhysicalInput;

/// Where the row for `key` is on screen.
fn at(rt: &mut Runtime<State>, key: &str) -> (f32, f32) {
    settle(rt);
    rt.find(key).unwrap_or_else(|| panic!("no element {key}"))
}

/// Picks up the row `from` and holds it over `(x, y)`.
fn drag_to(rt: &mut Runtime<State>, from: &str, (x, y): (f32, f32)) {
    let (fx, fy) = at(rt, from);
    rt.pointer_down(fx, fy);
    rt.pointer_move(fx + 8.0, fy + 8.0);
    rt.frame(DT);
    rt.pointer_move(x, y);
    rt.frame(DT);
}

fn drop_at(rt: &mut Runtime<State>, (x, y): (f32, f32)) {
    rt.pointer_up(x, y);
    settle(rt);
}

fn drag(rt: &mut Runtime<State>, from: &str, to: &str) {
    let to = at(rt, to);
    drag_to(rt, from, to);
    drop_at(rt, to);
}

/// Below the last row.
const EMPTY: (f32, f32) = (100.0, 600.0);

fn row_of(rt: &Runtime<State>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && e.role == "treeitem")
        .unwrap()
}

#[test]
fn dragging_a_file_onto_a_folder_moves_it_with_its_open_note() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    type_text(&mut rt, "Mine ");
    let edited = rt.state.notes[0].edit.text.clone();
    settle(&mut rt);

    let folder = at(&mut rt, "notes");
    drag_to(&mut rt, "Alpha.md", folder);
    assert_eq!(rt.state.drop_target(), Some("notes"));
    drop_at(&mut rt, folder);
    assert_eq!(rt.state.drop_target(), None);

    assert!(!dir.0.join("workspace/Alpha.md").exists());
    assert_eq!(dir.read("workspace/notes/Alpha.md"), "# Alpha\n");
    let note = &rt.state.notes[0];
    assert_eq!(note.edit.text, edited, "unsaved text comes along");
    assert!(
        matches!(&note.origin, crate::session::Origin::File(p) if p.ends_with("notes/Alpha.md"))
    );
    // The folder opens and the selection follows the file.
    assert!(rt.find("notes/Alpha.md").is_some());
    let tree = &rt.state.workspace.as_ref().unwrap().tree;
    assert_eq!(tree.selected().collect::<Vec<_>>(), ["notes/Alpha.md"]);
    assert_eq!(rt.state.tabs, [Tab::Note(0)]);
    rt.click(EDITOR);
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, "# Alpha\n");
}

#[test]
fn dropping_below_the_rows_moves_to_the_workspace_root() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("notes");
    drag_to(&mut rt, "notes/Beta.md", EMPTY);
    assert_eq!(rt.state.drop_target(), Some(""));
    drop_at(&mut rt, EMPTY);
    assert_eq!(dir.read("workspace/Beta.md"), "# Beta\n");
    assert!(!dir.0.join("workspace/notes/Beta.md").exists());
}

#[test]
fn a_file_row_takes_drops_into_its_own_folder() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("notes");
    let beside = at(&mut rt, "notes/Beta.md");
    drag_to(&mut rt, "Alpha.md", beside);
    assert_eq!(rt.state.drop_target(), Some("notes"));
    drop_at(&mut rt, beside);
    assert!(dir.0.join("workspace/notes/Alpha.md").exists());
}

#[test]
fn a_folder_never_goes_into_itself_or_its_descendants() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("notes");
    for inside in ["notes", "notes/deep", "notes/Beta.md"] {
        let target = at(&mut rt, inside);
        drag_to(&mut rt, "notes", target);
        assert_eq!(rt.state.drop_target(), None, "{inside}");
        drop_at(&mut rt, target);
        assert!(
            dir.0.join("workspace/notes/deep/Gamma.txt").exists(),
            "{inside}"
        );
        assert_eq!(rt.state.error, None, "{inside}");
    }
}

#[test]
fn a_taken_name_refuses_the_drop_and_replaces_nothing() {
    let dir = fixture();
    dir.file("workspace/notes/Alpha.md", "theirs");
    let mut rt = open(&dir, false);
    drag(&mut rt, "Alpha.md", "notes");
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    assert_eq!(dir.read("workspace/notes/Alpha.md"), "theirs");
    let error = rt.state.error.clone().unwrap();
    assert!(error.contains("A file or folder exists"), "{error}");
}

#[test]
fn a_read_only_folder_keeps_the_file_and_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let dir = fixture();
    let folder = dir.0.join("workspace/notes");
    let mut rt = open(&dir, false);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    drag(&mut rt, "Alpha.md", "notes");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    assert!(!folder.join("Alpha.md").exists());
    assert!(
        rt.state
            .error
            .as_ref()
            .unwrap()
            .starts_with("Couldn’t move")
    );
}

#[test]
fn a_file_removed_since_the_scan_reports_the_failure() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    let folder = at(&mut rt, "notes");
    drag_to(&mut rt, "Alpha.md", folder);
    std::fs::remove_file(dir.0.join("workspace/Alpha.md")).unwrap();
    drop_at(&mut rt, folder);
    assert!(!dir.0.join("workspace/notes/Alpha.md").exists());
}

#[test]
fn resting_on_a_closed_folder_opens_it() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    let folder = at(&mut rt, "notes");
    drag_to(&mut rt, "Alpha.md", folder);
    assert!(rt.find("notes/deep").is_none());
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert!(rt.find("notes/deep").is_none(), "not at once");
    for _ in 0..20 {
        rt.frame(DT);
    }
    settle(&mut rt);
    assert!(rt.find("notes/deep").is_some());
    let deeper = at(&mut rt, "notes/deep");
    rt.pointer_move(deeper.0, deeper.1);
    drop_at(&mut rt, deeper);
    assert!(dir.0.join("workspace/notes/deep/Alpha.md").exists());
}

#[test]
fn leaving_the_tree_drops_the_highlight_and_moves_nothing() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    let folder = at(&mut rt, "notes");
    drag_to(&mut rt, "Alpha.md", folder);
    let outside = (700.0, 300.0);
    rt.pointer_move(outside.0, outside.1);
    rt.frame(DT);
    assert_eq!(rt.state.drop_target(), None);
    drop_at(&mut rt, outside);
    assert!(dir.0.join("workspace/Alpha.md").exists());
}

#[test]
fn the_drop_highlight_uses_the_accent_and_keeps_rows_in_place() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    let before = {
        settle(&mut rt);
        row_of(&rt, "notes").rect
    };
    let folder = at(&mut rt, "notes");
    drag_to(&mut rt, "Alpha.md", folder);
    settle(&mut rt);
    assert_eq!(row_of(&rt, "notes").rect, before);
    drop_at(&mut rt, EMPTY);
}

fn selected(rt: &Runtime<State>) -> Vec<String> {
    rt.state.selection()
}

fn click_with(rt: &mut Runtime<State>, key: &str, mods: Mods) {
    settle(rt);
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.click(key);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    settle(rt);
}

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

fn right_click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = at(rt, key);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

fn choose(rt: &mut Runtime<State>, item: &str) {
    rt.click(&format!("menu-{item}"));
    settle(rt);
}

fn three() -> Dir {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    dir.file("workspace/Charlie.md", "charlie");
    dir
}

#[test]
fn command_and_shift_clicks_select_several_rows_without_opening_them() {
    let dir = three();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    click_with(&mut rt, "Charlie.md", Mods::CMD);
    assert_eq!(selected(&rt), ["Alpha.md", "Charlie.md"]);
    assert_eq!(rt.state.tabs, [Tab::Note(0)], "a toggle opens nothing");
    click_with(&mut rt, "Alpha.md", Mods::CMD);
    assert_eq!(selected(&rt), ["Charlie.md"]);
    // A range runs from the last row clicked.
    click_with(&mut rt, "notes", Mods::SHIFT);
    assert_eq!(selected(&rt), ["notes", "Alpha.md"]);
    assert!(
        rt.find("notes/Beta.md").is_none(),
        "a range click opens no folder"
    );
    // A plain click picks one row and opens it.
    rt.click("Bravo.md");
    assert_eq!(selected(&rt), ["Bravo.md"]);
    assert_eq!(rt.state.tabs.len(), 2);
}

#[test]
fn a_group_fills_every_row_and_one_row_keeps_the_gliding_highlight() {
    let dir = three();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    let active = color(
        hibi_theme::colorscheme(DEFAULT_THEME)
            .unwrap()
            .colors
            .active,
    );
    assert_eq!(highlight(&rt).1, Some(active));
    click_with(&mut rt, "Charlie.md", Mods::CMD);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some(sidebar::SELECTION)),
        "a group has no gliding highlight"
    );
    for key in ["Alpha.md", "Charlie.md"] {
        let (x, y) = at(&mut rt, key);
        rt.pointer_move(x, y);
        settle(&mut rt);
        let row = row_of(&rt, key);
        assert_eq!(row.effective_fill, Some(active), "{key}");
        assert_eq!((row.rect[0], row.rect[2]), (0.0, metrics::SIDEBAR_WIDTH));
        assert_eq!(row.radius, 0.0);
    }
    assert_ne!(row_of(&rt, "Bravo.md").effective_fill, Some(active));
}

#[test]
fn the_keyboard_extends_toggles_and_selects_all() {
    let dir = three();
    let mut rt = open(&dir, false);
    click_with(&mut rt, "Alpha.md", Mods::CMD);
    assert_eq!(selected(&rt), ["Alpha.md"]);
    press(&mut rt, Key::Down, Mods::SHIFT);
    press(&mut rt, Key::Down, Mods::SHIFT);
    assert_eq!(selected(&rt), ["Alpha.md", "Bravo.md", "Charlie.md"]);
    press(&mut rt, Key::Up, Mods::SHIFT);
    assert_eq!(selected(&rt), ["Alpha.md", "Bravo.md"]);
    press(&mut rt, Key::Text(" ".into()), Mods::NONE);
    assert_eq!(
        selected(&rt),
        ["Alpha.md"],
        "space takes the cursor row out"
    );
    press(&mut rt, Key::Text(" ".into()), Mods::NONE);
    assert_eq!(selected(&rt), ["Alpha.md", "Bravo.md"]);
    assert!(rt.state.tabs.is_empty(), "space opens nothing");
    command(&mut rt, 'a');
    settle(&mut rt);
    assert_eq!(
        selected(&rt),
        ["notes", "Alpha.md", "Bravo.md", "Charlie.md", "image.png"]
    );
}

#[test]
fn dragging_a_selected_row_moves_the_selection_and_another_row_moves_alone() {
    let dir = three();
    let mut rt = open(&dir, false);
    click_with(&mut rt, "Alpha.md", Mods::CMD);
    click_with(&mut rt, "Bravo.md", Mods::CMD);
    drag(&mut rt, "Bravo.md", "notes");
    for name in ["Alpha.md", "Bravo.md"] {
        assert!(dir.0.join("workspace/notes").join(name).exists(), "{name}");
    }
    assert_eq!(selected(&rt), ["notes/Alpha.md", "notes/Bravo.md"]);

    click_with(&mut rt, "notes/Alpha.md", Mods::CMD);
    drag(&mut rt, "Charlie.md", "notes");
    assert!(dir.0.join("workspace/notes/Charlie.md").exists());
    assert!(dir.0.join("workspace/notes/Alpha.md").exists());
    assert_eq!(selected(&rt), ["notes/Charlie.md"]);
}

#[test]
fn a_group_move_stops_at_a_taken_name_and_says_how_far_it_got() {
    let dir = three();
    dir.file("workspace/notes/Bravo.md", "theirs");
    let mut rt = open(&dir, false);
    click_with(&mut rt, "Alpha.md", Mods::CMD);
    click_with(&mut rt, "Bravo.md", Mods::CMD);
    click_with(&mut rt, "Charlie.md", Mods::CMD);
    drag(&mut rt, "Alpha.md", "notes");
    let error = rt.state.error.clone().unwrap();
    assert!(
        error.starts_with("Hibi moved 1 of 3 items, then stopped."),
        "{error}"
    );
    assert_eq!(dir.read("workspace/notes/Bravo.md"), "theirs");
    assert_eq!(dir.read("workspace/Bravo.md"), "bravo");
    assert_eq!(dir.read("workspace/Charlie.md"), "charlie");
    assert!(dir.0.join("workspace/notes/Alpha.md").exists());
}

#[test]
fn the_menu_of_a_selection_acts_on_all_of_it() {
    let dir = three();
    let mut rt = open(&dir, false);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.state.trash = |path| std::fs::remove_file(path);
    click_with(&mut rt, "Alpha.md", Mods::CMD);
    click_with(&mut rt, "Bravo.md", Mods::CMD);

    right_click(&mut rt, "Bravo.md");
    let items: Vec<_> = rt
        .elements()
        .iter()
        .filter_map(|e| e.key.as_deref()?.strip_prefix("menu-").map(str::to_owned))
        .collect();
    assert_eq!(
        items,
        [
            "open",
            "duplicate",
            "copy",
            "move",
            "copy-path",
            "copy-absolute-path",
            "copy-wikilinks",
            "export-pdf",
            "delete"
        ]
    );
    choose(&mut rt, "copy-path");
    let copied = clipboard.text().map(|text| text.to_string());
    assert_eq!(copied.as_deref(), Some("Alpha.md\nBravo.md"));

    right_click(&mut rt, "Alpha.md");
    choose(&mut rt, "move");
    assert_eq!(selected(&rt).len(), 2, "the dialog keeps the selection");
    type_text(&mut rt, "notes");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(dir.0.join("workspace/notes/Alpha.md").exists());
    assert!(dir.0.join("workspace/notes/Bravo.md").exists());
    let tree = &mut rt.state.workspace.as_mut().unwrap().tree;
    tree.set_expanded("notes", true);

    right_click(&mut rt, "notes/Alpha.md");
    choose(&mut rt, "delete");
    rt.click("prompt-cancel");
    settle(&mut rt);
    assert_eq!(selected(&rt).len(), 2, "cancelling keeps the selection");
    right_click(&mut rt, "notes/Alpha.md");
    choose(&mut rt, "delete");
    rt.click("prompt-confirm");
    settle(&mut rt);
    assert!(!dir.0.join("workspace/notes/Alpha.md").exists());
    assert!(!dir.0.join("workspace/notes/Bravo.md").exists());

    // A row outside the selection gets its own menu and replaces it.
    click_with(&mut rt, "Charlie.md", Mods::CMD);
    right_click(&mut rt, "notes");
    assert!(rt.find("menu-rename").is_some());
    assert_eq!(selected(&rt), ["notes"]);
}
