use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};

use super::*;
use crate::app;
use crate::session::Origin;

const DT: f64 = 1.0 / 60.0;
const SIZE: (f32, f32) = (1400.0, 720.0);

/// Sections whose formatted text is shorter than their source in some and taller in others.
fn long_note() -> String {
    (0..40)
        .map(|i| {
            format!(
                "# Section {i}\n\nSome **bold** text and a [link](https://example.org/{i}/{}) here.\n\n| a | b |\n| - | - |\n| 1 | 2 |\n| 3 | 4 |\n\n> Quote {i}\n\n",
                "long/".repeat(i % 5 * 12)
            )
        })
        .collect()
}

fn runtime(notes: &[(&str, &str)], view: View) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    for (title, text) in notes {
        state.add((*title).into(), Origin::Draft, (*text).into());
    }
    state.set_views(view);
    let mut rt = app(state).headless_runtime(SIZE, Env::new(true, 2.0));
    rt.window_focus(true);
    for _ in 0..5 {
        rt.frame(DT);
    }
    rt
}

fn key(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(DT);
    rt.frame(DT);
}

fn offset(rt: &Runtime<State>, key: &str) -> f64 {
    rt.scroll_offset_f64(key).unwrap().1
}

fn top_of(rt: &Runtime<State>, editor: &str, text: &str) -> f32 {
    let at = rt.state.notes[0].edit.text.find(text).unwrap();
    rt.text_line(editor, at).unwrap().rect[1]
}

fn wheel(rt: &mut Runtime<State>, over: &str, dy: f32) {
    let [x, y, w, h] = rt.state.panes.places[if over == "document" { 0 } else { 1 }]
        .rect
        .get();
    rt.wheel(x + w / 2.0, y + h / 2.0, -dy);
    for _ in 0..60 {
        rt.frame(DT);
    }
}

/// Clicks the text at byte `at`.
fn press(rt: &mut Runtime<State>, editor: &str, at: usize) {
    let [x, y, _, h] = rt.text_line(editor, at).unwrap().rect;
    rt.pointer_down(x + 20.0, y + h / 2.0);
    rt.frame(DT);
    rt.pointer_up(x + 20.0, y + h / 2.0);
    rt.frame(DT);
}

#[test]
fn shared_fields_keep_keyboard_focus_through_composition_and_title_editing() {
    let mut rt = runtime(&[("Alpha.md", "Body")], View::Beside);
    press(&mut rt, "note-source", 0);
    rt.state.notes[0].edit.set_caret(0);
    rt.ime(Ime::Preedit("ni".into(), Some((2, 2)), Vec::new()));
    rt.frame(DT);
    rt.ime(Ime::Commit("你".into()));
    rt.frame(DT);
    assert_eq!(rt.state.notes[0].edit.text, "你Body");
    press(&mut rt, "note-editor", 0);
    rt.state.notes[0].edit.set_caret("你".len());
    rt.ime(Ime::Commit("好".into()));
    rt.frame(DT);
    assert_eq!(rt.state.notes[0].edit.text, "你好Body");
    assert!(rt.find("note-source").is_some() && rt.find("note-editor").is_some());
    rt.click("note-title-source");
    rt.frame(DT);
    rt.update(|s: &mut State, _| s.notes[0].title_edit.set_selection(0, 5));
    rt.ime(Ime::Commit("Renamed".into()));
    rt.frame(DT);
    key(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(rt.state.notes[0].title, "Renamed.md");
    assert_eq!(rt.state.editor(), "note-source");
}

#[test]
fn both_panes_edit_one_note_and_only_the_one_in_use_shows_syntax() {
    let mut rt = runtime(&[("a.md", "# One\n\ntwo **three**\n")], View::Beside);
    assert!(rt.find("note-source").is_some() && rt.find("note-editor").is_some());
    let source = rt.text_line("note-source", 0).unwrap().rect;
    let formatted = rt.text_line("note-editor", 0).unwrap().rect;
    assert!(
        source[0] < formatted[0],
        "source is on the left, as in Electron"
    );

    press(&mut rt, "note-source", 8);
    assert_eq!(rt.state.editor(), "note-source");
    rt.state.notes[0].edit.set_caret(5);
    rt.ime(Ime::Commit(" more".into()));
    rt.frame(DT);
    assert!(rt.state.notes[0].edit.text.starts_with("# One more\n"));

    press(&mut rt, "note-editor", 8);
    assert_eq!(rt.state.editor(), "note-editor");
    rt.state.notes[0].edit.set_caret(10);
    rt.ime(Ime::Commit("!".into()));
    rt.frame(DT);
    assert!(rt.state.notes[0].edit.text.starts_with("# One more!\n"));

    // The keyboard can move between them too.
    rt.update(|_: &mut State, tx| tx.focus("note-source", false));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.editor(), "note-source");
    rt.ime(Ime::Commit("?".into()));
    rt.frame(DT);
    assert!(rt.state.notes[0].edit.text.starts_with("# One more!?\n"));

    // One undo history.
    key(&mut rt, Key::Command('z'), Mods::CMD);
    key(&mut rt, Key::Command('z'), Mods::CMD);
    key(&mut rt, Key::Command('z'), Mods::CMD);
    assert!(rt.state.notes[0].edit.text.starts_with("# One\n"));
}

