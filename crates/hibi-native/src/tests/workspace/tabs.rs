//! Selecting several tabs or notes, and bringing a workspace's tabs back.

use super::*;
use crate::panes::View;
use rune::PhysicalInput;

/// A workspace with four notes, each open in a tab, with `Alpha.md` shown.
fn four(dir: &Dir) -> Runtime<State> {
    for name in ["Bravo", "Charlie", "Delta"] {
        dir.file(&format!("workspace/{name}.md"), name);
    }
    let mut rt = open(dir, false);
    for name in ["Alpha.md", "Bravo.md", "Charlie.md", "Delta.md"] {
        rt.click(name);
        settle(&mut rt);
    }
    plain(&mut rt, "note-0");
    rt
}

fn click_with(rt: &mut Runtime<State>, key: &str, mods: Mods) {
    settle(rt);
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.click(key);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    settle(rt);
}

fn tab(rt: &mut Runtime<State>, key: &str, mods: Mods) {
    click_with(rt, &format!("t-{key}"), mods);
}

fn plain(rt: &mut Runtime<State>, key: &str) {
    tab(rt, key, Mods::NONE);
}

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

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

fn titles(rt: &Runtime<State>, tabs: &[Tab]) -> Vec<String> {
    tabs.iter()
        .map(|&tab| rt.state.tab_title(tab).0.replace(".md", ""))
        .collect()
}

fn strip(rt: &Runtime<State>) -> Vec<String> {
    titles(rt, &rt.state.tabs)
}

fn picked(rt: &Runtime<State>) -> Vec<String> {
    titles(rt, &rt.state.picked_tabs())
}

fn shown(rt: &Runtime<State>) -> String {
    titles(rt, &[rt.state.active.unwrap()]).remove(0)
}

fn reopen(rt: &mut Runtime<State>) {
    press(rt, Key::Command('t'), Mods::CMD | Mods::SHIFT);
}

#[test]
fn command_and_shift_clicks_select_tabs_and_close_together() {
    let dir = fixture();
    let mut rt = four(&dir);
    tab(&mut rt, "note-2", Mods::SHIFT);
    assert_eq!(picked(&rt), ["Alpha", "Bravo", "Charlie"]);
    assert_eq!(shown(&rt), "Alpha", "selecting shows nothing else");
    tab(&mut rt, "note-1", Mods::CMD);
    assert_eq!(picked(&rt), ["Alpha", "Charlie"]);
    tab(&mut rt, "note-3", Mods::CMD);
    assert_eq!(picked(&rt), ["Alpha", "Charlie", "Delta"]);

    command(&mut rt, 'w');
    settle(&mut rt);
    assert_eq!(strip(&rt), ["Bravo"]);
    assert_eq!(shown(&rt), "Bravo");
    // They come back where they were, with the one that was on screen.
    reopen(&mut rt);
    assert_eq!(strip(&rt), ["Alpha", "Bravo", "Charlie", "Delta"]);
    assert_eq!(shown(&rt), "Alpha");
}

#[test]
fn a_plain_click_escape_and_typing_drop_the_selection() {
    let dir = fixture();
    let mut rt = four(&dir);
    tab(&mut rt, "note-2", Mods::CMD);
    plain(&mut rt, "note-1");
    assert!(picked(&rt).is_empty());
    assert_eq!(shown(&rt), "Bravo");

    tab(&mut rt, "note-2", Mods::CMD);
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(picked(&rt).is_empty());

    // The keyboard stays with the note, so typing is typing and ends the selection.
    tab(&mut rt, "note-2", Mods::CMD);
    type_text(&mut rt, "x");
    assert!(rt.state.notes[1].edit.text.contains('x'));
    assert!(picked(&rt).is_empty());
    command(&mut rt, 'w');
    assert_eq!(strip(&rt), ["Alpha", "Charlie", "Delta"]);
}

#[test]
fn command_click_on_the_shown_tab_takes_it_out_and_shows_its_neighbor() {
    let dir = fixture();
    let mut rt = four(&dir);
    tab(&mut rt, "note-0", Mods::CMD);
    assert!(picked(&rt).is_empty(), "nothing to take it out of");
    tab(&mut rt, "note-1", Mods::CMD);
    tab(&mut rt, "note-2", Mods::CMD);
    tab(&mut rt, "note-0", Mods::CMD);
    assert_eq!(shown(&rt), "Bravo");
    assert_eq!(picked(&rt), ["Bravo", "Charlie"]);
}

