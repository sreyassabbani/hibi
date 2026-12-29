//! Selecting several tabs or notes, and bringing a workspace's tabs back.

use super::*;
use crate::panes::View;
use rune::PhysicalInput;

/// A workspace with four notes, each open in a tab, with `Alpha.md` shown.
pub(super) fn four(dir: &Dir) -> Runtime<State> {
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

pub(super) fn tab(rt: &mut Runtime<State>, key: &str, mods: Mods) {
    click_with(rt, &format!("t-{key}"), mods);
}

pub(super) fn plain(rt: &mut Runtime<State>, key: &str) {
    tab(rt, key, Mods::NONE);
}

pub(super) fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

pub(super) fn right_click(rt: &mut Runtime<State>, key: &str) {
    settle(rt);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

pub(super) fn choose(rt: &mut Runtime<State>, item: &str) {
    rt.click(&format!("menu-{item}"));
    settle(rt);
}

fn titles(rt: &Runtime<State>, tabs: &[Tab]) -> Vec<String> {
    tabs.iter()
        .map(|&tab| rt.state.tab_title(tab).0.replace(".md", ""))
        .collect()
}

pub(super) fn strip(rt: &Runtime<State>) -> Vec<String> {
    titles(rt, &rt.state.tabs)
}

fn picked(rt: &Runtime<State>) -> Vec<String> {
    titles(rt, &rt.state.picked_tabs())
}

pub(super) fn shown(rt: &Runtime<State>) -> String {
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

    // A tab outside the selection gets its own menu, and the selection stays.
    tab(&mut rt, "note-1", Mods::CMD);
    let before = picked(&rt);
    right_click(&mut rt, "t-note-3");
    assert_eq!(picked(&rt), before);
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
pub(super) fn launch(dir: &Dir) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.use_recents(Recents::new(&dir.support()));
    state.use_open_tabs(dir.support().join("tabs"));
    state.open_workspace(&dir.0.join("workspace")).unwrap();
    runtime(state)
}

pub(super) fn quit(mut rt: Runtime<State>) {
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
        assert_eq!(fill(rt, "t-note-2/tab-picked"), Some(bytes(want)));
        assert_eq!(fill(rt, "t-note-2/pill/status"), None);
    };
    check(&rt);
    let (x, y) = rt.find("t-note-2").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    check(&rt);
    assert!(rt.find("t-note-1/tab-picked").is_none());

    // An unsaved tab shows its dot at rest, on its own colour.
    rt.click("note-editor");
    type_text(&mut rt, "x");
    plain(&mut rt, "note-1");
    tab(&mut rt, "note-0", Mods::CMD);
    rt.pointer_move(500.0, 500.0);
    settle(&mut rt);
    assert_eq!(fill(&rt, "t-note-0/pill/status"), None);
    assert!(rt.find("t-note-0/pill/status/status-mark").is_some());
}

#[test]
fn pinned_tabs_stay_through_closing_and_relaunch() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    dir.file("workspace/Charlie.md", "charlie");
    let mut rt = launch(&dir);
    for name in ["Alpha.md", "Bravo.md", "Charlie.md"] {
        rt.click(name);
        settle(&mut rt);
    }
    right_click(&mut rt, "t-note-2");
    choose(&mut rt, "pin");
    assert_eq!(strip(&rt), ["Charlie", "Alpha", "Bravo"], "pinned lead");

    // ⌘W on a pinned tab goes on to one that can close.
    plain(&mut rt, "note-2");
    command(&mut rt, 'w');
    settle(&mut rt);
    assert_eq!(strip(&rt), ["Charlie", "Alpha", "Bravo"]);
    assert_ne!(shown(&rt), "Charlie");
    right_click(&mut rt, "t-note-0");
    choose(&mut rt, "close-others");
    assert_eq!(strip(&rt), ["Charlie", "Alpha"]);

    quit(rt);
    let mut rt = launch(&dir);
    assert_eq!(strip(&rt), ["Charlie", "Alpha"]);
    assert!(rt.state.is_pinned(rt.state.tabs[0]));
    let charlie = rt.state.tabs[0].key();
    right_click(&mut rt, &format!("t-{charlie}"));
    choose(&mut rt, "pin");
    assert!(!rt.state.is_pinned(rt.state.tabs[0]));
}

