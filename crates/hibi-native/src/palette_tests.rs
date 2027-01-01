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
        assert_eq!(name, std::slice::from_ref(&(0..2)), "{path}");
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
    assert_eq!(name, std::slice::from_ref(&(0..3)));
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
    assert_eq!(rt.state.palette.selected, Some(1));
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(rt.state.palette.selected, Some(0), "wraps around");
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
    assert_eq!(rt.state.palette.selected, Some(1));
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
        // Daily notes are off without a workspace that has them, nothing is selected and no
        // update is waiting.
        .filter(|c| c.id != "palette" && c.id != commands::RESTART && c.enabled(false, false))
        .map(|c| c.name)
        .collect();
    assert_eq!(names(&rt), all);

    type_text(&mut rt, "toggle sid");
    assert_eq!(names(&rt), ["Toggle sidebar", "Toggle right sidebar"]);
    assert!(rt.state.sidebar);
    press(&mut rt, Key::Enter, Mods::default());
    assert!(!rt.state.palette.is_open());
    assert!(!rt.state.sidebar);

    // The same command by mouse, with its shortcut listed.
    command(&mut rt, 'k');
    type_text(&mut rt, "sidebar");
    let toggle = commands::all()
        .iter()
        .position(|c| c.id == "toggle-sidebar")
        .unwrap();
    assert_eq!(rt.state.ui.keymap.keycaps(toggle), ["⌘", "/"]);
    rt.click("palette-row-0");
    assert!(rt.state.sidebar);
}

#[test]
fn one_highlight_glides_between_results_and_honors_reduced_motion() {
    // The persistent highlight gliding inside `palette-list`.
    let highlight = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("palette-selection"))
            .expect("a highlighted result")
            .rect
    };
    for reduced in [false, true] {
        let mut rt = samples();
        rt.set_system_reduced_motion(reduced);
        command(&mut rt, 'k');
        rt.settle_all();
        let row = |rt: &Runtime<State>, i: usize| rt.presented(&row_key(i)).unwrap().0;
        let start = highlight(&rt);
        assert_eq!(start, row(&rt, 0));
        let (x, y) = rt.find(&row_key(3)).unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.0);
        rt.frame(0.045);
        let (mid, target) = (highlight(&rt), row(&rt, 3));
        if reduced {
            assert_eq!(mid, target);
        } else {
            assert!(
                start[1] < mid[1] && mid[1] < target[1],
                "{start:?} {mid:?} {target:?}"
            );
        }
        press(&mut rt, Key::Up, Mods::default());
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(highlight(&rt), row(&rt, 2));
    }
}

#[test]
fn a_wiggling_pointer_turns_the_highlight_around_at_once() {
    let mut rt = samples();
    command(&mut rt, 'k');
    rt.settle_all();
    let points = [2, 6].map(|i| rt.find(&row_key(i)).unwrap());
    let rows = [2, 6].map(|i| rt.presented(&row_key(i)).unwrap().0[1]);
    let highlight = |rt: &Runtime<State>| {
        let elements = rt.elements();
        let one = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("palette-selection"));
        one.expect("a highlighted result").rect[1]
    };
    rt.pointer_move(points[0].0, points[0].1);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    // Turn around every few frames, always mid-glide. A CSS transition covers most of the new
    // distance in five frames. Glides stacked on unfinished ones still have over half to go.
    for turn in 0..20 {
        let to = (turn + 1) % 2;
        let (x, y) = points[to];
        let start = (highlight(&rt) - rows[to]).abs();
        rt.pointer_move(x + turn as f32 % 3.0, y);
        for _ in 0..5 {
            rt.frame(1.0 / 120.0);
        }
        let left = (highlight(&rt) - rows[to]).abs();
        assert!(left < start * 0.4, "turn {turn}: {left} of {start} to go");
    }
}

#[test]
fn cmd_shift_e_opens_file_explorer_from_search_and_settings() {
    let mut rt = samples();
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    assert_eq!(rt.state.view, crate::sidebar::View::Search);
    assert!(rt.state.sidebar);

    press(&mut rt, Key::Command(','), Mods::CMD);
    assert!(rt.state.ui.open);

    press(&mut rt, Key::Command('e'), Mods::CMD | Mods::SHIFT);
    assert!(!rt.state.ui.open);
    assert!(rt.state.sidebar);
    assert_eq!(rt.state.view, crate::sidebar::View::Workspace);
}

#[test]
fn lowercase_ui_transforms_chrome_and_menu_radii_are_concentric() {
    let mut rt = samples();
    let kit = crate::ui::kit(rt.state.ui.scheme(true));
    let menu_k = crate::ui::menu_kit(&kit);
    let menu_m = kit.metrics.menu.unwrap();
    let row_m = kit.metrics.popup_row.unwrap();
    assert_eq!(
        menu_k.radius.md,
        // A border is drawn inside the padding, so it adds nothing to the inset.
        row_m.radius + menu_m.padding
    );
    assert_eq!(
        kit.metrics.dialog.unwrap().radius,
        hibi_theme::metrics::RADIUS_POPOVER
    );

    rt.state.ui.prefs.lowercase_ui = true;
    command(&mut rt, 'k');
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("open settings"))
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("navigate"))
    );
    // Quick open keeps file names verbatim while lowercasing UI labels.
    press(&mut rt, Key::Escape, Mods::default());
    rt.settle_all();
    command(&mut rt, 'p');
    // The note used before the one on screen leads, so Return goes back to it.
    assert_eq!(names(&rt), ["Reading list.md", "Field notes.md"]);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("open"))
    );
}