#[test]
fn scrolling_either_pane_keeps_the_other_on_the_same_text() {
    let note = long_note();
    let mut rt = runtime(&[("a.md", &note)], View::Beside);
    for (lead, other, editor, follower) in [
        ("document-source", "document", "note-source", "note-editor"),
        ("document", "document-source", "note-editor", "note-source"),
    ] {
        for _ in 0..6 {
            wheel(&mut rt, lead, 700.0);
            let place = &rt.state.panes.places[usize::from(lead == "document-source")];
            let ([_, y, _, h], scroll) = (place.rect.get(), place.scroll.get());
            let probe = y + h * scroll.offset[1] / scroll.max[1];
            // The heading nearest the compared height is as near to it in the other pane.
            let i = (0..40)
                .min_by_key(|i| {
                    let top = top_of(&rt, editor, &format!("# Section {i}\n"));
                    (top - probe).abs() as u32
                })
                .unwrap();
            let heading = format!("# Section {i}\n");
            let (a, b) = (
                top_of(&rt, editor, &heading) - probe,
                top_of(&rt, follower, &heading) - probe,
            );
            assert!(
                a.abs() < 400.0 && (a - b).abs() < 120.0 && offset(&rt, other) > 0.0,
                "{lead}: section {i} is {a} from the middle, and {b} in the other pane"
            );
        }
        // Both reach their ends together.
        for end in [100_000.0, -100_000.0] {
            wheel(&mut rt, lead, end);
            wheel(&mut rt, lead, end);
            for pane in 0..2 {
                let scroll = rt.state.panes.places[pane].scroll.get();
                let want = if end > 0.0 { scroll.max[1] } else { 0.0 };
                assert!(
                    (scroll.offset[1] - want).abs() < 2.0,
                    "{lead} {end} {scroll:?}"
                );
            }
        }
    }
}

#[test]
fn unsynced_panes_scroll_apart_but_follow_the_caret() {
    let note = long_note();
    let mut rt = runtime(&[("a.md", &note)], View::Beside);
    rt.state.ui.prefs.editor.sync_scroll = false;
    wheel(&mut rt, "document-source", 2000.0);
    assert!(offset(&rt, "document-source") > 1000.0);
    assert_eq!(offset(&rt, "document"), 0.0);

    rt.click("note-source");
    for _ in 0..5 {
        rt.frame(DT);
    }
    let at = rt.state.notes[0].edit.focus;
    let line = rt.text_line("note-editor", at).unwrap().rect;
    let [_, y, _, h] = rt.state.panes.places[0].rect.get();
    assert!((y..y + h).contains(&line[1]), "{line:?} in {y}..{}", y + h);
}

#[test]
fn a_tab_opens_to_the_right_and_each_side_keeps_its_view() {
    let notes = [("a.md", "# A"), ("b.md", "# B"), ("c.md", "# C")];
    let mut rt = runtime(&notes, View::Normal);
    rt.click("t-note-0");
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(1), tx));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.side(), Side::Right);
    rt.ime(Ime::Commit("right ".into()));
    rt.frame(DT);
    assert!(rt.state.notes[1].edit.text.contains("right "));

    rt.click("source-toggle");
    rt.frame(DT);
    rt.click("note-editor");
    rt.frame(DT);
    assert_eq!(
        rt.state.active,
        Some(Tab::Note(0)),
        "a click picks the side"
    );
    assert_eq!(rt.state.view_mode(), View::Normal);
    rt.ime(Ime::Commit("left ".into()));
    rt.frame(DT);
    assert!(rt.state.notes[0].edit.text.contains("left "));

    // Switching to an unrelated tab parks the split cleanly instead of pinning the right pane.
    rt.click("t-note-2");
    rt.frame(DT);
    assert!(rt.state.panes.split.is_none());
    assert_eq!(rt.state.active, Some(Tab::Note(2)));
    assert!(rt.find("note-editor-right").is_none());

    // Clicking either half of the paired split restores it with that side focused.
    rt.click("t-note-1");
    rt.frame(DT);
    let split = rt.state.panes.split.unwrap();
    assert_eq!(split.tabs, [Tab::Note(0), Tab::Note(1)]);
    assert_eq!(rt.state.side(), Side::Right);
    assert_eq!(rt.state.view_mode(), View::Source);

    // Closing a side dissolves the split and leaves the other with its own view.
    rt.update(|s: &mut State, tx| s.close_tab("note-0", tx));
    rt.frame(DT);
    assert!(rt.state.panes.split.is_none());
    assert_eq!(rt.state.active, Some(Tab::Note(1)));
    assert_eq!(rt.state.view_mode(), View::Source);
}

