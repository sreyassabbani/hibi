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
    assert!(
        out.len() > 16_000,
        "fixture should exceed the long threshold"
    );
    out
}

fn runtime(source: &str) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.samples();
    let note = &mut state.notes[0];
    note.edit = TextEdit::new(source).into();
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
    note.edit = TextEdit::new(&source).into();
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
    note.edit = TextEdit::new(&source).into();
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
        preview.hits.iter().any(|hit| hit.action
            == crate::preview::Action::Url("https://example.org/0".into())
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

/// Finding what shows asks Rune where text is after each layout. Asking must not draw again.
#[test]
fn a_keystroke_draws_a_long_note_once() {
    let source = long_note();
    let mut rt = runtime(&source);
    focus_editor(&mut rt);
    for _ in 0..10 {
        rt.frame(DT);
    }
    for _ in 0..3 {
        let before = rt.present_view_commits();
        rt.ime(Ime::Commit("a".into()));
        for _ in 0..4 {
            rt.frame(DT);
        }
        assert_eq!(rt.present_view_commits() - before, 1);
    }
}

/// Long blocks of every kind whose hidden syntax changes how many lines they take.
fn varied_note() -> String {
    let mut out = String::new();
    for i in 0..24 {
        let path = "a-rather-long-path-segment/".repeat(1 + i % 4);
        out.push_str(&format!(
            "## Section {i} with *emphasis* and [a link](https://example.org/{path}) in a heading that wraps\n\n\
             Paragraph {i} wraps over several lines with **bold words**, `inline code`, ~~struck text~~, ==marked text== 🌱, \
             [one link](https://example.org/{path}{i}), [[Note {i}|an alias]] and [another](https://example.org/{path}) before it ends.\n\n\
             - a [link](https://example.org/{path}) in a bullet that is long enough to wrap onto a second line here\n\
             - [ ] an open task\n  1. a nested step with **weight** 👩‍🌾\n\n\
             > A quote with a [link](https://example.org/{path}{path}) that wraps when its address shows.\n> Second line.\n\n\
             ```rust\nfn example_{i}() -> usize {{ {i} }}\n```\n\n\
             | plant | days |\n| :--- | ---: |\n| **basil** | {i} |\n\n---\n\n"
        ));
    }
    out
}

fn varied_runtime(source: &str, size: (f32, f32), whole: bool) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.samples();
    state.viewports.1.set(whole);
    let note = &mut state.notes[0];
    note.edit = TextEdit::new(source).into();
    note.edit.set_caret(0);
    note.reparse(&state.parser);
    let mut rt = app(state).headless_runtime(size, Env::new(false, 2.0));
    settle_frames(&mut rt);
    rt
}

fn settle_frames(rt: &mut Runtime<State>) {
    for _ in 0..40 {
        rt.frame(DT);
    }
}

fn document(rt: &Runtime<State>) -> (f64, [f32; 4]) {
    (
        rt.scroll_offset_f64("document").unwrap().1,
        rt.elements()
            .iter()
            .find(|el| el.key.as_deref() == Some("document"))
            .expect("the column")
            .rect,
    )
}

/// Scrolls both to the same place and checks that every line on screen is where the whole
/// decoration puts it.
fn assert_same(part: &mut Runtime<State>, whole: &mut Runtime<State>, dy: f32, when: &str) {
    for rt in [&mut *part, &mut *whole] {
        let [x, y, w, h] = document(rt).1;
        rt.wheel(x + w / 2.0, y + h / 2.0, dy);
        settle_frames(rt);
    }
    let ((offset, column), (expected, _)) = (document(part), document(whole));
    assert!(
        (offset - expected).abs() <= 1.0,
        "{when}: scrolled to {offset}, not {expected}"
    );
    let source = whole.state.notes[0].edit.text.clone();
    assert_eq!(part.state.notes[0].edit.text, source, "{when}");
    let starts = std::iter::once(0).chain(source.match_indices('\n').map(|(i, _)| i + 1));
    let mut compared = 0;
    for at in starts {
        let Some(line) = whole.text_line("note-editor", at) else {
            continue;
        };
        let [_, y, _, h] = line.rect;
        if y + h < column[1] || y > column[1] + column[3] {
            continue;
        }
        let other = part.text_line("note-editor", at).unwrap();
        for (a, b) in line.rect.into_iter().zip(other.rect) {
            assert!(
                (a - b).abs() <= 1.0,
                "{when}: line at byte {at} is at {:?}, not {:?}",
                other.rect,
                line.rect
            );
        }
        compared += 1;
    }
    assert!(compared > 3, "{when}: compared only {compared} lines");
}

