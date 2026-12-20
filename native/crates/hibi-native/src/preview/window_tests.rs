//! Tests that a long note draws only the part near the viewport while every editing and navigation
//! feature keeps working across offscreen blocks.

use rune::{Env, Ime, Key, KeyEvent, Mods, PhysicalInput, Runtime, TextEdit};

use crate::app;
use crate::panes::View;
use crate::preview::{Images, Preview};
use crate::session::State;
use crate::sidebar;

const DT: f64 = 1.0 / 60.0;

fn long_note() -> String {
    let mut out = String::new();
    for i in 0..60 {
        out.push_str(&format!("# Section {i}\n\n"));
        out.push_str(&format!(
            "Paragraph {i} with **bold**, *italic*, `code`, and a [link](https://example.org/{i}) plus marker_{i:02}. Additional body prose keeps each section realistic in length so that headings quickly fall outside the initial viewport window.\n\n"
        ));
        out.push_str(&format!(
            "- [ ] task_{i:02} item\n- [x] done_{i:02} item\n\n"
        ));
        out.push_str("```rust\nfn example() -> usize { 42 }\n```\n\n");
    }
    out.push_str("## Tail heading\n\n");
    out.push_str("Unique needle offscreen_target_99 with **tail bold**.\n\n");
    out.push_str("- [ ] tail_task item\n");
    assert!(out.len() > 16_000, "fixture should exceed the long threshold");
    out
}

fn runtime(source: &str) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.samples();
    let note = &mut state.notes[0];
    note.edit = TextEdit::new(source);
    note.edit.set_caret(0);
    note.reparse(&state.parser);
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(false, 2.0));
    rt.frame(0.0);
    rt.frame(DT);
    rt
}

fn focus_editor(rt: &mut Runtime<State>) {
    let line = rt.text_line("note-editor", 0).expect("first line");
    rt.pointer_move(line.rect[0] + 4.0, line.rect[1] + line.rect[3] / 2.0);
    rt.pointer_down(line.rect[0] + 4.0, line.rect[1] + line.rect[3] / 2.0);
    rt.pointer_up(line.rect[0] + 4.0, line.rect[1] + line.rect[3] / 2.0);
    rt.frame(DT);
}

fn command(rt: &mut Runtime<State>, key: char, mods: Mods) {
    rt.key(KeyEvent {
        key: Key::Command(key),
        mods: Mods::CMD | mods,
    });
    rt.frame(DT);
}

fn theme() -> &'static hibi_theme::Colors {
    &hibi_theme::colorscheme(hibi_theme::DEFAULT_LIGHT)
        .unwrap()
        .colors
}

#[test]
fn long_note_draws_only_a_fraction_of_blocks() {
    let source = long_note();
    let mut state = State::load(None).unwrap();
    state.samples();
    let note = &mut state.notes[0];
    note.edit = TextEdit::new(&source);
    note.edit.set_caret(0);
    note.reparse(&state.parser);
    let window = state.viewports.window(&state, 0, 0);
    let mut images = state.images.begin();
    let preview = Preview::within(&state, 0, true, window, &mut images, theme());
    let (full, total) = preview.blocks;
    assert!(total > 100, "expected many top-level blocks, got {total}");
    assert!(
        full < total / 2,
        "expected windowing to build fewer than half of the blocks, built {full} of {total}"
    );
}

#[test]
fn long_note_undo_redo_shared_between_panes() {
    let source = long_note();
    let mut rt = runtime(&source);
    focus_editor(&mut rt);
    rt.state.notes[0].edit.set_caret(0);
    rt.frame(DT);

    rt.ime(Ime::Commit("!".into()));
    rt.frame(DT);
    let edited = rt.state.notes[0].edit.text.clone();
    assert!(edited.starts_with('!'));

    rt.click("source-toggle");
    assert_eq!(rt.state.view_mode(), View::Source);
    rt.click("note-editor");
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(rt.state.notes[0].edit.text, source);

    rt.click("preview-toggle");
    assert_eq!(rt.state.view_mode(), View::Normal);
    rt.click("note-editor");
    command(&mut rt, 'z', Mods::SHIFT);
    assert_eq!(rt.state.notes[0].edit.text, edited);
}

#[test]
fn long_note_ime_composition_and_syntax_reveal() {
    let source = long_note();
    let mut rt = runtime(&source);
    let bold_at = source.find("**bold**").unwrap();
    focus_editor(&mut rt);
    rt.state.notes[0].edit.set_caret(bold_at + 2);
    rt.frame(DT);

    let window = rt.state.viewports.window(&rt.state, 0, 0);
    let images = Images::default();
    let mut view = images.begin();
    let preview = Preview::within(&rt.state, 0, true, window, &mut view, theme());
    assert!(
        !preview
            .concealed
            .iter()
            .any(|r| r.start <= bold_at && bold_at < r.end),
        "caret line syntax should be revealed"
    );

    rt.ime(Ime::Preedit("漢".into(), Some((3, 3)), Vec::new()));
    rt.frame(DT);
    rt.ime(Ime::Commit("字".into()));
    rt.frame(DT);
    assert!(rt.state.notes[0].edit.text.contains("字"));
}