#[test]
fn inline_title_renames_note_and_hides_md_chrome_by_default() {
    let mut rt = runtime(&[("Alpha.md", "# Body")], View::Normal);
    assert!(rt.state.ui.prefs.editor.inline_title);
    assert!(rt.state.ui.prefs.hide_md_extensions);
    assert!(rt.state.ui.prefs.hide_md_icons);
    assert!(rt.find("note-title").is_some());
    assert_eq!(crate::ui::display_name("Alpha.md", true), "Alpha");
    assert_eq!(crate::ui::display_name("Alpha.md", false), "Alpha.md");
    assert_eq!(crate::ui::display_name("paper.tex", true), "paper.tex");

    // Edit title buffer and press Enter to commit and return focus to the note body.
    rt.click("note-title");
    rt.frame(DT);
    rt.update(|s: &mut State, _| {
        s.notes[0].title_edit.replace_text("Renamed");
    });
    key(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(rt.state.notes[0].title, "Renamed.md");
    assert_eq!(rt.state.notes[0].title_edit.text, "Renamed");
    assert_eq!(rt.state.editor(), "note-editor");

    // Turning off the setting hides the editable title.
    rt.update(|s: &mut State, _| s.ui.prefs.editor.inline_title = false);
    rt.frame(DT);
    assert!(rt.find("note-title").is_none());
}

#[test]
fn close_split_in_a_tabs_menu_keeps_the_side_in_use_and_both_tabs() {
    let mut rt = runtime(&[("a.md", "# A"), ("b.md", "# B")], View::Normal);
    rt.click("t-note-0");
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(1), tx));
    rt.update(|s: &mut State, tx| s.show_view(View::Source, tx));
    rt.frame(DT);
    let (x, y) = rt.find("t-note-1").unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    for _ in 0..30 {
        rt.frame(DT);
    }
    rt.click("menu-close-split");
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert!(rt.state.panes.split.is_none());
    assert_eq!(rt.state.active, Some(Tab::Note(1)));
    assert_eq!(rt.state.view_mode(), View::Source);
    assert_eq!(rt.state.tabs, [Tab::Note(0), Tab::Note(1)]);
    assert!(rt.find("note-editor-right").is_none());
}

/// Three tabs with the first two side by side, at rest.
fn paired() -> Runtime<State> {
    let mut rt = three();
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(1), tx));
    for _ in 0..60 {
        rt.frame(DT);
    }
    rt
}

fn gap(rt: &mut Runtime<State>, left: &str, right: &str) -> f32 {
    let left = boxes(rt, left)[0];
    boxes(rt, right)[0][0] - left[0] - left[2]
}

#[test]
fn the_tabs_of_a_split_stand_closer_than_other_tabs() {
    let mut rt = paired();
    assert_eq!(gap(&mut rt, "t-note-0", "t-note-1"), 2.0);
    assert_eq!(gap(&mut rt, "t-note-1", "t-note-2"), 4.0);
    // They stay joined while another tab is on screen, and part when the split ends.
    rt.click("t-note-2");
    for _ in 0..60 {
        rt.frame(DT);
    }
    assert!(rt.state.panes.split.is_none());
    assert_eq!(gap(&mut rt, "t-note-0", "t-note-1"), 2.0);
    rt.update(|s: &mut State, tx| s.end_split(Tab::Note(0), tx));
    for _ in 0..60 {
        rt.frame(DT);
    }
    assert_eq!(gap(&mut rt, "t-note-0", "t-note-1"), 4.0);
    assert_eq!(rt.state.active, Some(Tab::Note(2)));
}

#[test]
fn a_dragged_half_brings_the_other_and_past_it_the_pages_trade_sides() {
    let mut rt = paired();
    let (x, y) = rt.find("t-note-2").unwrap();
    drag_tab(&mut rt, "t-note-0", (x + 30.0, y));
    release(&mut rt, (x + 30.0, y));
    assert_eq!(rt.state.tabs, [Tab::Note(2), Tab::Note(0), Tab::Note(1)]);
    assert_eq!(tabs_of(&rt), Some([Tab::Note(0), Tab::Note(1)]));

    let mut rt = paired();
    rt.update(|s: &mut State, tx| s.show_view(View::Source, tx));
    let (x, y) = rt.find("t-note-1").unwrap();
    drag_tab(&mut rt, "t-note-0", (x + 10.0, y));
    release(&mut rt, (x + 10.0, y));
    assert_eq!(rt.state.tabs, [Tab::Note(1), Tab::Note(0), Tab::Note(2)]);
    assert_eq!(tabs_of(&rt), Some([Tab::Note(1), Tab::Note(0)]));
    // The side in use keeps its note, its view and the keyboard.
    assert_eq!(rt.state.side(), Side::Left);
    assert_eq!(rt.state.active, Some(Tab::Note(1)));
    assert_eq!(rt.state.view_mode(), View::Source);
    rt.ime(Ime::Commit("typed ".into()));
    rt.frame(DT);
    assert!(rt.state.notes[1].edit.text.contains("typed "));
}