#[test]
fn the_keyboard_extends_the_selection() {
    let dir = fixture();
    let mut rt = four(&dir);
    let chord = Mods::CMD | Mods::ALT | Mods::SHIFT;
    press(&mut rt, Key::Right, chord);
    press(&mut rt, Key::Right, chord);
    assert_eq!(picked(&rt), ["Alpha", "Bravo", "Charlie"]);
    press(&mut rt, Key::Left, chord);
    assert_eq!(picked(&rt), ["Alpha", "Bravo"]);
}

#[test]
fn a_selection_has_one_menu() {
    let dir = fixture();
    let mut rt = four(&dir);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    tab(&mut rt, "note-2", Mods::CMD);
    right_click(&mut rt, "t-note-2");
    choose(&mut rt, "copy-absolute-path");
    let copied = clipboard.text().map(|text| text.to_string()).unwrap();
    let root = dir.0.join("workspace");
    assert_eq!(
        copied,
        format!(
            "{}\n{}",
            root.join("Alpha.md").display(),
            root.join("Charlie.md").display()
        )
    );
    right_click(&mut rt, "t-note-2");
    choose(&mut rt, "split-pair");
    let split = rt.state.panes.split.expect("side by side");
    assert_eq!(titles(&rt, &split.tabs), ["Alpha", "Charlie"]);

    // A tab outside the selection gets its own menu and drops the selection.
    tab(&mut rt, "note-1", Mods::CMD);
    right_click(&mut rt, "t-note-3");
    assert!(picked(&rt).is_empty());
    choose(&mut rt, "close");
    assert!(!strip(&rt).contains(&"Delta".to_owned()));
}

#[test]
fn dragging_a_selected_tab_brings_the_selection() {
    let dir = fixture();
    let mut rt = four(&dir);
    tab(&mut rt, "note-2", Mods::CMD);
    settle(&mut rt);
    let (x, y) = rt.find("t-note-0").unwrap();
    let (end, _) = rt.find("t-note-3").unwrap();
    rt.pointer_down(x, y);
    for step in 1..=8 {
        rt.pointer_move(x + (end + 30.0 - x) * step as f32 / 8.0, y);
        rt.frame(DT);
    }
    rt.pointer_up(end + 30.0, y);
    settle(&mut rt);
    assert_eq!(strip(&rt), ["Bravo", "Delta", "Alpha", "Charlie"]);
}

#[test]
fn session_notes_take_the_same_clicks() {
    let mut rt = samples();
    click_with(&mut rt, "file-1", Mods::CMD);
    assert_eq!(rt.state.picked_notes(), [0, 1]);
    assert_eq!(rt.state.active_note(), Some(0), "selecting opens nothing");
    right_click(&mut rt, "file-0");
    choose(&mut rt, "open");
    assert_eq!(rt.state.tabs, [Tab::Note(0), Tab::Note(1)]);
    assert!(rt.state.picked_notes().is_empty());
}

/// Opens `dir`'s workspace in a new app that keeps its tabs, as after a relaunch.
fn launch(dir: &Dir) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.use_recents(Recents::new(&dir.support()));
    state.use_open_tabs(dir.support().join("tabs"));
    state.open_workspace(&dir.0.join("workspace")).unwrap();
    runtime(state)
}

fn quit(mut rt: Runtime<State>) {
    assert_eq!(rt.request_close(), CloseResponse::Close);
}

#[test]
fn a_workspace_comes_back_with_its_tabs() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    dir.file("workspace/Charlie.md", "charlie");
    let mut rt = launch(&dir);
    for name in ["Alpha.md", "Bravo.md", "Charlie.md", "image.png"] {
        rt.click(name);
        settle(&mut rt);
    }
    rt.click("notes");
    command(&mut rt, 't');
    plain(&mut rt, "note-1");
    rt.update(|s: &mut State, tx| {
        s.split_right(Tab::Note(2), tx);
        s.show_view(View::Source, tx);
    });
    settle(&mut rt);
    quit(rt);
    // Nothing is written into the workspace for this.
    assert!(!dir.0.join("workspace/.hibi").exists());

    let rt = launch(&dir);
    assert_eq!(strip(&rt), ["Alpha", "Bravo", "Charlie", "image.png"]);
    assert_eq!(shown(&rt), "Charlie");
    let split = rt.state.panes.split.expect("the split");
    assert_eq!(titles(&rt, &split.tabs), ["Bravo", "Charlie"]);
    assert_eq!(rt.state.view_mode(), View::Source);
    assert!(rt.state.expanded_folders().contains(&"notes".to_owned()));
}