/// A long note drawn in part must be laid out as it would be drawn whole.
#[test]
fn long_note_lines_are_where_the_whole_note_puts_them() {
    let source = varied_note();
    assert!(crate::preview::long(source.len()));
    for size in [(760.0, 640.0), (1050.0, 720.0), (1500.0, 900.0)] {
        let part = &mut varied_runtime(&source, size, false);
        let whole = &mut varied_runtime(&source, size, true);
        assert_same(part, whole, 0.0, &format!("{size:?} at the top"));
        // Slowly, then in leaps, to the end and back.
        for dy in [-200.0, -200.0, -3000.0, -5000.0, -1e7, 700.0, 4000.0] {
            assert_same(part, whole, dy, &format!("{size:?} wheeled by {dy}"));
        }
        let middle = source.find("Paragraph 12").unwrap();
        for rt in [&mut *part, &mut *whole] {
            rt.click("note-editor");
            rt.state.notes[0].edit.set_caret(middle);
            rt.update(|_: &mut State, _| {});
            settle_frames(rt);
            rt.ime(Ime::Commit("typed ".into()));
            settle_frames(rt);
        }
        assert_same(part, whole, 0.0, &format!("{size:?} after typing"));
        for rt in [&mut *part, &mut *whole] {
            rt.key(KeyEvent::from(Key::Down));
            settle_frames(rt);
        }
        assert_same(
            part,
            whole,
            -2500.0,
            &format!("{size:?} after the arrow key"),
        );
    }
}

/// Checkboxes come from the editor's family list, so a long list of tasks wraps the same drawn in
/// part as drawn whole, through fast scrolling and toggling.
#[test]
fn a_long_task_list_stays_in_place_while_scrolling_and_toggling() {
    let mut source = String::new();
    for i in 0..150 {
        let words = "word ".repeat(10 + i % 17);
        let mark = if i % 3 == 0 { 'x' } else { ' ' };
        source.push_str(&format!("- [{mark}] task_{i:03} {words}end\n"));
        if i % 20 == 19 {
            source.push_str(&format!("\n# Heading {i} with *tracking*\n\n"));
        }
    }
    assert!(crate::preview::long(source.len()));
    let part = &mut varied_runtime(&source, (760.0, 640.0), false);
    let whole = &mut varied_runtime(&source, (760.0, 640.0), true);
    for dy in [0.0, -6000.0, -1e7, 9000.0, 1e7] {
        assert_same(part, whole, dy, &format!("wheeled by {dy}"));
    }
    // Click the first box, which flips it, then look far away and back.
    for rt in [&mut *part, &mut *whole] {
        let line = rt.text_line("note-editor", 0).expect("first line");
        let [x, y, _, h] = line.rect;
        for _ in 0..2 {
            let before = rt.state.notes[0].edit.text.clone();
            rt.pointer_move(x + 8.0, y + h / 2.0);
            rt.pointer_down(x + 8.0, y + h / 2.0);
            rt.pointer_up(x + 8.0, y + h / 2.0);
            settle_frames(rt);
            assert_ne!(
                rt.state.notes[0].edit.text, before,
                "the box was not clicked"
            );
        }
    }
    for dy in [-4000.0, -4000.0, 1e7] {
        assert_same(part, whole, dy, &format!("after toggling, wheeled by {dy}"));
    }
}

/// Headings far from view go without tracking where they can't wrap. Ones of every level and
/// length, around the width where they might, stay where the whole note puts them.
#[test]
fn headings_without_tracking_stay_in_place() {
    let mut source = String::new();
    for i in 0..90 {
        let level = "#".repeat(1 + i % 6);
        // The widest glyphs, from a couple to a full line and more.
        let wide = "W@% M ".repeat(1 + i % 13);
        let narrow = "il. ".repeat(2 + i % 37);
        source.push_str(&format!("{level} {wide}\n\n{level} {narrow}end\n\n"));
        source.push_str(&format!(
            "{level} `code` `chips` {i}\n\n> {level} {narrow}\n\n"
        ));
        source.push_str("Some prose between the headings, long enough to wrap once or so.\n\n");
    }
    assert!(crate::preview::long(source.len()));
    for size in [(500.0, 640.0), (1050.0, 720.0), (1500.0, 900.0)] {
        let part = &mut varied_runtime(&source, size, false);
        let whole = &mut varied_runtime(&source, size, true);
        for dy in [0.0, -900.0, -4000.0, -9000.0, -1e7, 2500.0, 1e7] {
            assert_same(part, whole, dy, &format!("{size:?} wheeled by {dy}"));
        }
    }
}

