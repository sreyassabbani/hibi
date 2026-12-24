//! The page title renames as soon as Enter is pressed or anything else is clicked.

use super::*;
use crate::session::Origin;

/// Alpha and Other open in tabs, Alpha in front. Autosave is on, with its delay.
fn two_notes() -> (Dir, Runtime<State>) {
    let dir = fixture();
    dir.file("workspace/Other.md", "# Other\n\nmore text\n");
    let mut rt = open(&dir, true);
    for row in ["Other.md", "Alpha.md"] {
        rt.click(row);
        settle(&mut rt);
    }
    (dir, rt)
}

/// Replaces what the focused title says.
fn retype(rt: &mut Runtime<State>, title: &str, name: &str) {
    rt.click(title);
    rt.frame(DT);
    command(rt, 'a');
    type_text(rt, name);
}

fn press_at(rt: &mut Runtime<State>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn label_of(rt: &Runtime<State>, row: &str) -> Vec<String> {
    let elements = rt.elements();
    let [left, top, width, height] = elements
        .iter()
        .find(|el| el.key.as_deref() == Some(row))
        .unwrap_or_else(|| panic!("no {row}"))
        .rect;
    elements
        .iter()
        .filter(|el| {
            let [x, y, ..] = el.rect;
            x >= left && y >= top && x < left + width && y < top + height
        })
        .filter_map(|el| el.text.clone())
        .collect()
}

/// Alpha is `Renamed.md` on disk, in its tab, in the sidebar and in its title.
fn assert_renamed(dir: &Dir, rt: &Runtime<State>, how: &str) {
    assert!(dir.0.join("workspace/Renamed.md").is_file(), "{how}");
    assert!(!dir.0.join("workspace/Alpha.md").exists(), "{how}");
    let note = &rt.state.notes[1];
    assert_eq!(
        (note.title.as_str(), &*note.title_edit.text),
        ("Renamed.md", "Renamed"),
        "{how}"
    );
    assert!(
        label_of(rt, "t-note-1")
            .iter()
            .any(|t| t.contains("Renamed")),
        "{how}"
    );
    assert!(
        label_of(rt, "Renamed.md")
            .iter()
            .any(|t| t.contains("Renamed")),
        "{how}"
    );
    assert!(rt.find("Alpha.md").is_none(), "{how}");
    assert_eq!(rt.state.error, None, "{how}");
}

#[test]
fn clicking_the_body_renames_saves_and_places_the_caret() {
    let (dir, mut rt) = two_notes();
    type_text(&mut rt, "mine ");
    let text = rt.state.notes[1].edit.text.clone();
    assert_eq!(
        dir.read("workspace/Alpha.md"),
        "# Alpha\n",
        "autosave is waiting"
    );
    retype(&mut rt, "note-title", "Renamed");
    assert!(
        dir.0.join("workspace/Alpha.md").is_file(),
        "not while typing"
    );

    let at = text.find("pha").unwrap();
    let [x, y, _, h] = rt.text_line("note-editor", at).unwrap().rect;
    let [left, ..] = rt.text_line("note-editor", 0).unwrap().rect;
    press_at(&mut rt, (left.max(x) + 40.0, y + h / 2.0));
    assert_renamed(&dir, &rt, "body");
    assert_eq!(dir.read("workspace/Renamed.md"), text);
    let note = &rt.state.notes[1];
    assert!(note.edit.focused && !note.changed());
    assert!(
        note.edit.focus > 0 && note.edit.focus < text.len(),
        "{}",
        note.edit.focus
    );
    assert_eq!(note.edit.anchor, note.edit.focus);
}

#[test]
fn enter_and_clicks_elsewhere_rename_at_once() {
    type Target = fn(&Runtime<State>) -> (f32, f32);
    let targets: [(&str, Target); 7] = [
        ("title bar", |_| (900.0, 2.0)),
        ("empty sidebar", |_| (100.0, 600.0)),
        ("status bar", |_| (600.0, 712.0)),
        ("below the text", |_| (600.0, 500.0)),
        ("toolbar button", |rt| rt.find("format-bold").unwrap()),
        ("another tab", |rt| rt.find("t-note-0").unwrap()),
        ("sidebar button", |rt| rt.find("view-outline").unwrap()),
    ];
    for (how, target) in targets {
        let (dir, mut rt) = two_notes();
        type_text(&mut rt, "mine ");
        let text = rt.state.notes[1].edit.text.clone();
        retype(&mut rt, "note-title", "Renamed");
        let at = target(&rt);
        press_at(&mut rt, at);
        assert!(dir.0.join("workspace/Renamed.md").is_file(), "{how}");
        assert_eq!(rt.state.notes[1].title, "Renamed.md", "{how}");
        if how == "sidebar button" {
            continue;
        }
        assert_renamed(&dir, &rt, how);
        if how != "toolbar button" {
            assert_eq!(dir.read("workspace/Renamed.md"), text, "{how}");
        }
    }

    let (dir, mut rt) = two_notes();
    type_text(&mut rt, "mine ");
    let text = rt.state.notes[1].edit.text.clone();
    retype(&mut rt, "note-title", "Renamed");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    rt.frame(DT);
    assert_renamed(&dir, &rt, "Enter");
    assert_eq!(dir.read("workspace/Renamed.md"), text);
    assert!(
        rt.state.notes[1].edit.focused,
        "Enter goes back to the text"
    );
}

#[test]
fn switching_tabs_by_shortcut_renames_the_note_that_was_typed_in() {
    let shortcuts: [(&str, Key, Mods); 2] = [
        ("previous tab", Key::Left, Mods::CMD | Mods::ALT),
        ("close tab", Key::Command('w'), Mods::CMD),
    ];
    for (how, key, mods) in shortcuts {
        let (dir, mut rt) = two_notes();
        retype(&mut rt, "note-title", "Renamed");
        rt.key(KeyEvent { key, mods });
        rt.frame(DT);
        assert_eq!(rt.state.active, Some(Tab::Note(0)), "{how}");
        assert!(dir.0.join("workspace/Renamed.md").is_file(), "{how}");
        assert_eq!(rt.state.notes[1].title, "Renamed.md", "{how}");
        assert_eq!(rt.state.notes[0].title, "Other.md", "{how}");
        assert_eq!(rt.state.notes[0].title_edit.text, "Other", "{how}");
        assert!(dir.0.join("workspace/Other.md").is_file(), "{how}");
    }
}

#[test]
fn leaving_for_settings_or_the_palette_renames_too() {
    for key in [',', 'p'] {
        let (dir, mut rt) = two_notes();
        retype(&mut rt, "note-title", "Renamed");
        command(&mut rt, key);
        assert!(dir.0.join("workspace/Renamed.md").is_file(), "cmd-{key}");
        assert_eq!(rt.state.ui.open, key == ',', "cmd-{key}");
    }
}

#[test]
fn escape_cancels_the_rename() {
    let (dir, mut rt) = two_notes();
    retype(&mut rt, "note-title", "Renamed");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    rt.frame(DT);
    press_at(&mut rt, (600.0, 500.0));
    assert!(dir.0.join("workspace/Alpha.md").is_file());
    assert!(!dir.0.join("workspace/Renamed.md").exists());
    assert_eq!(rt.state.notes[1].title_edit.text, "Alpha");
}

#[test]
fn a_taken_or_invalid_name_says_why_and_restores_the_title() {
    for (name, why) in [("Other", "at that location"), ("a/b", "slashes")] {
        for tab in [false, true] {
            let (dir, mut rt) = two_notes();
            retype(&mut rt, "note-title", name);
            let at = if tab {
                rt.find("t-note-0").unwrap()
            } else {
                (600.0, 500.0)
            };
            press_at(&mut rt, at);
            let error = rt.state.error.clone().unwrap_or_default();
            assert!(error.contains(why), "{name}, tab {tab}: {error:?}");
            assert_eq!(rt.state.notes[1].title_edit.text, "Alpha", "{name}");
            assert_eq!(rt.state.notes[1].title, "Alpha.md", "{name}");
            assert_eq!(dir.read("workspace/Other.md"), "# Other\n\nmore text\n");
            assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
        }
    }
}

#[test]
fn renaming_from_the_title_updates_links() {
    let dir = fixture();
    dir.file("workspace/.obsidian/app.json", "{}");
    dir.file("workspace/Index.md", "See [[Alpha]].\n");
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    retype(&mut rt, "note-title", "Renamed");
    press_at(&mut rt, (600.0, 500.0));
    assert_eq!(dir.read("workspace/Index.md"), "See [[Renamed]].\n");
}

#[test]
fn naming_a_draft_creates_its_file_in_the_workspace() {
    for enter in [true, false] {
        let dir = fixture();
        let mut rt = open(&dir, false);
        command(&mut rt, 'n');
        type_text(&mut rt, "draft text");
        retype(&mut rt, "note-title", "Fresh");
        assert!(!dir.0.join("workspace/Fresh.md").exists());
        if enter {
            rt.key(KeyEvent {
                key: Key::Enter,
                mods: Mods::NONE,
            });
            rt.frame(DT);
        } else {
            let [x, y, _, h] = rt.text_line("note-editor", 0).unwrap().rect;
            press_at(&mut rt, (x + 20.0, y + h / 2.0));
        }
        assert_eq!(
            dir.read("workspace/Fresh.md"),
            "draft text",
            "enter {enter}"
        );
        let note = &rt.state.notes[0];
        assert!(matches!(&note.origin, Origin::File(p) if p == &dir.0.join("workspace/Fresh.md")));
        // Enter also opens a line to type on, which autosave, off here, hasn't written.
        let body = if enter { "\ndraft text" } else { "draft text" };
        assert_eq!(note.edit.text, body);
        assert!(note.changed() == enter && note.edit.focused);
        assert!(
            label_of(&rt, "t-note-0")
                .iter()
                .any(|t| t.contains("Fresh"))
        );
        assert!(rt.find("Fresh.md").is_some(), "the sidebar lists it");
        assert_eq!(
            rt.state.workspace.as_ref().unwrap().tree.selected().next(),
            Some("Fresh.md")
        );
        assert!(rt.file_dialog().is_none());
        assert_eq!(rt.state.error, None);
    }
}

#[test]
fn naming_a_draft_never_replaces_a_file() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    command(&mut rt, 'n');
    type_text(&mut rt, "draft text");
    retype(&mut rt, "note-title", "Alpha");
    press_at(&mut rt, (600.0, 500.0));
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    let error = rt.state.error.clone().unwrap_or_default();
    assert!(error.contains("exists"), "{error:?}");
    let note = &rt.state.notes[0];
    assert!(matches!(note.origin, Origin::Draft));
    assert_eq!(note.title_edit.text, "untitled");
}