#[test]
fn tabs_are_saved_as_they_change_and_missing_files_are_left_out() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    dir.file("workspace/Charlie.md", "charlie");
    let mut rt = launch(&dir);
    for name in ["Alpha.md", "Bravo.md", "Charlie.md"] {
        rt.click(name);
        settle(&mut rt);
    }
    // No quit, as after a crash.
    rt.state.open_tabs.writer.flush();
    drop(rt);
    std::fs::remove_file(dir.0.join("workspace/Bravo.md")).unwrap();
    let mut rt = launch(&dir);
    assert_eq!(strip(&rt), ["Alpha", "Charlie"]);
    assert_eq!(shown(&rt), "Charlie");
    // The note shown has the keyboard without a click.
    settle(&mut rt);
    type_text(&mut rt, "typed ");
    let note = rt.state.active_note().unwrap();
    assert!(rt.state.notes[note].edit.text.contains("typed "));
}

#[test]
fn switching_workspaces_swaps_tabs_and_keeps_unsaved_text_in_front() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    dir.file("other/One.md", "# One\n");
    let (first, other) = (dir.0.join("workspace"), dir.0.join("other"));
    let mut rt = launch(&dir);
    let switch = |rt: &mut Runtime<State>, to: &std::path::Path| {
        let to = to.to_owned();
        rt.update(move |s: &mut State, tx| s.switch_workspace(&to, tx));
        settle(rt);
    };
    rt.state.ui.prefs.autosave.enabled = false;
    rt.click("Alpha.md");
    settle(&mut rt);
    rt.click("Bravo.md");
    settle(&mut rt);
    rt.click("note-editor");
    type_text(&mut rt, "unsaved ");

    switch(&mut rt, &other);
    assert_eq!(strip(&rt), ["Bravo"], "autosave is off, so it stays");
    rt.click("One.md");
    settle(&mut rt);

    switch(&mut rt, &first);
    assert_eq!(strip(&rt), ["Bravo", "Alpha"]);
    assert_eq!(shown(&rt), "Bravo");
    assert!(rt.state.notes[1].edit.text.contains("unsaved "));

    switch(&mut rt, &other);
    assert_eq!(strip(&rt), ["Bravo", "One"]);
}

#[test]
fn a_damaged_tabs_file_is_ignored() {
    let dir = fixture();
    let mut rt = launch(&dir);
    rt.click("Alpha.md");
    settle(&mut rt);
    quit(rt);
    for entry in std::fs::read_dir(dir.support().join("tabs")).unwrap() {
        std::fs::write(entry.unwrap().path(), "{\"version\":1,\"tabs\":7,").unwrap();
    }
    let rt = launch(&dir);
    assert!(rt.state.tabs.is_empty() && rt.state.error.is_none());
}

#[test]
fn a_selected_tab_has_its_own_fill_through_hover_with_a_matching_close_button() {
    let dir = fixture();
    let mut rt = four(&dir);
    tab(&mut rt, "note-2", Mods::CMD);
    let want = crate::ui::picked_tab(&rt.state.ui.scheme(true).colors);
    let bytes = |c: Color| [c.r, c.g, c.b, c.a].map(|v| (v * 255.0).round() as u8);
    let fill = |rt: &Runtime<State>, path: &str| {
        let elements = rt.elements();
        let found = elements.iter().find(|e| e.path.ends_with(path));
        found
            .unwrap_or_else(|| panic!("{path}"))
            .effective_fill
            .map(bytes)
    };
    let check = |rt: &Runtime<State>| {
        for path in [
            "t-note-2",
            "t-note-2/pill/status/ground-base",
            "t-note-2/pill/status/ground-hover",
        ] {
            assert_eq!(fill(rt, path), Some(bytes(want)), "{path}");
        }
    };
    check(&rt);
    let (x, y) = rt.find("t-note-2").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    check(&rt);
    assert_ne!(fill(&rt, "t-note-1"), Some(bytes(want)));

    // An unsaved tab shows its dot at rest, on its own colour.
    rt.click("note-editor");
    type_text(&mut rt, "x");
    plain(&mut rt, "note-1");
    tab(&mut rt, "note-0", Mods::CMD);
    rt.pointer_move(500.0, 500.0);
    settle(&mut rt);
    assert_eq!(fill(&rt, "t-note-0/pill/status"), Some(bytes(want)));
}