#[test]
fn each_note_keeps_its_caret_and_scroll_across_tabs_and_launches() {
    let dir = fixture();
    let lines: String = (0..200).map(|i| format!("line {i}\n\n")).collect();
    dir.file("workspace/Long.md", &lines);
    let mut rt = launch(&dir);
    rt.click("Long.md");
    settle(&mut rt);
    let caret = lines.find("line 120").unwrap();
    rt.update(move |s: &mut State, tx| {
        s.notes[0].edit.set_caret(caret);
        let pane = s.pane().scroller();
        tx.scroll_to_instant(pane, 0.0, 900.0);
    });
    settle(&mut rt);
    let at = rt.state.scrolled_to();
    assert!(at > 500.0, "{at}");

    rt.click("Alpha.md");
    settle(&mut rt);
    assert_eq!(rt.state.scrolled_to(), 0.0, "a new note starts at its top");
    plain(&mut rt, "note-0");
    assert_eq!(rt.state.scrolled_to(), at);
    quit(rt);

    // Lines added above it elsewhere move the caret with its text.
    dir.file("workspace/Long.md", &format!("new first line\n\n{lines}"));
    let mut rt = launch(&dir);
    settle(&mut rt);
    let note = &rt.state.notes[rt.state.active_note().unwrap()];
    assert_eq!(note.title, "Long.md");
    assert!(note.edit.text[note.edit.focus..].starts_with("line 120"));
    assert!((rt.state.scrolled_to() - at).abs() < 1.0);
}

#[test]
fn past_the_limit_the_tab_used_longest_ago_closes() {
    let dir = fixture();
    let mut rt = four(&dir);
    rt.state.ui.prefs.editor.tab_limit = 3;
    // Alpha is on screen. Bravo was used before Charlie and Delta.
    plain(&mut rt, "note-0");
    assert_eq!(strip(&rt), ["Alpha", "Charlie", "Delta"]);
    reopen(&mut rt);
    assert!(strip(&rt).contains(&"Bravo".to_owned()));
}

#[test]
fn command_click_in_the_backlinks_opens_behind() {
    let dir = fixture();
    dir.file("workspace/Target.md", "# Target\n");
    dir.file("workspace/Source.md", "[[Target]]");
    let mut rt = open(&dir, false);
    rt.click("Target.md");
    settle(&mut rt);
    command(&mut rt, ';');
    wait_for(&mut rt, "backlinks", |rt| {
        rt.find("backlink-Source.md").is_some()
    });
    click_with(&mut rt, "backlink-Source.md", Mods::CMD);
    assert_eq!(strip(&rt), ["Target", "Source"]);
    assert_eq!(shown(&rt), "Target");
}

#[test]
fn quick_open_leads_with_the_last_tab_and_command_w_closes_the_row() {
    let dir = fixture();
    let mut rt = four(&dir);
    plain(&mut rt, "note-2");
    plain(&mut rt, "note-1");
    command(&mut rt, 'p');
    settle(&mut rt);
    let rows = |rt: &Runtime<State>| -> Vec<String> {
        rt.state
            .palette
            .rows()
            .map(|(path, _)| path.replace(".md", ""))
            .take(3)
            .collect()
    };
    assert_eq!(rows(&rt), ["Charlie", "Alpha", "Delta"]);

    command(&mut rt, 'w');
    settle(&mut rt);
    assert_eq!(strip(&rt), ["Alpha", "Bravo", "Delta"]);
    assert!(rt.state.palette.is_open());
    assert_eq!(rows(&rt)[0], "Alpha");
    // The query keeps the keyboard, and Return goes to the row shown first.
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(shown(&rt), "Alpha");
}

/// A note that links to three of the four, one of them twice and one inside code.
const PLAN: &str = "[[Delta]] then [b](Bravo.md)\n\n[[Delta]] `[[Charlie]]`\n";

#[test]
fn tabs_save_as_a_note_of_links() {
    let dir = fixture();
    let mut rt = four(&dir);
    tab(&mut rt, "note-2", Mods::CMD);
    right_click(&mut rt, "t-note-2");
    choose(&mut rt, "save-tabs");
    assert_eq!(
        dir.read("workspace/Tab set.md"),
        "- [[Alpha]]\n- [[Charlie]]\n"
    );
    assert_eq!(shown(&rt), "Tab set");
    // It is waiting for a name.
    type_text(&mut rt, "Morning");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(
        dir.read("workspace/Morning.md"),
        "- [[Alpha]]\n- [[Charlie]]\n"
    );
}