#[test]
fn naming_a_draft_without_a_workspace_opens_no_dialog() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    retype(&mut rt, "note-title", "Loose");
    press_at(&mut rt, (600.0, 500.0));
    assert_eq!(rt.state.notes[0].title, "Loose.md");
    assert!(matches!(rt.state.notes[0].origin, Origin::Draft));
    assert!(rt.file_dialog().is_none());
}

#[test]
fn either_title_of_a_split_takes_the_keyboard_and_renames() {
    let (dir, mut rt) = two_notes();
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(0), tx));
    settle(&mut rt);
    // Other is in front, on the right. Alpha's title is on the side not in use.
    retype(&mut rt, "note-title", "Renamed");
    assert_eq!(rt.state.notes[1].title_edit.text, "Renamed");
    let [x, y, _, h] = rt.text_line("note-editor-right", 0).unwrap().rect;
    press_at(&mut rt, (x + 20.0, y + h / 2.0));
    assert!(dir.0.join("workspace/Renamed.md").is_file());
    assert!(rt.state.notes[0].edit.focused);

    retype(&mut rt, "note-title-right", "Second");
    press_at(&mut rt, (600.0, 500.0));
    assert!(dir.0.join("workspace/Second.md").is_file());
    assert_eq!(dir.read("workspace/Second.md"), "# Other\n\nmore text\n");
}

