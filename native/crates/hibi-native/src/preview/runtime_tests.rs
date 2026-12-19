//! The preview driven through `Runtime`: clicks, shortcuts and undo across both views.

use rune::{Env, Key, KeyEvent, Mods, PhysicalInput, Runtime, TextEdit};

use crate::app;
use crate::session::{State, Tab};

const DT: f64 = 1.0 / 60.0;
const NOTE: &str = "# Tasks\n\n- [ ] first\n- [x] second\n\nSee [docs](https://example.org/a) and [[Reading list]].\n\nplain end";

fn runtime(source: &str) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.samples();
    let note = &mut state.notes[0];
    note.edit = TextEdit::new(source);
    note.edit.set_caret(source.len());
    note.reparse(&state.parser);
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(false, 2.0));
    rt.frame(0.0);
    rt.click("note-editor");
    // The click put the caret under the pointer; the tests start from the end of the note.
    rt.state.notes[0].edit.set_caret(source.len());
    rt.frame(DT);
    rt
}

/// A point that the editor hit-tests into `lo..=hi`, found by scanning along the line of `lo`.
fn point_in(rt: &Runtime<State>, lo: usize, hi: usize) -> (f32, f32) {
    let line = rt.text_line("note-editor", lo).expect("a line");
    let y = line.rect[1] + line.rect[3] / 2.0;
    let mut x = line.rect[0];
    while x < line.rect[0] + line.rect[2] {
        if rt
            .text_offset_at("note-editor", x, y)
            .is_some_and(|offset| (lo..=hi).contains(&offset))
        {
            return (x, y);
        }
        x += 1.0;
    }
    panic!("nothing at {lo}..={hi} on its line");
}

/// Click on the text at bytes `lo..=hi` with `mods` held.
fn press(rt: &mut Runtime<State>, lo: usize, hi: usize, mods: Mods) {
    let (x, y) = point_in(rt, lo, hi);
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.frame(DT);
}

fn command(rt: &mut Runtime<State>, key: char, mods: Mods) {
    rt.key(KeyEvent {
        key: Key::Command(key),
        mods: Mods::CMD | mods,
    });
    rt.frame(DT);
}

fn text(rt: &Runtime<State>) -> &str {
    &rt.state.notes[0].edit.text
}

fn first_done() -> String {
    NOTE.replacen("[ ]", "[x]", 1)
}

fn both_flipped() -> String {
    first_done().replacen("[x] second", "[ ] second", 1)
}

#[test]
fn clicking_a_checkbox_flips_the_marker_in_one_undoable_edit() {
    let first = NOTE.find("[ ]").unwrap();
    let second = NOTE.find("[x]").unwrap();
    let mut rt = runtime(NOTE);
    press(&mut rt, first, first + 3, Mods::NONE);
    assert_eq!(text(&rt), first_done());
    press(&mut rt, second, second + 3, Mods::NONE);
    assert_eq!(text(&rt), both_flipped());
    // The parse follows, so the markers stay clickable.
    assert_eq!(
        rt.state.notes[0].nodes,
        rt.state.parser.parse(text(&rt)).unwrap()
    );

    // Each click is its own undo step, in the preview and in the source.
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), first_done());
    rt.click("source-toggle");
    assert!(rt.state.source);
    rt.click("note-editor");
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), NOTE);
    command(&mut rt, 'z', Mods::SHIFT);
    assert_eq!(text(&rt), first_done());
    rt.click("preview-toggle");
    assert!(!rt.state.source);
    rt.click("note-editor");
    command(&mut rt, 'z', Mods::SHIFT);
    assert_eq!(text(&rt), both_flipped());
    assert_eq!(
        rt.state.notes[0].nodes,
        rt.state.parser.parse(text(&rt)).unwrap()
    );
}

#[test]
fn a_checkbox_click_does_not_merge_into_the_typing_before_it() {
    let first = NOTE.find("[ ]").unwrap();
    let mut rt = runtime(NOTE);
    rt.ime(rune::Ime::Commit("!".into()));
    rt.frame(DT);
    let typed = text(&rt).to_owned();
    press(&mut rt, first, first + 3, Mods::NONE);
    assert_ne!(text(&rt), typed);
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), typed);
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), NOTE);
}

#[test]
fn links_open_with_command_click_and_plain_clicks_only_edit() {
    let mut rt = runtime(NOTE);
    let docs = NOTE.find("docs").unwrap();
    press(&mut rt, docs, docs + 4, Mods::NONE);
    assert!(rt.take_url_requests().is_empty());
    assert_eq!(text(&rt), NOTE);
    press(&mut rt, docs, docs + 4, Mods::CMD);
    let requests = rt.take_url_requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(format!("{requests:?}").contains("https://example.org/a"));
}

#[test]
fn command_clicking_a_wikilink_opens_the_matching_note() {
    let mut rt = runtime(NOTE);
    let link = NOTE.find("Reading").unwrap();
    assert_eq!(rt.state.active_note(), Some(0));
    press(&mut rt, link, link + 12, Mods::NONE);
    assert_eq!(rt.state.active_note(), Some(0));
    press(&mut rt, link, link + 12, Mods::CMD);
    assert_eq!(rt.state.active_note(), Some(1));
    assert_eq!(rt.state.notes[1].title, "Reading list.md");
}

#[test]
fn wikilink_targets_ignore_case_extension_folders_and_anchors() {
    let mut rt = runtime(NOTE);
    for target in [
        "reading LIST",
        "Reading list.md",
        "notes/Reading list#Top",
        "Reading list|alias",
    ] {
        rt.state.active = Some(Tab::Note(0));
        rt.update(|s: &mut State, tx| s.open_link(target, tx));
        assert_eq!(rt.state.active_note(), Some(1), "{target}");
    }
    rt.state.active = Some(Tab::Note(0));
    rt.update(|s: &mut State, tx| s.open_link("Missing", tx));
    assert_eq!(rt.state.active_note(), Some(0));
}