#[test]
fn a_note_of_links_opens_as_a_set_of_tabs() {
    let dir = fixture();
    dir.file("workspace/Plan.md", PLAN);
    let mut rt = four(&dir);
    rt.click("Plan.md");
    settle(&mut rt);
    let plan = rt.state.tabs.last().unwrap().key();
    right_click(&mut rt, &format!("t-{plan}"));
    choose(&mut rt, "switch-linked");
    assert_eq!(strip(&rt), ["Delta", "Bravo"], "the note's order");
    assert_eq!(shown(&rt), "Delta");
    // One step brings the others back.
    reopen(&mut rt);
    for name in ["Alpha", "Charlie", "Plan"] {
        assert!(strip(&rt).contains(&name.to_owned()), "{name}");
    }

    // Only the selected text's links, added to what is open.
    rt.click("Plan.md");
    settle(&mut rt);
    let note = rt.state.active_note().unwrap();
    rt.update(move |s: &mut State, _| s.notes[note].edit.set_selection(0, "[[Delta]]".len()));
    assert_eq!(rt.state.note_links(note), ["Delta.md"]);
}

#[test]
fn tabs_copy_as_wikilinks() {
    let dir = fixture();
    dir.file("workspace/notes/Alpha.md", "another");
    let mut rt = four(&dir);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let copied = || clipboard.text().map(|text| text.to_string()).unwrap();
    right_click(&mut rt, "t-note-1");
    choose(&mut rt, "copy-wikilinks");
    assert_eq!(copied(), "[[Bravo]]");
    tab(&mut rt, "note-1", Mods::CMD);
    right_click(&mut rt, "t-note-1");
    choose(&mut rt, "copy-wikilinks");
    // Two files are called Alpha, so the one at the top keeps its path from the root.
    assert_eq!(copied(), "- [[Alpha]]\n- [[Bravo]]\n");
}

#[test]
fn command_click_on_a_search_hit_opens_behind() {
    let dir = fixture();
    dir.file("workspace/Target.md", "# Target\n");
    dir.file("workspace/Source.md", "needle");
    let mut rt = open(&dir, false);
    rt.click("Target.md");
    settle(&mut rt);
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    type_text(&mut rt, "needle");
    wait_for(&mut rt, "the hit", |rt| {
        rt.find("workspace-hit:Source.md:1").is_some()
    });
    click_with(&mut rt, "workspace-hit:Source.md:1", Mods::CMD);
    assert_eq!(strip(&rt), ["Target", "Source"]);
    assert_eq!(shown(&rt), "Target");
}

#[test]
fn a_file_in_the_tree_opens_what_it_links_to() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    dir.file("workspace/Plan.md", "[[Alpha]] [[Bravo]]");
    let mut rt = open(&dir, false);
    right_click(&mut rt, "Plan.md");
    choose(&mut rt, "open-linked");
    assert_eq!(strip(&rt), ["Alpha", "Bravo"]);
    assert_eq!(shown(&rt), "Alpha");
}

fn request(line: &[&str]) -> crate::launch::Request {
    let args = line.iter().map(std::ffi::OsString::from);
    crate::launch::parse(args).unwrap().unwrap()
}

#[test]
fn a_command_line_opens_the_notes_it_names() {
    let dir = fixture();
    for (path, text) in [
        ("2026/12/22.md", "today"),
        ("2026/11/22.md", "then"),
        ("Reading list.md", "r"),
        ("Bravo.md", "b"),
    ] {
        dir.file(&format!("workspace/{path}"), text);
    }
    let workspace = dir.0.join("workspace");
    let mut state = State::load(None).unwrap();
    state.use_recents(Recents::new(&dir.support()));
    state.open_workspace(&workspace).unwrap();
    let resolve =
        |state: &State, line: &[&str]| crate::launch::resolve(state, &request(line), &dir.0);

    // A name that fits two notes, and one that fits none, are both said before anything opens.
    let wrong = resolve(&state, &["open", "22", "Nothing", "Bravo"]).unwrap_err();
    assert!(
        wrong.contains("22: could be any of 2026/11/22.md, 2026/12/22.md"),
        "{wrong}"
    );
    assert!(wrong.contains("Nothing: no such note"), "{wrong}");

    let line = [
        "open",
        "reading list",
        "2026/12/22",
        "Alpha.md",
        "Beta",
        "--show",
        "2026/12/22",
    ];
    let found = resolve(&state, &line).unwrap();
    state.open_file(&workspace.join("Bravo.md")).unwrap();
    state.open_request(&found, false).unwrap();
    let mut rt = runtime(state);
    settle(&mut rt);
    assert_eq!(strip(&rt), ["Reading list", "22", "Alpha", "Beta"]);
    assert_eq!(shown(&rt), "22");
    // It has the keyboard, and what was there before can come back.
    type_text(&mut rt, "typed ");
    assert!(
        rt.state.notes[rt.state.active_note().unwrap()]
            .edit
            .text
            .contains("typed ")
    );
    reopen(&mut rt);
    assert!(strip(&rt).contains(&"Bravo".to_owned()));
}

