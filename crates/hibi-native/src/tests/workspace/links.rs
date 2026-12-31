//! Links follow a renamed or moved file in an Obsidian vault.

use super::*;
use std::os::unix::fs::PermissionsExt;

const INDEX: &str = "See [[Plan|the plan]] and [it](notes/Plan.md).\n\n`[[Plan]]`\n";
const UPDATED: &str = "See [[Road map|the plan]] and [it](notes/Road%20map.md).\n\n`[[Plan]]`\n";

fn vault(settings: &str) -> Dir {
    let dir = Dir::new();
    dir.file("workspace/.obsidian/app.json", settings);
    dir.file("workspace/Index.md", INDEX);
    dir.file("workspace/notes/Plan.md", "[home](../Index.md)\n");
    dir.file("workspace/notes/Other.md", "![[Plan#Next]]\n");
    dir
}

fn right_click(rt: &mut Runtime<State>, key: &str) {
    settle(rt);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::NONE,
    });
    settle(rt);
}

/// Renames `row` through its menu, as a person does.
fn rename(rt: &mut Runtime<State>, row: &str, to: &str) {
    right_click(rt, row);
    rt.click("menu-rename");
    settle(rt);
    type_text(rt, to);
    press(rt, Key::Enter);
}

fn expand(rt: &mut Runtime<State>, folder: &str) {
    rt.click(folder);
    settle(rt);
}

#[test]
fn renaming_a_note_updates_the_links_to_it() {
    let dir = vault("{}");
    let mut rt = open(&dir, false);
    expand(&mut rt, "notes");
    rename(&mut rt, "notes/Plan.md", "Road map");
    assert_eq!(rt.state.error, None);
    assert_eq!(dir.read("workspace/Index.md"), UPDATED);
    assert_eq!(dir.read("workspace/notes/Other.md"), "![[Road map#Next]]\n");
    assert_eq!(
        dir.read("workspace/notes/Road map.md"),
        "[home](../Index.md)\n"
    );
}

#[test]
fn an_open_note_takes_the_new_links_as_an_undoable_edit() {
    let dir = vault("{}");
    let mut rt = open(&dir, false);
    rt.click("Index.md");
    type_text(&mut rt, "Unsaved.\n");
    let before = rt.state.notes[0].edit.text.clone();
    let history = rt.state.notes[0].edit.history_len().0;
    expand(&mut rt, "notes");
    rename(&mut rt, "notes/Plan.md", "Road map");

    let note = &rt.state.notes[0];
    let expected = before.replace(INDEX, UPDATED);
    assert_eq!(note.edit.text, expected, "the unsaved text stays");
    assert_eq!(note.edit.history_len().0, history + 1, "one undo step");
    assert_eq!(
        dir.read("workspace/Index.md"),
        UPDATED,
        "without the unsaved text"
    );
    assert_eq!(&*note.original, UPDATED);
    assert_eq!(note.conflict, None);
    assert!(note.changed());

    command(&mut rt, 's');
    assert_eq!(dir.read("workspace/Index.md"), expected);
    rt.click(EDITOR);
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, before);
}

#[test]
fn a_clean_open_note_stays_clean_and_the_moved_one_follows() {
    let dir = vault("{}");
    let mut rt = open(&dir, false);
    rt.click("Index.md");
    expand(&mut rt, "notes");
    rt.click("notes/Plan.md");
    // Drag the note out of its folder: its own relative link changes too.
    let (x, y) = rt.find("notes/Plan.md").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 8.0, y + 8.0);
    rt.frame(DT);
    rt.pointer_move(100.0, 600.0);
    rt.frame(DT);
    rt.pointer_up(100.0, 600.0);
    settle(&mut rt);
    assert_eq!(rt.state.error, None);
    assert_eq!(dir.read("workspace/Plan.md"), "[home](Index.md)\n");
    let plan = &rt.state.notes[1];
    assert_eq!(plan.edit.text, "[home](Index.md)\n");
    assert!(!plan.changed());
    let index = &rt.state.notes[0];
    assert_eq!(index.edit.text, dir.read("workspace/Index.md"));
    assert!(
        index.edit.text.contains("[it](Plan.md)"),
        "{}",
        index.edit.text
    );
    assert!(!index.changed());
    // Another frame of watching finds nothing changed outside.
    std::thread::sleep(Duration::from_millis(400));
    settle(&mut rt);
    assert!(rt.state.notes.iter().all(|note| note.conflict.is_none()));
}

