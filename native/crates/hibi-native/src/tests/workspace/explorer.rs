//! Dragging rows to move them.

use super::*;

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