#[test]
fn a_command_line_is_checked_as_it_is_read() {
    let parse = |line: &[&str]| crate::launch::parse(line.iter().map(std::ffi::OsString::from));
    assert_eq!(parse(&[]), Ok(None));
    assert_eq!(parse(&["--snap", "x.png"]), Ok(None));
    assert!(parse(&["open"]).is_err());
    assert!(parse(&["open", "-w"]).is_err());
    assert!(parse(&["open", "--sohw", "a"]).is_err());
    let read = parse(&["open", "-w", "/n", "--add", "a", "b c", "--", "--snap", "x"]);
    let read = read.unwrap().unwrap();
    assert_eq!(read.names, ["a", "b c"]);
    assert!(read.add);
}

#[test]
fn links_survive_awkward_names_and_skip_pictures_and_drafts() {
    let dir = fixture();
    dir.file("workspace/C# notes [old].md", "sharp");
    dir.file("workspace/Plan.md", "![[image.png]] [[Alpha]]");
    let mut rt = open(&dir, false);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    assert_eq!(
        rt.state.entry_links("Plan.md"),
        ["Alpha.md"],
        "the picture is shown, not linked"
    );

    rt.click("C# notes [old].md");
    settle(&mut rt);
    command(&mut rt, 't');
    command(&mut rt, 'n');
    settle(&mut rt);
    rt.click("Alpha.md");
    settle(&mut rt);
    rt.update(|s: &mut State, tx| s.save_tabs_as_note(tx));
    settle(&mut rt);
    let set = dir.read("workspace/Tab set.md");
    assert_eq!(
        set,
        "- [C# notes \\[old\\]](</C%23 notes [old].md>)\n- [[Alpha]]\n"
    );
    assert_eq!(
        rt.state.entry_links("Tab set.md"),
        ["C# notes [old].md", "Alpha.md"]
    );
}

#[test]
fn a_set_keeps_to_the_tab_limit_and_says_what_it_could_not_open() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "b");
    dir.file("workspace/Charlie.md", "c");
    let mut rt = open(&dir, false);
    rt.state.ui.prefs.editor.tab_limit = 2;
    let files = ["Alpha.md", "Bravo.md", "Charlie.md"].map(str::to_owned);
    rt.update(move |s: &mut State, tx| s.open_linked(files.to_vec(), false, tx));
    settle(&mut rt);
    assert_eq!(strip(&rt), ["Alpha", "Bravo"]);
    assert!(
        rt.state
            .error
            .as_deref()
            .unwrap()
            .contains("1 more are linked")
    );

    // Nothing opens, so nothing closes.
    let gone = vec!["Gone.md".to_owned()];
    rt.update(move |s: &mut State, tx| s.open_linked(gone, true, tx));
    settle(&mut rt);
    assert_eq!(strip(&rt), ["Alpha", "Bravo"]);
    assert!(rt.state.error.as_deref().unwrap().contains("Gone.md"));
}

#[test]
fn use_order_is_remembered_across_launches() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    dir.file("workspace/Charlie.md", "charlie");
    let mut rt = launch(&dir);
    for name in ["Alpha.md", "Bravo.md", "Charlie.md"] {
        rt.click(name);
        settle(&mut rt);
    }
    plain(&mut rt, "note-0");
    quit(rt);
    let mut rt = launch(&dir);
    rt.state.ui.prefs.editor.tab_limit = 2;
    // Bravo was used longest ago, though it sits in the middle.
    command(&mut rt, 't');
    settle(&mut rt);
    let first = rt.state.tabs[0].key();
    plain(&mut rt, &first);
    assert!(
        !strip(&rt).contains(&"Bravo".to_owned()),
        "{:?}",
        strip(&rt)
    );
}

#[test]
fn a_trashed_note_is_not_reopened_from_memory() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    let mut rt = open(&dir, false);
    // Out of the workspace, never into the real Trash.
    rt.state.trash = |path| std::fs::rename(path, path.with_extension("trashed"));
    for name in ["Alpha.md", "Bravo.md"] {
        rt.click(name);
        settle(&mut rt);
    }
    rt.update(|s: &mut State, tx| s.trash_entries(&["Bravo.md".to_owned()], tx));
    settle(&mut rt);
    assert!(!rt.state.can_reopen());
}