#[test]
fn a_folder_that_is_not_a_vault_keeps_its_links() {
    let dir = vault("{}");
    std::fs::remove_dir_all(dir.0.join("workspace/.obsidian")).unwrap();
    let mut rt = open(&dir, false);
    expand(&mut rt, "notes");
    rename(&mut rt, "notes/Plan.md", "Road map");
    assert!(dir.0.join("workspace/notes/Road map.md").exists());
    assert_eq!(dir.read("workspace/Index.md"), INDEX);
}

#[test]
fn a_vault_with_updates_off_asks_before_each_move() {
    for (button, updated) in [("links-update", true), ("links-keep", false), ("", false)] {
        let dir = vault("{\"alwaysUpdateLinks\": false}");
        let mut rt = open(&dir, false);
        expand(&mut rt, "notes");
        rename(&mut rt, "notes/Plan.md", "Road map");
        // Nothing moves before the answer.
        assert!(dir.0.join("workspace/notes/Plan.md").exists(), "{button}");
        assert!(rt.state.modal(), "{button}");
        if button.is_empty() {
            press(&mut rt, Key::Escape);
        } else {
            rt.click(button);
            settle(&mut rt);
        }
        assert!(!rt.state.modal(), "{button}");
        assert!(
            dir.0.join("workspace/notes/Road map.md").exists(),
            "{button}"
        );
        let index = if updated { UPDATED } else { INDEX };
        assert_eq!(dir.read("workspace/Index.md"), index, "{button}");
    }
}

#[test]
fn the_move_dialog_hands_over_to_the_question_about_links() {
    let dir = vault("{\"alwaysUpdateLinks\": false}");
    let mut rt = open(&dir, false);
    expand(&mut rt, "notes");
    right_click(&mut rt, "notes/Plan.md");
    rt.click("menu-move");
    settle(&mut rt);
    command(&mut rt, 'a');
    type_text(&mut rt, "Road map.md");
    press(&mut rt, Key::Enter);
    assert!(rt.find("links-keep").is_some() && rt.state.modal());
    press(&mut rt, Key::Enter);
    assert!(!rt.state.modal(), "Return takes the default button");
    assert_eq!(dir.read("workspace/notes/Other.md"), "![[Road map#Next]]\n");
    assert!(dir.0.join("workspace/Road map.md").exists());
}

#[test]
fn a_read_only_referrer_stops_the_rename_before_anything_changes() {
    let dir = vault("{}");
    let other = dir.0.join("workspace/notes/Other.md");
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o444)).unwrap();
    let mut rt = open(&dir, false);
    rt.click("Index.md");
    expand(&mut rt, "notes");
    rename(&mut rt, "notes/Plan.md", "Road map");
    let error = rt.state.error.clone().unwrap();
    assert!(
        error.contains("notes/Other.md") && error.contains("read-only"),
        "{error}"
    );
    assert!(dir.0.join("workspace/notes/Plan.md").exists());
    assert_eq!(dir.read("workspace/Index.md"), INDEX);
    assert_eq!(rt.state.notes[0].edit.text, INDEX);
    let leftovers = std::fs::read_dir(dir.0.join("workspace"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn a_referrer_changed_outside_keeps_both_its_edits_and_the_outside_ones() {
    let dir = vault("{}");
    let mut rt = open(&dir, false);
    rt.click("Index.md");
    type_text(&mut rt, "Mine. ");
    let mine = rt.state.notes[0].edit.text.clone();
    // Another app rewrites the file before the watcher is heard.
    dir.file("workspace/Index.md", "Theirs [[Plan]].\n");
    expand(&mut rt, "notes");
    rename(&mut rt, "notes/Plan.md", "Road map");
    assert_eq!(dir.read("workspace/Index.md"), "Theirs [[Road map]].\n");
    let note = &rt.state.notes[0];
    assert_eq!(note.edit.text, mine.replace(INDEX, UPDATED));
    assert_eq!(
        note.conflict,
        Some(Conflict::Changed),
        "the choice stays theirs"
    );
}

#[test]
fn history_and_recent_workspaces_follow_a_move() {
    let dir = vault("{}");
    let mut rt = open(&dir, false);
    rt.state.history.folder = Some(dir.support().join("history"));
    expand(&mut rt, "notes");
    rt.click("notes/Plan.md");
    type_text(&mut rt, "More ");
    command(&mut rt, 's');
    let inner = dir.0.join("workspace/notes");
    rt.state.recents.as_ref().unwrap().remember(&inner).unwrap();
    rename(&mut rt, "notes", "ideas");
    assert!(rt.state.recent.contains(&dir.0.join("workspace/ideas")));
    rt.update(crate::history::show);
    settle(&mut rt);
    open_days(&mut rt);
    assert!(
        rt.find("history-version-0").is_some(),
        "versions came along"
    );
}