#[test]
fn a_tab_dropped_between_the_halves_goes_after_them() {
    let mut rt = paired();
    let (x, y) = rt.find("t-note-1").unwrap();
    drag_tab(&mut rt, "t-note-2", (x - 10.0, y));
    release(&mut rt, (x - 10.0, y));
    assert_eq!(rt.state.tabs, [Tab::Note(0), Tab::Note(1), Tab::Note(2)]);
}

#[test]
fn command_return_in_quick_open_opens_to_the_right() {
    let mut rt = runtime(&[("a.md", "# A"), ("b.md", "# B")], View::Normal);
    rt.click("t-note-0");
    key(&mut rt, Key::Command('p'), Mods::CMD);
    rt.ime(Ime::Commit("b.md".into()));
    rt.frame(DT);
    key(&mut rt, Key::Enter, Mods::CMD);
    let split = rt.state.panes.split.expect("a split");
    assert_eq!(split.tabs, [Tab::Note(0), Tab::Note(1)]);
    assert!(!rt.state.palette.is_open());
}

#[test]
fn a_drag_that_starts_in_the_other_pane_selects_text() {
    let mut rt = runtime(&[("a.md", "# One\n\ntwo three four five\n")], View::Beside);
    press(&mut rt, "note-editor", 8);
    let [x, y, _, h] = rt.text_line("note-source", 8).unwrap().rect;
    rt.pointer_down(x + 2.0, y + h / 2.0);
    rt.frame(DT);
    for step in 1..6 {
        rt.pointer_move(x + 2.0 + step as f32 * 12.0, y + h / 2.0);
        rt.frame(DT);
    }
    rt.pointer_up(x + 62.0, y + h / 2.0);
    rt.frame(DT);
    let edit = &rt.state.notes[0].edit;
    assert_eq!(edit.anchor, 7);
    assert!(edit.focus > 11, "{}..{}", edit.anchor, edit.focus);
    assert_eq!(rt.state.editor(), "note-source");
}

/// Presses the middle of tab `key` and moves the pointer to `to` in steps, without releasing.
fn drag_tab(rt: &mut Runtime<State>, key: &str, to: (f32, f32)) {
    let (x, y) = rt.find(key).unwrap();
    rt.pointer_down(x, y);
    rt.frame(DT);
    for step in 1..=8 {
        let part = step as f32 / 8.0;
        rt.pointer_move(x + (to.0 - x) * part, y + (to.1 - y) * part);
        rt.frame(DT);
    }
}

fn release(rt: &mut Runtime<State>, at: (f32, f32)) {
    rt.pointer_up(at.0, at.1);
    for _ in 0..30 {
        rt.frame(DT);
    }
}

/// A point a part of the way across and halfway down the page.
fn on_page(rt: &Runtime<State>, across: f32) -> (f32, f32) {
    let [x, y, w, h] = rt.state.panes.drag.page.get();
    (x + w * across, y + h / 2.0)
}

fn three() -> Runtime<State> {
    let notes = [("a.md", "# A"), ("b.md", "# B"), ("c.md", "# C")];
    let mut rt = runtime(&notes, View::Normal);
    rt.click("t-note-0");
    for _ in 0..3 {
        rt.frame(DT);
    }
    rt
}

fn tabs_of(rt: &Runtime<State>) -> Option<[Tab; 2]> {
    rt.state.panes.split.map(|split| split.tabs)
}

#[test]
fn a_tab_dragged_to_the_right_half_opens_beside_the_one_on_screen() {
    let mut rt = three();
    let right = on_page(&rt, 0.75);
    drag_tab(&mut rt, "t-note-1", right);
    assert!(rt.find("split-drop").is_some(), "the preview shows");
    assert!(rt.find("split-drop-label").is_some());
    assert_eq!(
        rt.state.active,
        Some(Tab::Note(0)),
        "a drag selects nothing"
    );

    // It goes away over the left half, and comes back.
    let left = on_page(&rt, 0.25);
    rt.pointer_move(left.0, left.1);
    rt.frame(DT);
    assert!(rt.find("split-drop").is_none());
    rt.pointer_move(right.0, right.1);
    rt.frame(DT);
    assert!(rt.find("split-drop").is_some());

    release(&mut rt, right);
    assert!(rt.find("split-drop").is_none());
    assert_eq!(tabs_of(&rt), Some([Tab::Note(0), Tab::Note(1)]));
    assert_eq!(rt.state.side(), Side::Right);
    rt.ime(Ime::Commit("typed ".into()));
    rt.frame(DT);
    assert!(rt.state.notes[1].edit.text.contains("typed "));
}

