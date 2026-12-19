use rune::{Env, Ime, KeyEvent, Mods, Runtime};

use super::*;
use crate::app;

const DT: f64 = 1.0 / 60.0;

fn samples() -> Runtime<State> {
    let mut rt =
        app(State::load(None).unwrap()).headless_runtime((1050.0, 720.0), Env::new(false, 2.0));
    rt.frame(0.0);
    rt.click("samples");
    rt
}

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(DT);
}

fn command(rt: &mut Runtime<State>, key: char) {
    press(rt, Key::Command(key), Mods::CMD);
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    rt.ime(Ime::Commit(text.into()));
    rt.frame(DT);
}

/// The names shown in the rows, best first.
fn names(rt: &Runtime<State>) -> Vec<String> {
    let elements = rt.elements();
    (0..)
        .map_while(|i| {
            let key = format!("palette-name-{i}");
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key.as_str()))
                .map(|e| e.text.clone().unwrap())
        })
        .collect()
}

/// Starts over with a fresh palette, as a person would by closing it and opening it again.
fn search(rt: &mut Runtime<State>, query: &str) {
    press(rt, Key::Escape, Mods::default());
    command(rt, 'p');
    type_text(rt, query);
}

#[test]
fn quick_open_ranks_rows_and_marks_the_matched_characters() {
    let mut rt = samples();
    for _ in 0..3 {
        command(&mut rt, 'n');
    }
    command(&mut rt, 'p');
    assert_eq!(rt.state.palette.mode(), Some(Mode::QuickOpen));
    assert!(rt.find("palette-query").is_some());

    type_text(&mut rt, "un");
    assert_eq!(
        names(&rt),
        ["untitled.md", "untitled 2.md", "untitled 3.md"]
    );
    for (path, m) in rt.state.palette.rows() {
        let (name, dir) = highlights(path, m);
        assert_eq!(name, [0..2], "{path}");
        assert!(dir.is_empty());
    }

    // Matches across words mark only those characters.
    search(&mut rt, "read li");
    assert_eq!(names(&rt), ["Reading list.md"]);
    let (path, m) = rt.state.palette.rows().next().unwrap();
    let marks: Vec<_> = highlights(path, m)
        .0
        .into_iter()
        .map(|r| &path[r])
        .collect();
    assert_eq!(marks, ["Read", "li"]);

    search(&mut rt, "zzz");
    assert!(names(&rt).is_empty());
    assert!(rt.find("palette-empty").is_some());
}

#[test]
fn directories_are_shown_and_marked_separately() {
    let m =
        hibi_semantics::fuzzy::fuzzy_match("wk mee", &Target::new("work/2026/meeting.md")).unwrap();
    let (name, dir) = highlights("work/2026/meeting.md", &m);
    assert_eq!(name, [0..3]);
    assert_eq!(dir, [0..1, 3..4]);
    assert_eq!(split_path("/readme.md"), ("", "readme.md"));
}

#[test]
fn arrows_enter_and_mouse_open_a_note_in_a_tab_and_focus_the_editor() {
    let mut rt = samples();
    // Close the Reading list tab so choosing it has to reopen it.
    rt.click("t-note-1");
    command(&mut rt, 'w');
    assert_eq!(rt.state.tabs, [Tab::Note(0)]);

    command(&mut rt, 'p');
    type_text(&mut rt, "e");
    // The open note ranks first. Down moves to the closed one and Enter opens it.
    assert_eq!(names(&rt), ["Field notes.md", "Reading list.md"]);
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(rt.state.palette.selected, 1);
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(rt.state.palette.selected, 0, "wraps around");
    press(&mut rt, Key::Up, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    assert!(!rt.state.palette.is_open());
    assert_eq!(rt.state.tabs, [Tab::Note(0), Tab::Note(1)]);
    assert_eq!(rt.state.active, Some(Tab::Note(1)));
    type_text(&mut rt, "§");
    assert!(rt.state.notes[1].edit.text.contains('§'));
    assert!(!rt.state.notes[0].edit.text.contains('§'));

    // Hover moves the selection and a click opens the row.
    command(&mut rt, 'p');
    rt.frame(DT);
    let (x, y) = rt.find("palette-row-1").unwrap();
    rt.pointer_move(x, y);
    rt.frame(DT);
    assert_eq!(rt.state.palette.selected, 1);
    rt.click("palette-row-0");
    assert!(!rt.state.palette.is_open());
    assert_eq!(rt.state.active_note(), Some(0));
    type_text(&mut rt, "¶");
    assert!(rt.state.notes[0].edit.text.contains('¶'));
}

#[test]
fn escape_closes_and_returns_focus_to_the_editor() {
    let mut rt = samples();
    command(&mut rt, 'p');
    type_text(&mut rt, "read");
    assert_eq!(rt.state.palette.query.text, "read");
    press(&mut rt, Key::Escape, Mods::default());
    assert!(!rt.state.palette.is_open());
    assert!(rt.find("palette-query").is_none());
    assert_eq!(rt.state.active_note(), Some(0));
    let before = rt.state.notes[0].edit.text.clone();
    type_text(&mut rt, "z");
    assert_ne!(rt.state.notes[0].edit.text, before);
    assert_eq!(
        rt.state.palette.query.text, "read",
        "typing no longer reaches the palette"
    );
}

#[test]
fn palette_is_modal_and_its_shortcut_toggles_it() {
    let mut rt = samples();
    command(&mut rt, 'k');
    assert_eq!(rt.state.palette.mode(), Some(Mode::Commands));
    command(&mut rt, 't');
    assert_eq!(
        rt.state.tabs.len(),
        2,
        "no new tab opens beneath the palette"
    );
    command(&mut rt, 'k');
    assert!(!rt.state.palette.is_open());
    command(&mut rt, 't');
    assert_eq!(rt.state.tabs.len(), 3);
}

#[test]
fn command_palette_filters_and_runs_toggle_sidebar() {
    let mut rt = samples();
    command(&mut rt, 'k');
    let all: Vec<_> = commands::all()
        .iter()
        .filter(|c| c.id != "command-palette")
        .map(|c| c.label)
        .collect();
    assert_eq!(names(&rt), all);

    type_text(&mut rt, "toggle sid");
    assert_eq!(names(&rt), ["Toggle Sidebar"]);
    assert!(rt.state.sidebar);
    press(&mut rt, Key::Enter, Mods::default());
    assert!(!rt.state.palette.is_open());
    assert!(!rt.state.sidebar);

    // The same command by mouse, with its shortcut listed.
    command(&mut rt, 'k');
    type_text(&mut rt, "sidebar");
    let toggle = commands::all()
        .iter()
        .find(|c| c.id == "toggle-sidebar")
        .unwrap();
    assert_eq!(key_caps(toggle.key), ["⌘", "/"]);
    rt.click("palette-row-0");
    assert!(rt.state.sidebar);
}