#[test]
fn a_hit_opened_behind_is_on_screen_when_its_tab_is_chosen() {
    let dir = fixture();
    let lines: String = (0..200).map(|i| format!("line {i}\n\n")).collect();
    dir.file("workspace/Long.md", &format!("{lines}needle"));
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    type_text(&mut rt, "needle");
    wait_for(&mut rt, "the hit", |rt| {
        rt.find("workspace-hit:Long.md:401").is_some()
    });
    click_with(&mut rt, "workspace-hit:Long.md:401", Mods::CMD);
    assert_eq!(shown(&rt), "Alpha");
    plain(&mut rt, "note-1");
    assert!(
        rt.state.scrolled_to() > 1000.0,
        "{}",
        rt.state.scrolled_to()
    );
}

#[test]
fn every_selected_tab_is_filled_alike_and_stays_so_on_right_click() {
    let dir = fixture();
    let mut rt = four(&dir);
    let together = ui::picked_tab(&rt.state.ui.scheme(true).colors);
    let bytes = |c: rune::Color| [c.r, c.g, c.b, c.a].map(|v| (v * 1000.0).round() as u16);
    let filled = |rt: &Runtime<State>| -> Vec<usize> {
        let elements = rt.elements();
        (0..4)
            .filter(|i| {
                let path = format!("t-note-{i}/tab-picked");
                elements
                    .iter()
                    .find(|e| e.path.ends_with(&path))
                    .and_then(|e| e.effective_fill)
                    .map(bytes)
                    == Some(bytes(together))
            })
            .collect()
    };
    // Nothing solid of another colour may be painted over that fill.
    let covered = |rt: &Runtime<State>| -> Vec<String> {
        rt.elements()
            .iter()
            .filter(|e| (0..3).any(|i| e.path.contains(&format!("t-note-{i}/"))))
            .filter(|e| {
                let fill = e.effective_fill.filter(|fill| fill.a > 0.5);
                fill.is_some_and(|fill| bytes(fill) != bytes(together))
                    && !e.path.contains("/separator/")
            })
            .map(|e| e.path.to_string())
            .collect()
    };
    let tinted = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .any(|e| e.path.ends_with("tab-selection"))
    };
    assert!(tinted(&rt));

    tab(&mut rt, "note-2", Mods::SHIFT);
    assert_eq!(filled(&rt), [0, 1, 2], "the tab on screen too");
    assert!(!tinted(&rt), "no second highlight over the first tab");
    assert_eq!(covered(&rt), Vec::<String>::new());
    // On a selected tab, on the one on screen and outside the selection.
    for key in ["t-note-1", "t-note-0", "t-note-3"] {
        right_click(&mut rt, key);
        assert_eq!(filled(&rt), [0, 1, 2], "menu on {key}");
        rt.key(Key::Escape.into());
        settle(&mut rt);
        assert_eq!(filled(&rt), [0, 1, 2], "menu closed on {key}");
    }

    plain(&mut rt, "note-1");
    assert!(filled(&rt).is_empty());
    assert!(tinted(&rt), "one selection highlight again");
}

#[test]
fn repeated_shift_clicks_do_not_flash_the_close_slot() {
    let dir = fixture();
    let mut rt = four(&dir);
    let (x, y) = rt.find("t-note-1").unwrap();
    let (cx, cy) = rt.find("t-note-1/close").unwrap();
    let want = ui::picked_tab(&rt.state.ui.scheme(true).colors);
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    for _ in 0..3 {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(DT);
        rt.pointer_up(x, y);
        for point in [(x, y), (cx, cy), (500.0, 500.0)] {
            rt.pointer_move(point.0, point.1);
            rt.frame(DT);
            let elements = rt.elements();
            for i in 0..2 {
                let path = format!("t-note-{i}/tab-picked");
                let layer = elements.iter().find(|e| e.path.ends_with(&path)).unwrap();
                assert_eq!(layer.effective_fill, Some(want));
                assert_eq!(layer.opacity, 1.0);
                assert!(
                    elements
                        .iter()
                        .filter(|e| e.path.contains(&format!("t-note-{i}/pill/status")))
                        .all(|e| e.effective_fill.is_none())
                );
            }
        }
    }
}

#[test]
fn selected_tab_titles_have_contrast_in_every_theme() {
    for scheme in &hibi_theme::BUNDLED {
        let ink = color(scheme.colors.ink).luminance();
        let fill = ui::picked_tab(&scheme.colors).luminance();
        let ratio = (ink.max(fill) + 0.05) / (ink.min(fill) + 0.05);
        assert!(ratio >= 4.5, "{}: {ratio}", scheme.id);
    }
}