#[test]
fn a_tab_dropped_on_the_left_half_or_cancelled_changes_nothing() {
    let mut rt = three();
    let order = rt.state.tabs.clone();
    let left = on_page(&rt, 0.25);
    drag_tab(&mut rt, "t-note-1", left);
    release(&mut rt, left);
    assert_eq!(tabs_of(&rt), None);
    assert_eq!(rt.state.tabs, order);
    assert_eq!(rt.state.active, Some(Tab::Note(0)));

    let right = on_page(&rt, 0.75);
    drag_tab(&mut rt, "t-note-1", right);
    assert!(rt.find("split-drop").is_some());
    key(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("split-drop").is_none(), "Escape cancels");
    release(&mut rt, right);
    assert_eq!(tabs_of(&rt), None);
    assert_eq!(rt.state.tabs, order);
}

#[test]
fn tabs_still_reorder_within_the_strip() {
    let mut rt = three();
    let (x, y) = rt.find("t-note-2").unwrap();
    let to = (x + 30.0, y + 6.0);
    drag_tab(&mut rt, "t-note-0", to);
    assert!(rt.find("split-drop").is_none());
    release(&mut rt, to);
    assert_eq!(rt.state.tabs, [Tab::Note(1), Tab::Note(2), Tab::Note(0)]);
    assert_eq!(tabs_of(&rt), None);
    // A click still selects.
    rt.click("t-note-2");
    assert_eq!(rt.state.active, Some(Tab::Note(2)));
}

#[test]
fn dragging_in_a_split_pairs_the_tab_with_the_side_in_use() {
    let mut rt = three();
    // The only tab, or the one on screen, shows beside itself.
    let right = on_page(&rt, 0.75);
    drag_tab(&mut rt, "t-note-0", right);
    release(&mut rt, right);
    assert_eq!(tabs_of(&rt), Some([Tab::Note(0), Tab::Note(0)]));
    rt.ime(Ime::Commit("both ".into()));
    rt.frame(DT);
    assert!(rt.state.notes[0].edit.text.contains("both "));
    assert!(rt.find("note-editor").is_some() && rt.find("note-editor-right").is_some());

    let right = on_page(&rt, 0.75);
    drag_tab(&mut rt, "t-note-1", right);
    release(&mut rt, right);
    assert_eq!(tabs_of(&rt), Some([Tab::Note(0), Tab::Note(1)]));
    // With the right side in use, its tab moves to the left.
    let right = on_page(&rt, 0.75);
    drag_tab(&mut rt, "t-note-2", right);
    release(&mut rt, right);
    assert_eq!(tabs_of(&rt), Some([Tab::Note(1), Tab::Note(2)]));
    // Closing either side ends the split.
    rt.update(|s: &mut State, tx| s.close_tab("note-1", tx));
    rt.frame(DT);
    assert_eq!(tabs_of(&rt), None);
    assert_eq!(rt.state.active, Some(Tab::Note(2)));
}

/// The middle of the mirrored caret, if it shows.
fn mirror(rt: &mut Runtime<State>) -> Option<(f32, f32)> {
    for _ in 0..3 {
        rt.frame(DT);
    }
    rt.find("mirror-caret")
}

#[test]
fn the_other_pane_shows_where_the_caret_is() {
    let note = "héllo 👩‍👩‍👧 wide\r\nsecond 😀 line\r\n";
    let mut rt = runtime(&[("a.md", note)], View::Beside);
    press(&mut rt, "note-source", 0);
    let mut before: Option<(f32, f32)> = None;
    // Before and after the emoji family, at the end of the line, and on the next line.
    let stops = [
        0,
        note.find('👩').unwrap(),
        note.find(" wide").unwrap(),
        note.find('\r').unwrap(),
        note.find("second").unwrap(),
        note.find(" line").unwrap(),
    ];
    for at in stops {
        rt.state.notes[0].edit.set_caret(at);
        rt.update(|_: &mut State, _| {});
        let shown = mirror(&mut rt).expect("a mirrored caret");
        // It is in the formatted pane, on the caret's line.
        let line = rt.text_line("note-editor", at).unwrap().rect;
        assert!(
            (line[1]..line[1] + line[3]).contains(&shown.1) && shown.0 >= line[0] - 1.0,
            "{at}: {shown:?} on {line:?}"
        );
        if let Some(before) = before {
            assert!(
                shown.1 > before.1 || shown.0 > before.0,
                "{at}: {shown:?} after {before:?}"
            );
        }
        before = Some(shown);
    }
    assert_eq!(rt.state.editor(), "note-source", "focus stays put");
    assert!(rt.state.notes[0].edit.focused);

    // It follows the focus to the other pane.
    press(&mut rt, "note-editor", 0);
    let shown = mirror(&mut rt).expect("a mirrored caret");
    let [x, _, w, _] = rt.state.panes.places[1].rect.get();
    assert!((x..x + w).contains(&shown.0), "in the source pane");

    // A selection has none, and neither does a view without the second pane.
    rt.state.notes[0].edit.set_selection(0, 5);
    rt.update(|_: &mut State, _| {});
    assert!(mirror(&mut rt).is_none());
    rt.state.notes[0].edit.set_caret(3);
    rt.click("preview-toggle");
    assert!(mirror(&mut rt).is_none());
}