#[test]
fn long_note_accessibility_select_all_and_copy() {
    let source = long_note();
    let mut rt = runtime(&source);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);

    let a11y = rt.accessibility_json().to_string();
    assert!(
        a11y.contains("offscreen_target_99"),
        "accessibility text should still expose offscreen content"
    );

    focus_editor(&mut rt);
    command(&mut rt, 'a', Mods::NONE);
    assert_eq!(rt.state.notes[0].edit.anchor, 0);
    assert_eq!(rt.state.notes[0].edit.focus, source.len());

    command(&mut rt, 'c', Mods::NONE);
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some(source.as_str()),
        "copy after select-all must include offscreen blocks"
    );
}

#[test]
fn long_note_find_and_outline_reach_offscreen() {
    let source = long_note();
    let needle = "offscreen_target_99";
    let needle_at = source.find(needle).unwrap();
    let heading_at = source.find("# Section 18\n").unwrap();
    let mut rt = runtime(&source);
    let initial_window = rt.state.viewports.window(&rt.state, 0, 0);
    assert!(
        !initial_window.holds(heading_at),
        "target heading should be outside the initial window"
    );

    // Find offscreen text.
    focus_editor(&mut rt);
    command(&mut rt, 'f', Mods::NONE);
    rt.ime(Ime::Commit(needle.into()));
    rt.frame(DT);
    assert!(
        rt.state.notes[0].edit.focus == needle_at + needle.len()
            || rt.state.notes[0].edit.anchor == needle_at,
        "find should jump to the offscreen match"
    );

    // Close find, return to top, switch to outline, click an offscreen heading.
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    rt.state.notes[0].edit.set_caret(0);
    rt.frame(DT);
    rt.state.view = sidebar::View::Outline;
    rt.state.sidebar = true;
    rt.frame(DT);
    rt.click(&format!("outline-heading-{heading_at}"));
    rt.frame(DT);
    let caret = rt.state.notes[0].edit.focus;
    assert!(
        (heading_at..=heading_at + "# Section 18".len()).contains(&caret),
        "outline click should move caret to offscreen heading, got {caret}"
    );
}

#[test]
fn long_note_scroll_sync_shift_accounts_for_spacers() {
    let mut viewport = crate::preview::Viewport::default();
    viewport.set_spacers(vec![vec![(100, 12.0), (200, 20.0), (300, 8.0)]]);
    assert_eq!(viewport.shift(50), 0.0);
    assert_eq!(viewport.shift(150), -28.0);
    assert_eq!(viewport.shift(250), -8.0);
    assert_eq!(viewport.shift(400), 0.0);
}

#[test]
fn long_note_checkbox_and_link_targets_are_kept() {
    let source = long_note();
    let task_at = source.find("[ ] tail_task").unwrap();
    let link_at = source.find("https://example.org/0").unwrap();
    let mut state = State::load(None).unwrap();
    state.samples();
    let note = &mut state.notes[0];
    note.edit = TextEdit::new(&source);
    note.edit.set_caret(0);
    note.reparse(&state.parser);
    let window = state.viewports.window(&state, 0, 0);
    let images = Images::default();
    let mut view = images.begin();
    let preview = Preview::within(&state, 0, true, window, &mut view, theme());
    assert!(
        preview
            .hits
            .iter()
            .any(|hit| hit.action == crate::preview::Action::Toggle(task_at)),
        "offscreen checkbox toggle target should stay cached"
    );
    assert!(
        preview
            .hits
            .iter()
            .any(|hit| hit.action == crate::preview::Action::Url("https://example.org/0".into())
                && hit.range.start <= link_at
                || hit.action == crate::preview::Action::Url("https://example.org/0".into())),
        "link target should stay cached"
    );
}

#[test]
fn long_note_click_toggles_checkbox() {
    let source = long_note();
    let task_at = source.find("[ ] task_00").unwrap();
    let mut rt = runtime(&source);
    let line = rt.text_line("note-editor", task_at).expect("task line");
    let y = line.rect[1] + line.rect[3] / 2.0;
    let mut found = None;
    let mut x = line.rect[0];
    while x < line.rect[0] + line.rect[2] {
        if rt
            .text_offset_at("note-editor", x, y)
            .is_some_and(|offset| (task_at..=task_at + 3).contains(&offset))
        {
            found = Some((x, y));
            break;
        }
        x += 1.0;
    }
    let (x, y) = found.expect("checkbox point");
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert!(
        rt.state.notes[0].edit.text.contains("[x] task_00"),
        "clicking checkbox in a long note should toggle it"
    );
}

#[test]
fn long_note_block_move_is_one_undo_step() {
    let source = long_note();
    let mut rt = runtime(&source);
    rt.click("note-editor");
    let p0 = source.find("Paragraph 0").unwrap();
    rt.state.notes[0].edit.set_caret(p0);
    rt.frame(DT);

    command(&mut rt, 'k', Mods::NONE);
    rt.ime(Ime::Commit("Move Block Down".into()));
    rt.frame(DT);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    rt.frame(DT);
    let moved = rt.state.notes[0].edit.text.clone();
    assert_ne!(moved, source, "block should have moved");

    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(
        rt.state.notes[0].edit.text, source,
        "block move should undo in one step"
    );
}