/// Lines with formulas become spacers far from view once measured, like tables.
#[test]
fn math_lines_off_screen_keep_their_height() {
    let source: String = (0..200)
        .map(|i| {
            let words = "Words that fill a line. ".repeat(1 + i % 7);
            format!(
                "{words}Then $\\frac{{x_{}}}{{2}}$ and $y^2$.\n\n## Part {i} $z$\n\n",
                i % 3
            )
        })
        .collect();
    assert!(crate::preview::long(source.len()));
    let part = &mut varied_runtime(&source, (1050.0, 720.0), false);
    let whole = &mut varied_runtime(&source, (1050.0, 720.0), true);
    let lines = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .filter(|el| {
                el.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("math-line-"))
            })
            .count()
    };
    // The formulas are set on a worker. Wait until the whole note has all of them.
    let started = std::time::Instant::now();
    while lines(whole) < 399 && started.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        part.frame(DT);
        whole.frame(DT);
    }
    for rt in [&mut *part, &mut *whole] {
        rt.update(|_: &mut State, _| {});
        settle_frames(rt);
    }
    // All but the one that holds the caret.
    assert_eq!(lines(whole), 399);
    assert!(lines(part) < 100, "{} lines mounted", lines(part));
    for dy in [0.0, -2500.0, -6000.0, -1e7, 3000.0, 1e7] {
        assert_same(part, whole, dy, &format!("wheeled by {dy}"));
    }
}

/// Tables off screen become spacers as soon as they have been measured, without a scroll.
#[test]
fn tables_off_screen_are_mounted_only_to_be_measured() {
    let source: String = (0..80)
        .map(|i| {
            let words = "Words that fill a line. ".repeat(8);
            format!("{words}\n\n| plant | days |\n| :--- | ---: |\n| **basil** | {i} |\n\n")
        })
        .collect();
    assert!(crate::preview::long(source.len()));
    let mounted =
        |rt: &Runtime<State>| rt.elements().iter().filter(|el| el.role == "table").count();
    let part = &mut varied_runtime(&source, (1050.0, 720.0), false);
    let whole = &mut varied_runtime(&source, (1050.0, 720.0), true);
    assert_eq!(mounted(whole), 80);
    // The first build has to measure them, so the next one is the first without.
    for size in [(1050.0, 720.0), (700.0, 720.0), (1300.0, 800.0)] {
        for rt in [&mut *part, &mut *whole] {
            rt.set_viewport(size, 2.0);
            settle_frames(rt);
            rt.update(|_: &mut State, _| {});
            settle_frames(rt);
        }
        let count = mounted(part);
        assert!(count < 20, "{size:?}: {count} tables mounted");
        assert_same(part, whole, 0.0, &format!("{size:?}"));
        assert_same(part, whole, -2500.0, &format!("{size:?} scrolled"));
        assert_same(part, whole, 1e7, &format!("{size:?} back at the top"));
    }
}

/// Tables, among the widgets a long note measures, around the middle of the note.
fn table_note() -> String {
    let mut out = long_note();
    let middle = out.find("# Section 30").expect("middle section");
    out.insert_str(
        middle,
        "| name | a much longer description that wraps in a narrow window |\n| --- | --- |\n| one | alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron |\n\nBELOW_TABLE\n\n",
    );
    out
}

/// Where the tables were drawn, and which byte shows at points down the column.
fn placed(rt: &mut Runtime<State>) -> (Vec<(String, [f32; 4])>, Vec<Option<usize>>) {
    let tables: Vec<_> = rt
        .elements()
        .iter()
        .filter_map(|e| e.key.as_deref().map(str::to_owned))
        .filter(|key| key.starts_with("table-"))
        .map(|key| {
            let rect = rt.presented(&key).expect("table rect").0;
            (key, rect)
        })
        .collect();
    assert!(!tables.is_empty(), "the table is drawn");
    let shown = (100..700)
        .step_by(12)
        .map(|y| rt.text_offset_at("note-editor", 340.0, y as f32))
        .collect();
    (tables, shown)
}

fn at_the_table(whole: bool) -> Runtime<State> {
    let source = table_note();
    let mut rt = runtime(&source);
    rt.state.viewports.1.set(whole);
    let at = source.find("BELOW_TABLE").unwrap();
    rt.state.notes[0].edit.set_caret(at);
    focus_editor(&mut rt);
    rt.state.notes[0].edit.set_caret(at);
    for _ in 0..4 {
        rt.frame(DT);
    }
    rt
}

#[test]
fn typing_by_a_table_places_it_as_drawing_the_whole_note_does() {
    let (mut part, mut whole) = (at_the_table(false), at_the_table(true));
    for rt in [&mut part, &mut whole] {
        for _ in 0..3 {
            rt.ime(Ime::Commit("x".into()));
            rt.frame(DT);
        }
    }
    assert_eq!(placed(&mut part), placed(&mut whole));
}

#[test]
fn a_resize_measures_tables_again_in_the_same_frame() {
    let (mut part, mut whole) = (at_the_table(false), at_the_table(true));
    for rt in [&mut part, &mut whole] {
        rt.ime(Ime::Commit("x".into()));
        rt.frame(DT);
        rt.set_viewport((620.0, 720.0), 2.0);
        rt.frame(DT);
    }
    assert_eq!(placed(&mut part), placed(&mut whole));
    for rt in [&mut part, &mut whole] {
        rt.ime(Ime::Commit("x".into()));
        rt.frame(DT);
    }
    assert_eq!(placed(&mut part), placed(&mut whole));
}