#[test]
fn the_mirrored_caret_leaves_with_the_keyboard_and_scrolls_nothing() {
    let note = long_note();
    let mut rt = runtime(&[("a.md", &note)], View::Beside);
    rt.state.ui.prefs.editor.sync_scroll = false;
    press(&mut rt, "note-source", 0);
    assert!(mirror(&mut rt).is_some());
    wheel(&mut rt, "document", 2000.0);
    let there = offset(&rt, "document");
    rt.state.notes[0].edit.set_caret(2);
    rt.update(|_: &mut State, _| {});
    mirror(&mut rt);
    assert_eq!(offset(&rt, "document"), there, "it scrolls nothing");

    key(&mut rt, Key::Command('p'), Mods::CMD);
    assert!(mirror(&mut rt).is_none(), "the palette has the keyboard");
    key(&mut rt, Key::Escape, Mods::default());
    assert!(mirror(&mut rt).is_some());

    rt.window_focus(false);
    assert!(mirror(&mut rt).is_none(), "another window has the keyboard");
    rt.window_focus(true);
    assert!(mirror(&mut rt).is_some());
}

/// Where the column `key` is drawn after each of `frames` more frames.
fn lefts(rt: &mut Runtime<State>, key: &str, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|_| {
            rt.frame(DT);
            let found = rt.elements().into_iter().find(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k == key || k.ends_with(&format!("/{key}")))
            });
            found.map(|e| e.rect[0]).unwrap()
        })
        .collect()
}

#[test]
fn panes_slide_between_views_without_overshoot() {
    let mut rt = runtime(&[("a.md", "# One\n\ntwo\n")], View::Normal);
    rt.click("t-note-0");
    for _ in 0..30 {
        rt.frame(DT);
    }
    let [page, _, width, _] = rt.state.panes.drag.page.get();
    for (button, pane, from) in [
        // The source comes in from the left as the formatted text moves right.
        ("beside-toggle", "document-source", -width / 2.0),
        ("source-toggle", "document", 0.0),
        // The formatted text comes back from off the right.
        ("preview-toggle", "document", width),
    ] {
        rt.click(button);
        let path = lefts(&mut rt, pane, 40);
        let end = *path.last().unwrap() - page;
        assert!(end.abs() < 1.0, "{button}: ends at {end}");
        let started = path[0] - page;
        if from == 0.0 {
            assert!(
                path.iter().all(|x| (x - page).abs() < 1.0),
                "{button}: {path:?}"
            );
            continue;
        }
        assert!(
            started * from > 0.0 && started.abs() > from.abs() * 0.5,
            "{button}: starts at {started} of {from}"
        );
        // Straight home, and there in about the pane's time.
        assert!(
            path.windows(2)
                .all(|w| (w[1] - page).abs() <= (w[0] - page).abs() + 0.01),
            "{button}: {path:?}"
        );
        assert!((path[18] - page).abs() < 1.0, "{button}: {path:?}");
    }
    rt.click("note-editor");
    assert_eq!(rt.state.editor(), "note-editor");
}

#[test]
fn reduced_motion_changes_views_at_once() {
    let mut rt = runtime(&[("a.md", "# One\n\ntwo\n")], View::Normal);
    rt.set_system_reduced_motion(true);
    rt.click("t-note-0");
    for _ in 0..30 {
        rt.frame(DT);
    }
    let [page, ..] = rt.state.panes.drag.page.get();
    for (button, pane) in [
        ("beside-toggle", "document-source"),
        ("preview-toggle", "document"),
    ] {
        rt.click(button);
        let path = lefts(&mut rt, pane, 3);
        assert!(path.iter().all(|x| (x - page).abs() < 1.0), "{path:?}");
    }
}