#[test]
fn one_note_on_both_sides_of_a_split_has_two_working_titles() {
    let (dir, mut rt) = two_notes();
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(1), tx));
    settle(&mut rt);
    retype(&mut rt, "note-title", "Renamed");
    assert_eq!(rt.state.notes[1].title_edit.text, "Renamed");
    let at = rt.find("note-title-right").unwrap();
    press_at(&mut rt, at);
    assert!(
        dir.0.join("workspace/Renamed.md").is_file(),
        "leaving one title"
    );
    command(&mut rt, 'a');
    type_text(&mut rt, "Second");
    assert_eq!(rt.state.notes[1].title_edit.text, "Second");
    press_at(&mut rt, (600.0, 500.0));
    assert!(
        dir.0.join("workspace/Second.md").is_file(),
        "and then the other"
    );
}

#[test]
fn saving_applies_a_title_still_being_typed() {
    let (dir, mut rt) = two_notes();
    retype(&mut rt, "note-title", "Renamed");
    command(&mut rt, 's');
    settle(&mut rt);
    assert_renamed(&dir, &rt, "save");
}

#[test]
fn quitting_applies_a_title_still_being_typed() {
    let (dir, mut rt) = two_notes();
    retype(&mut rt, "note-title", "Renamed");
    rt.frame(DT);
    rt.update(|s: &mut State, tx| s.commit_typed_title(tx));
    settle(&mut rt);
    assert_renamed(&dir, &rt, "quit");
}

#[test]
fn enter_starts_a_line_at_the_top_of_the_body() {
    let cases = [
        ("# Alpha\n\nmore\n", "new\n# Alpha\n\nmore\n"),
        ("\nbelow\n", "new\nbelow\n"),
        ("", "new"),
        ("a\r\nb\r\n", "new\r\na\r\nb\r\n"),
        ("---\na: 1\n---\n\nbody\n", "---\na: 1\n---\n\nnew\nbody\n"),
        ("---\na: 1\n---\nbody\n", "---\na: 1\n---\nnew\nbody\n"),
        ("---\na: 1\n---\n", "---\na: 1\n---\nnew"),
    ];
    for (before, after) in cases {
        let dir = fixture();
        dir.file("workspace/Alpha.md", before);
        let mut rt = open(&dir, false);
        rt.click("Alpha.md");
        settle(&mut rt);
        // The caret starts at the end.
        rt.update(|s: &mut State, _| {
            let end = s.notes[0].edit.text.len();
            s.notes[0].edit.set_caret(end);
        });
        rt.click("note-title");
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::NONE,
        });
        rt.frame(DT);
        type_text(&mut rt, "new");
        assert_eq!(rt.state.notes[0].edit.text, after, "{before:?}");
    }
}