#[test]
fn changing_the_view_keeps_the_reading_place() {
    let note = long_note();
    let mut rt = runtime(&[("a.md", &note)], View::Normal);
    rt.click("t-note-0");
    for _ in 0..30 {
        rt.frame(DT);
    }
    // The caret is at the end of the note, and the top of the note is on screen.
    let (x, y) = rt.find("document").unwrap();
    for _ in 0..3 {
        rt.wheel(x, y, 100_000.0);
        for _ in 0..60 {
            rt.frame(DT);
        }
    }
    assert_eq!(offset(&rt, "document"), 0.0);
    for button in ["beside-toggle", "source-toggle", "preview-toggle"] {
        rt.click(button);
        for _ in 0..60 {
            rt.frame(DT);
        }
        assert_eq!(offset(&rt, "document"), 0.0, "{button}");
    }
    // Going to the caret still shows it.
    rt.ime(Ime::Commit("x".into()));
    for _ in 0..60 {
        rt.frame(DT);
    }
    assert!(offset(&rt, "document") > 1000.0);
}

/// The box of the element keyed `key`, or whose key path ends with it.
fn boxes(rt: &mut Runtime<State>, key: &str) -> Vec<[f32; 4]> {
    let path = format!("/{key}");
    let found = rt.elements().into_iter();
    found
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k == key || k.ends_with(&path))
        })
        .map(|e| e.rect)
        .collect()
}

#[test]
fn a_press_on_a_sides_margin_gives_it_the_keyboard() {
    let notes = [("a.md", "# A"), ("b.md", "# B")];
    let mut rt = runtime(&notes, View::Normal);
    rt.click("t-note-0");
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(1), tx));
    for _ in 0..30 {
        rt.frame(DT);
    }
    let margin = |rt: &mut Runtime<State>, column: &str| {
        let [x, y, _, h] = boxes(rt, column)[0];
        (x + 20.0, y + h - 60.0)
    };
    let (left, right) = (margin(&mut rt, "left"), margin(&mut rt, "right"));
    for (at, side, note) in [
        (left, Side::Left, 0),
        (right, Side::Right, 1),
        (left, Side::Left, 0),
    ] {
        rt.pointer_down(at.0, at.1);
        rt.frame(DT);
        rt.pointer_up(at.0, at.1);
        for _ in 0..3 {
            rt.frame(DT);
        }
        assert_eq!(rt.state.side(), side);
        let before = rt.state.notes[note].edit.text.len();
        rt.ime(Ime::Commit("!".into()));
        rt.frame(DT);
        assert_eq!(rt.state.notes[note].edit.text.len(), before + 1, "{at:?}");
    }
}

#[test]
fn a_narrow_window_shows_only_the_side_in_use() {
    let notes = [("a.md", "# A"), ("b.md", "# B")];
    let mut state = State::load(None).unwrap();
    for (title, text) in notes {
        state.add(title.into(), Origin::Draft, text.into());
    }
    let mut rt = app(state).headless_runtime((680.0, 600.0), Env::new(true, 2.0));
    for _ in 0..5 {
        rt.frame(DT);
    }
    rt.update(|s: &mut State, tx| s.select_tab("note-0", tx));
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(1), tx));
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert!(rt.find("note-editor-right").is_some() && rt.find("note-editor").is_none());
    rt.click("t-note-0");
    rt.frame(DT);
    assert!(rt.find("note-editor").is_some() && rt.find("note-editor-right").is_none());
}

#[test]
fn split_divider_drag_keyboard_and_focus() {
    let mut rt = paired();
    let (x, y) = rt.find("split-resizer").expect("split handle");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_move(x + 120.0, y);
    rt.frame(DT);
    rt.pointer_up(x + 120.0, y);
    for _ in 0..5 {
        rt.frame(DT);
    }
    let ratio = rt.state.panes.split.unwrap().ratio;
    assert!(ratio > 500, "dragged ratio: {ratio}");
    let left_width = rt.state.panes.side_rects.0[0].get()[2];
    let right_width = rt.state.panes.side_rects.0[1].get()[2];
    assert!(left_width > right_width);

    rt.update(|_: &mut State, tx| tx.focus("split-resizer", false));
    rt.frame(DT);
    key(&mut rt, Key::Home, Mods::NONE);
    assert!(rt.state.panes.split.unwrap().ratio < 500);
    key(&mut rt, Key::End, Mods::NONE);
    assert!(rt.state.panes.split.unwrap().ratio > 500);
    key(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(rt.state.panes.split.unwrap().ratio, 500);

    key(&mut rt, Key::Left, Mods::CMD | Mods::CTRL);
    rt.ime(Ime::Commit("left typed ".into()));
    rt.frame(DT);
    assert!(rt.state.notes[0].edit.text.contains("left typed "));
    key(&mut rt, Key::Right, Mods::CMD | Mods::CTRL);
    rt.ime(Ime::Commit("right typed ".into()));
    rt.frame(DT);
    assert!(rt.state.notes[1].edit.text.contains("right typed "));
}

#[test]
fn divider_handle_accepts_drags_on_both_sides_of_the_line() {
    for offset in [-4.0, 4.0] {
        let mut rt = paired();
        let (x, y) = rt.find("split-resizer").expect("split handle");
        rt.pointer_down(x + offset, y);
        rt.frame(DT);
        rt.pointer_move(x + offset + 80.0, y);
        rt.frame(DT);
        rt.pointer_up(x + offset + 80.0, y);
        rt.frame(DT);
        assert!(rt.state.panes.split.unwrap().ratio > 500, "offset {offset}");
    }
}

#[test]
fn split_ratio_survives_workspace_reload_and_legacy_data() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("workspace");
    let data = dir.path().join("tabs");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.md"), "Alpha").unwrap();
    std::fs::write(root.join("b.md"), "Bravo").unwrap();
    let launch = || {
        let mut state = State::load(None).unwrap();
        state.use_open_tabs(data.clone());
        state.open_workspace(&root).unwrap();
        let mut rt = app(state).headless_runtime(SIZE, Env::new(true, 2.0));
        for _ in 0..5 {
            rt.frame(DT);
        }
        rt
    };
    let mut rt = launch();
    rt.state.open_file(&root.join("a.md")).unwrap();
    rt.state.open_file(&root.join("b.md")).unwrap();
    rt.state.open_tab(Tab::Note(0));
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(1), tx));
    rt.state.remember_tabs(true);
    rt.state.open_tabs.writer.flush();
    for _ in 0..5 {
        rt.frame(DT);
    }
    let (x, y) = rt.find("split-resizer").expect("split handle");
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_move(x + 120.0, y);
    rt.frame(DT);
    let ratio = rt.state.panes.split.unwrap().ratio;
    assert!(ratio > 500);
    rt.pointer_up(x + 120.0, y);
    rt.frame(DT);
    rt.state.open_tabs.writer.flush();
    drop(rt);
    let rt = launch();
    assert_eq!(rt.state.panes.split.unwrap().ratio, ratio);
    drop(rt);

    let file = std::fs::read_dir(&data)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["splits"][0].as_object_mut().unwrap().remove("ratio");
    std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
    let rt = launch();
    assert_eq!(rt.state.panes.split.unwrap().ratio, 500);
    drop(rt);
    saved["splits"][0]["ratio"] = serde_json::json!("bad");
    std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
    let rt = launch();
    assert_eq!(rt.state.panes.split.unwrap().ratio, 500);
}

#[test]
fn uneven_split_closes_either_side_from_its_drawn_width() {
    for side in [Side::Left, Side::Right] {
        let mut rt = paired();
        rt.state.panes.split.as_mut().unwrap().ratio = 700;
        for _ in 0..5 {
            rt.frame(DT);
        }
        let drop_side = if side == Side::Left {
            Side::Right
        } else {
            Side::Left
        };
        let width = rt.state.panes.side_rects.0[drop_side as usize].get()[2];
        rt.update(move |s: &mut State, tx| {
            s.focus_split_side(side, tx);
            s.close_split(tx);
        });
        assert!((rt.state.panes.closing.as_ref().unwrap().width - width).abs() < 1.0);
        for _ in 0..60 {
            rt.frame(DT);
        }
        assert!(rt.state.panes.closing.is_none());
        assert!(rt.state.panes.split.is_none());
    }
}

#[test]
fn scroll_through_the_clear_space_beside_the_word_count() {
    let text = "Line of text.\n".repeat(100) + "Last line";
    for view in [View::Normal, View::Source, View::Beside] {
        let mut rt = runtime(&[("Long.md", &text)], view);
        let (_, meter_y) = rt.find("word-count").unwrap();
        let [x, y, w, h] = rt.state.panes.places[0].rect.get();
        assert_eq!(y + h, SIZE.1, "{view:?}");
        // Clicking the clear bottom strip beside the word count still reaches the editor.
        let px = x + w / 2.0;
        rt.update(|_, tx| tx.blur());
        rt.frame(DT);
        assert!(!rt.state.notes[0].edit.focused, "{view:?}");
        rt.pointer_move(px, meter_y);
        rt.pointer_down(px, meter_y);
        rt.frame(DT);
        rt.pointer_up(px, meter_y);
        rt.frame(DT);
        assert!(rt.state.notes[0].edit.focused, "{view:?}");
        // A wheel gesture over the clear part of the last row reaches the note.
        rt.wheel(px, meter_y, -10_000.0);
        for _ in 0..60 {
            rt.frame(DT);
        }
        assert!(offset(&rt, "document") > 0.0);
        let at = text.find("Last line").unwrap();
        let [_, top, _, height] = rt.text_line(rt.state.editor(), at).unwrap().rect;
        assert!(
            top + height <= SIZE.1 - metrics::STATUS_BAR_HEIGHT,
            "{view:?}"
        );
    }
}
