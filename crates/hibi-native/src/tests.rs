mod workspace;

use super::*;
use crate::panes::View;
use crate::preview::Preview;
use crate::session::{DEMO, READING, Tab};
use hibi_theme::metrics;
use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};
use std::time::Instant;

const DT: f64 = 1.0 / 60.0;

fn runtime(state: State) -> Runtime<State> {
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

#[test]
fn quitting_checks_closed_drafts_and_cancel_keeps_them_recoverable() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    rt.ime(Ime::Commit("Keep me".into()));
    rt.frame(DT);
    command(&mut rt, 'w');
    assert_eq!(rt.request_close(), CloseResponse::Defer);
    rt.frame(DT);
    rt.click("cancel-quit");
    rt.click("file-0");
    assert_eq!(rt.state.notes[0].edit.text, "Keep me");
    command(&mut rt, 'z');
    assert_eq!(rt.request_close(), CloseResponse::Close);
}

/// Where the sidebar's one shared highlight is, and its fill.
fn highlight(rt: &Runtime<State>) -> ([f32; 4], Option<Color>) {
    let elements = rt.elements();
    let mut found = elements
        .iter()
        .filter(|e| e.key.as_deref() == Some(sidebar::SELECTION));
    let one = found.next().expect("a selected row");
    assert!(found.next().is_none(), "only one row is highlighted");
    (one.rect, one.effective_fill)
}

fn samples() -> Runtime<State> {
    let mut rt = runtime(State::load(None).unwrap());
    rt.click("samples");
    rt
}

fn command(rt: &mut Runtime<State>, key: char) {
    rt.key(KeyEvent {
        key: Key::Command(key),
        mods: Mods::CMD,
    });
    rt.frame(DT);
}

fn settle(rt: &mut Runtime<State>) {
    rt.settle_all();
    rt.frame(DT);
}

/// Opens every closed day in History's list, each by its chevron.
pub(crate) fn open_days(rt: &mut Runtime<State>) {
    loop {
        let closed = rt
            .elements()
            .into_iter()
            .filter(|e| e.expanded == Some(false))
            .filter_map(|e| e.key)
            .find(|key| key.starts_with("history-day-"));
        let Some(day) = closed else { break };
        rt.click(&day.replacen("history-day-", "history-chevron-", 1));
        settle(rt);
    }
}

#[test]
fn open_only_selected_files_and_preserve_buffers_on_close_and_reopen() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/architecture.md");
    let original = std::fs::read_to_string(&path).unwrap();
    let mut rt = runtime(State::load(None).unwrap());
    assert!(rt.state.tabs.is_empty() && rt.state.notes.is_empty());
    assert_eq!(rt.state.ui.scheme(true).id, "catppuccin-frappe");
    command(&mut rt, 't');
    assert!(matches!(rt.state.active, Some(Tab::Blank(_))));
    command(&mut rt, 'o');
    assert!(rt.file_dialog_multiple());
    rt.resolve_file_dialog_files(None).unwrap();
    rt.frame(DT);
    assert_eq!(rt.state.tabs.len(), 1);
    rt.click("welcome-open");
    rt.resolve_file_dialog_files(Some(vec![path.clone(), path.canonicalize().unwrap()]))
        .unwrap();
    rt.frame(DT);
    assert_eq!(rt.state.tabs, [Tab::Note(0)]);
    assert_eq!(rt.state.notes.len(), 1);
    assert_eq!(rt.state.notes[0].edit.text, original);
    rt.ime(Ime::Commit("hello".into()));
    rt.frame(DT);
    let edited = rt.state.notes[0].edit.text.clone();
    assert_ne!(edited, original);

    command(&mut rt, 'w');
    assert_eq!(rt.state.active, None);
    assert!(rt.find("welcome").is_some());
    rt.click("file-0");
    assert_eq!(rt.state.notes[0].edit.text, edited);
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, original);
    assert_eq!(std::fs::read_to_string(path).unwrap(), original);
}

#[test]
fn close_and_cycle_tabs_from_the_focused_editor() {
    let mut rt = samples();
    rt.click("new-tab");
    assert!(matches!(rt.state.active, Some(Tab::Blank(_))));
    command(&mut rt, 'n');
    assert_eq!(rt.state.tabs, [Tab::Note(0), Tab::Note(1), Tab::Note(2)]);
    rt.ime(Ime::Commit("draft".into()));
    rt.frame(DT);
    assert_eq!(rt.state.notes[2].edit.text, "draft");

    for (key, i) in [(Key::Right, 0), (Key::Left, 2)] {
        rt.key(KeyEvent {
            key,
            mods: Mods::CMD | Mods::ALT,
        });
        rt.frame(DT);
        assert_eq!(rt.state.active_note(), Some(i));
    }

    rt.click("t-note-0/close");
    assert_eq!(rt.state.active_note(), Some(2));
    assert_eq!(rt.state.tabs, [Tab::Note(1), Tab::Note(2)]);
    command(&mut rt, 'w');
    assert_eq!(rt.state.active_note(), Some(1));
    command(&mut rt, 'w');
    assert!(rt.state.tabs.is_empty());
    rt.click("file-2");
    assert_eq!(rt.state.active_note(), Some(2));
    assert_eq!(rt.state.notes[2].edit.text, "draft");
    command(&mut rt, 't');
    rt.click("file-2");
    assert_eq!(rt.state.tabs, [Tab::Note(2)]);
}

#[test]
fn narrow_window_reveals_new_tabs_and_sidebar_selections() {
    let mut rt =
        app(State::load(None).unwrap()).headless_runtime((640.0, 420.0), Env::new(false, 2.0));
    rt.frame(0.0);
    for _ in 0..6 {
        command(&mut rt, 'n');
        settle(&mut rt);
    }
    for i in [5, 0, 4] {
        if i != 5 {
            rt.click(&format!("file-{i}"));
            settle(&mut rt);
        }
        assert_eq!(rt.state.active_note(), Some(i));
        let close = format!("t-note-{i}/close");
        let (x, y) = rt.find(&close).unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert!(rt.try_click(&close).is_ok(), "close button for note {i}");
        assert!(
            !rt.state.tabs.contains(&Tab::Note(i)),
            "close button left note {i} open"
        );
    }
}

#[test]
fn selection_survives_hover_press_and_pointer_exit() {
    for id in [DEFAULT_THEME, DEFAULT_DARK, DEFAULT_LIGHT] {
        let mut state = State::load(None).unwrap();
        state.ui.forced = Some(id);
        state.samples();
        let mut rt = runtime(state);
        rt.click("file-1");
        let selected = color(hibi_theme::colorscheme(id).unwrap().colors.active);
        for target in ["file-1", "t-note-1"] {
            settle(&mut rt);
            let (x, y) = rt.find(target).unwrap();
            rt.pointer_move(x, y);
            for stage in ["hover", "press", "exit"] {
                if stage == "press" {
                    rt.pointer_down(x, y);
                } else if stage == "exit" {
                    rt.pointer_up(x, y);
                    rt.pointer_move(800.0, 400.0);
                }
                settle(&mut rt);
                let elements = rt.elements();
                let row = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some("file-1"))
                    .unwrap();
                let tab = elements
                    .iter()
                    .find(|e| e.path.ends_with("t-note-1/pill"))
                    .unwrap();
                assert_eq!(row.rect[0], 0.0);
                assert_eq!(row.rect[2], metrics::SIDEBAR_WIDTH);
                assert_eq!(row.radius, 0.0);
                assert_eq!(
                    highlight(&rt),
                    (row.rect, Some(selected)),
                    "{id} row {stage}"
                );
                // A current tab is its resting fill under a tint that comes to the selected colour.
                let theme = &hibi_theme::colorscheme(id).unwrap().colors;
                let tint = elements
                    .iter()
                    .find(|e| e.path.ends_with("t-note-1/tab-selection"))
                    .unwrap();
                assert_eq!(
                    (tab.effective_fill, tint.effective_fill),
                    (None, Some(ui::tab_tint(theme))),
                    "{id} tab {stage}"
                );
                let (under, over) = (ui::idle_tab(theme).0, ui::tab_tint(theme));
                let mixed = under.r + (over.r - under.r) * over.a;
                assert!(
                    (mixed - selected.r).abs() < 0.005,
                    "{id} {mixed} {selected:?}"
                );
            }
        }
    }
}

#[test]
fn sidebar_slides_over_a_painted_surface_and_stops_taking_input() {
    let mut rt = samples();
    settle(&mut rt);
    assert_eq!(rt.find("files-toggle").unwrap().1, TITLEBAR_HEIGHT / 2.0);
    rt.click("files-toggle");
    let mut moving = false;
    for _ in 0..20 {
        rt.frame(DT);
        let elements = rt.elements();
        let slot = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("sidebar-slot"))
            .unwrap();
        moving |= slot.rect[2] > 0.0 && slot.rect[2] < metrics::SIDEBAR_WIDTH;
        assert_eq!(slot.opacity, 1.0);
        assert_eq!(
            slot.effective_fill,
            Some(color(
                hibi_theme::colorscheme(DEFAULT_THEME)
                    .unwrap()
                    .colors
                    .sidebar
            ))
        );
    }
    assert!(moving);
    assert!(!rt.state.sidebar);
    assert!(rt.try_click("file-1").is_err());
    assert_eq!(rt.state.active_note(), Some(0));
    assert!(rt.find("files-toggle").unwrap().0 > 80.0);
    command(&mut rt, '/');
    rt.click("file-1");
    assert_eq!(rt.state.active_note(), Some(1));
}

#[test]
fn edits_follow_the_selected_note_across_source_and_preview() {
    let mut rt = samples();
    rt.click("t-note-1");
    rt.ime(Ime::Commit("é 🌿".into()));
    rt.frame(1.0 / 120.0);

    let edited = rt.state.notes[1].edit.text.clone();
    assert!(edited.contains("é 🌿"));
    assert_eq!(rt.state.notes[0].edit.text, DEMO);
    assert_eq!(
        rt.state.notes[1].nodes(),
        rt.state.parser.parse(&edited).unwrap()
    );

    rt.click("source-toggle");
    assert_eq!(rt.state.view_mode(), View::Source);
    rt.click("file-0");
    assert_eq!(rt.state.active_note(), Some(0));
    rt.click("t-note-1");
    rt.click("preview-toggle");
    assert_eq!(rt.state.view_mode(), View::Normal);
    assert_eq!(rt.state.notes[1].edit.text, edited);

    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: rune::Mods::CMD,
    });
    rt.frame(1.0 / 120.0);
    assert_eq!(rt.state.notes[1].edit.text, READING);
    assert_eq!(
        rt.state.notes[1].nodes(),
        rt.state.parser.parse(READING).unwrap()
    );

    rt.click("files-toggle");
    assert!(!rt.state.sidebar);
    assert!(rt.try_click("file-0").is_err());
}

#[test]
fn control_tab_cycles_tabs_and_back_returns_to_open_ones() {
    let mut rt = samples();
    let press = |rt: &mut Runtime<State>, key: Key, mods: Mods| {
        rt.key(KeyEvent { key, mods });
        rt.frame(DT);
    };
    let shift = Mods::CTRL | Mods::SHIFT;
    press(&mut rt, Key::Tab, Mods::CTRL);
    assert_eq!(rt.state.active_note(), Some(1));
    press(&mut rt, Key::Tab, Mods::CTRL);
    assert_eq!(rt.state.active_note(), Some(0));
    press(&mut rt, Key::Tab, shift);
    assert_eq!(rt.state.active_note(), Some(1));

    command(&mut rt, '[');
    assert_eq!(rt.state.active_note(), Some(0));
    command(&mut rt, ']');
    assert_eq!(rt.state.active_note(), Some(1));
    // Closing the shown tab leaves nothing to go back to but tabs that are still open.
    command(&mut rt, 'w');
    assert_eq!(rt.state.active_note(), Some(0));
    command(&mut rt, '[');
    assert_eq!(rt.state.active_note(), Some(0));
    assert_eq!(rt.state.tabs, [Tab::Note(0)]);
}

#[test]
fn shift_enter_follows_the_link_under_the_caret_and_otherwise_breaks_the_line() {
    let mut rt = samples();
    rt.click("file-0");
    let shift_enter = KeyEvent {
        key: Key::Enter,
        mods: Mods::SHIFT,
    };
    let link = DEMO.find("[[Reading").unwrap() + 4;
    rt.state.notes[0].edit.set_caret(link);
    rt.key(shift_enter.clone());
    rt.frame(DT);
    assert_eq!(rt.state.active_note(), Some(1));
    rt.click("file-0");
    rt.state.notes[0].edit.set_caret(DEMO.len());
    rt.key(shift_enter);
    rt.frame(DT);
    assert!(rt.state.notes[0].edit.text.len() > DEMO.len());
}

#[test]
fn the_line_between_panes_reaches_the_bottom_with_and_without_the_bar() {
    let mut rt = samples();
    rt.update(|s: &mut State, tx| s.show_view(crate::panes::View::Beside, tx));
    for bar in [true, false] {
        rt.update(move |s: &mut State, _| s.ui.prefs.status_bar = bar);
        settle(&mut rt);
        assert_eq!(rt.find("statusbar").is_some(), bar);
        let elements = rt.elements();
        let line = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("pane-line"))
            .expect("a line between the panes");
        assert_eq!(line.rect[1] + line.rect[3], 720.0, "bar: {bar}");
    }
}

#[test]
fn every_icon_comes_from_lucide() {
    let g = crate::icons::GLYPHS;
    for icon in [
        g.check,
        g.check_small,
        g.chevron_down,
        g.chevron_up,
        g.caret_right,
        g.triangle_down,
        g.triangle_right,
        g.close,
        g.clear,
        g.copy,
        g.search,
        g.lock,
        g.eye,
        g.eye_off,
        g.circle_x,
        g.dash,
    ] {
        assert!(icon.name.starts_with("lucide-"), "{}", icon.name);
    }
    // Rune Kit names what kind of file it is; a renamed kind would fall back to the plain page.
    for (name, id) in [
        ("main.rs", "lucide-file-code"),
        ("budget.csv", "lucide-file-text"),
        ("photo.PNG", "lucide-file-image"),
        ("archive.zip", "lucide-file"),
    ] {
        assert_eq!(crate::icons::of_file(name).name, id, "{name}");
    }
}

#[test]
fn the_sidebar_reaches_the_bottom_and_the_bar_sits_under_the_page() {
    let mut rt = samples();
    settle(&mut rt);
    let rect = |rt: &Runtime<State>, key: &str| {
        let elements = rt.elements();
        let found = elements.iter().find(|e| e.key.as_deref() == Some(key));
        found.unwrap_or_else(|| panic!("no element {key}")).rect
    };
    let (sidebar, bar) = (rect(&rt, "sidebar-slot"), rect(&rt, "statusbar"));
    assert_eq!(sidebar[1] + sidebar[3], 720.0);
    assert_eq!(bar[0], sidebar[2]);
    assert!(rt.find("save-state").is_none() && rt.find("status-detail").is_none());
    // A failure still has somewhere to show when the bar is off.
    rt.update(|s: &mut State, _| {
        s.ui.prefs.status_bar = false;
        s.error = Some("Couldn’t save.".into());
    });
    rt.frame(DT);
    assert!(rt.find("status-detail").is_some());
}

#[test]
fn list_text_stays_put_when_the_caret_enters_its_line() {
    let mut rt = samples();
    let source = "- one\n  - nested item\n\n1. first\n1. second\n\nEnd\n";
    rt.update(move |s: &mut State, tx| {
        s.notes[0].edit = rune::TextEdit::new(source).into();
        let State { notes, parser, .. } = s;
        notes[0].reparse(parser);
        notes[0].edit.set_caret(source.len());
        tx.focus(EDITOR, false);
    });
    settle(&mut rt);
    let x = |rt: &Runtime<State>, word: &str| {
        let at = source.find(word).unwrap();
        let line = rt.text_line(EDITOR, at).unwrap();
        // Scan for where the word starts on its line.
        let y = line.rect[1] + line.rect[3] / 2.0;
        let mut x = line.rect[0];
        while rt.text_offset_at(EDITOR, x, y).is_none_or(|o| o <= at) && x < 700.0 {
            x += 0.25;
        }
        x
    };
    let words = ["nested", "second"];
    let before = words.map(|w| x(&rt, w));
    for (word, before) in words.into_iter().zip(before) {
        let at = source.find(word).unwrap();
        rt.update(move |s: &mut State, _| s.notes[0].edit.set_caret(at + 2));
        settle(&mut rt);
        let now = x(&rt, word);
        assert!(
            (now - before).abs() <= 1.0,
            "{word} moved from {before} to {now}"
        );
    }
}

#[test]
fn word_count_shortcut_toggles_the_gutter_and_opens_a_zen_dialog() {
    let mut rt = runtime(State::load(None).unwrap());
    rt.state.ui.prefs = crate::prefs::Prefs::load(None);
    command(&mut rt, 'n');
    rt.ime(Ime::Commit("one two".into()));
    settle(&mut rt);

    let count = |rt: &Runtime<State>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .and_then(|element| element.text)
    };
    let shortcut = |rt: &mut Runtime<State>| {
        rt.key(KeyEvent {
            key: Key::Command('c'),
            mods: Mods::CMD | Mods::SHIFT,
        });
        settle(rt);
    };
    assert_eq!(
        count(&rt, "word-count-label").as_deref(),
        Some("2 words · 7 characters")
    );
    for _ in 0..3 {
        rt.key(KeyEvent {
            key: Key::Left,
            mods: Mods::SHIFT,
        });
        rt.frame(DT);
    }
    assert_eq!(
        count(&rt, "word-count-label").as_deref(),
        Some("1 word · 3 characters")
    );
    shortcut(&mut rt);
    assert!(rt.find("word-count").is_none());
    shortcut(&mut rt);
    assert_eq!(
        count(&rt, "word-count-label").as_deref(),
        Some("1 word · 3 characters")
    );

    rt.update(State::toggle_zen);
    settle(&mut rt);
    shortcut(&mut rt);
    assert_eq!(
        count(&rt, "zen-word-count-label").as_deref(),
        Some("1 word · 3 characters")
    );
    assert!(rt.find("word-count").is_none());
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    assert!(rt.find("zen-word-count-label").is_none());
    assert!(rt.state.ui.prefs.status_bar);

    rt.key(KeyEvent {
        key: Key::Right,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    shortcut(&mut rt);
    assert_eq!(
        count(&rt, "zen-word-count-label").as_deref(),
        Some("2 words · 7 characters")
    );
}

#[test]
fn zen_mode_leaves_only_the_note_and_comes_back() {
    let mut rt = samples();
    rt.update(State::toggle_zen);
    settle(&mut rt);
    for hidden in ["toolbar", "sidebar-slot", "statusbar"] {
        assert!(rt.find(hidden).is_none(), "{hidden}");
    }
    assert!(rt.find(EDITOR).is_some());
    rt.click("exit-zen");
    settle(&mut rt);
    assert!(rt.find("toolbar").is_some() && rt.find("sidebar-slot").is_some());
}

#[test]
#[ignore = "manual timing sample, run in release mode with --nocapture"]
fn typing_cpu_sample() {
    let path = std::env::var_os("HIBI_NOTE");
    let mut state = State::load(path.as_deref().map(Path::new)).unwrap();
    state.samples();
    let note = &mut state.notes[0];
    let source = note.original.to_string();
    let middle = source
        .char_indices()
        .take_while(|(i, _)| *i <= source.len() / 2)
        .last()
        .map_or(0, |(i, _)| i);
    note.edit.set_caret(middle);
    note.edit.focused = true;

    if std::env::var_os("HIBI_BESIDE").is_some() {
        state.set_views(View::Beside);
    }
    let mut rt = runtime(state);
    rt.frame(0.0);
    let mut timings = Vec::new();
    let rounds = std::env::var("HIBI_ROUNDS").map_or(100, |n| n.parse().unwrap());
    for _ in 0..rounds {
        let started = Instant::now();
        rt.ime(Ime::Commit("a".into()));
        rt.frame(1.0 / 120.0);
        timings.push(started.elapsed());
        assert_eq!(rt.state.notes[0].edit.text.len(), source.len() + 1);
        let started = Instant::now();
        rt.key(KeyEvent::from(Key::Backspace));
        rt.frame(1.0 / 120.0);
        timings.push(started.elapsed());
        assert_eq!(rt.state.notes[0].edit.text, source);
    }
    timings.sort_unstable();
    println!(
        "{} bytes, {} edits, headless input + CPU frame p50 {:.2?}, p95 {:.2?}",
        source.len(),
        timings.len(),
        timings[timings.len() / 2],
        timings[timings.len() * 95 / 100]
    );
}

#[test]
#[ignore = "manual timing breakdown, run in release mode with --nocapture"]
fn editing_cost_breakdown() {
    let path = std::env::var_os("HIBI_NOTE");
    let mut state = State::load(path.as_deref().map(Path::new)).unwrap();
    state.samples();
    let text = state.notes[0].edit.text.clone();
    let time = |name: &str, run: &mut dyn FnMut()| {
        // The fastest run is the one other processes disturbed least.
        let best = (0..30)
            .map(|_| {
                let started = Instant::now();
                run();
                started.elapsed()
            })
            .min();
        println!("{name}: {:.2?}", best.unwrap_or_default());
    };
    let scheme = hibi_theme::colorscheme(DEFAULT_THEME).unwrap();
    time("parse", &mut || drop(state.parser.parse(&text)));
    let mut edited = text.clone();
    let middle = (0..=text.len() / 2)
        .rev()
        .find(|&i| text.is_char_boundary(i));
    time("parse after typing", &mut || {
        edited.insert(middle.unwrap(), 'a');
        drop(state.parser.parse(&edited));
    });
    time("preview", &mut || {
        drop(Preview::document(
            &state,
            0,
            true,
            &mut state.images.begin(),
            &scheme.colors,
        ))
    });
    let mut counter = status::Counter::default();
    time("count", &mut || {
        counter = status::Counter::default();
        counter.count(0, &text);
    });
    let mut rt = runtime(state);
    for _ in 0..30 {
        rt.frame(DT);
    }
    let mut turn = 0;
    time("rebuild without an edit", &mut || {
        turn += 1;
        rt.update(|s: &mut State, _| s.error = Some(turn.to_string()));
        rt.frame(DT);
    });
    let mut variant = |name: &str, change: fn(&mut State)| {
        rt.update(|s: &mut State, _| change(s));
        for _ in 0..30 {
            rt.frame(DT);
        }
        time(name, &mut || {
            turn += 1;
            rt.update(|s: &mut State, _| s.error = Some(turn.to_string()));
            rt.frame(DT);
        });
    };
    variant("  source view", |s| s.set_views(View::Source));
    variant("  side by side", |s| s.set_views(View::Beside));
    variant("  no spell check", |s| {
        s.set_views(View::Normal);
        s.ui.prefs.editor.spell_check = false;
    });
    variant("  plain text", |s| {
        s.notes[0].clear_preview();
    });
}

#[test]
fn a_grip_selects_its_block_and_drags_it() {
    let source = "# First\n\nSecond 🌿\n\nThird";
    let mut state = State::load(None).unwrap();
    state.add(
        "Blocks.md".into(),
        crate::session::Origin::Sample,
        source.into(),
    );
    let mut rt = runtime(state);
    let locate = |rt: &Runtime<State>, line: &str| {
        let at = rt.state.notes[0].edit.text.find(line).unwrap();
        rt.text_line(EDITOR, at).unwrap().rect
    };
    let grip = |rt: &mut Runtime<State>| {
        let [x, y, _, h] = locate(rt, "Second");
        rt.pointer_move(x + 12.0, y + h / 2.0);
        for _ in 0..5 {
            rt.frame(DT);
            if let Some(grip) = rt.find("block-grip") {
                return grip;
            }
        }
        panic!("a grip should appear beside the hovered block");
    };
    grip(&mut rt);
    // Clicking the grip marks the block, and both stay when the pointer moves on.
    rt.click("block-grip");
    settle(&mut rt);
    assert!(rt.find("block-selected").is_some());
    let [x, y, _, h] = locate(&rt, "Third");
    rt.pointer_move(x + 12.0, y + h / 2.0);
    for _ in 0..5 {
        rt.frame(DT);
    }
    assert!(rt.find("block-selected").is_some());
    assert!(rt.find("block-grip-selected").is_some());
    // A click in the text lets go.
    rt.pointer_down(x + 12.0, y + h / 2.0);
    rt.pointer_up(x + 12.0, y + h / 2.0);
    settle(&mut rt);
    assert!(rt.find("block-selected").is_none());
    assert_eq!(rt.state.notes[0].edit.text, source);

    let grip = grip(&mut rt);
    let [drop_x, drop_y, _, drop_h] = locate(&rt, "Third");
    rt.pointer_move(grip.0, grip.1);
    rt.frame(DT);
    rt.pointer_down(grip.0, grip.1);
    rt.frame(DT);
    rt.pointer_move(drop_x + 12.0, drop_y + drop_h * 0.75);
    for _ in 0..5 {
        rt.frame(DT);
        if rt.find("block-drop").is_some() {
            break;
        }
    }
    assert!(
        rt.find("block-drop").is_some(),
        "the insertion line appears"
    );
    rt.pointer_up(drop_x + 12.0, drop_y + drop_h * 0.75);
    for _ in 0..5 {
        rt.frame(DT);
        if rt.state.notes[0].edit.text != source {
            break;
        }
    }
    assert_eq!(rt.state.notes[0].edit.text, "# First\n\nThird\n\nSecond 🌿");
    assert!(rt.find("block-drop").is_none());
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, source);

    rt.click("source-toggle");
    settle(&mut rt);
    let [x, y, _, h] = locate(&rt, "Second");
    rt.pointer_move(x + 12.0, y + h / 2.0);
    rt.frame(DT);
    assert!(rt.find("block-grip").is_none());
}

#[test]
fn formatting_toolbar_shortcuts_and_link_dialog_share_undo() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    rt.ime(Ime::Commit("Oak 🌿".into()));
    rt.frame(DT);
    command(&mut rt, 'a');
    rt.click("format-bold");
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "**Oak 🌿**");
    command(&mut rt, 'b');
    assert_eq!(rt.state.notes[0].edit.text, "Oak 🌿");
    rt.click("format-link");
    settle(&mut rt);
    assert!(rt.find("link-address").is_some());
    rt.click("link-address");
    rt.ime(Ime::Commit("https://example.com/a b".into()));
    settle(&mut rt);
    rt.click("prompt-confirm");
    settle(&mut rt);
    assert_eq!(
        rt.state.notes[0].edit.text,
        "[Oak 🌿](https://example.com/a%20b)"
    );
    rt.click("format-undo");
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "Oak 🌿");
    rt.click("format-redo");
    settle(&mut rt);
    assert_eq!(
        rt.state.notes[0].edit.text,
        "[Oak 🌿](https://example.com/a%20b)"
    );
    rt.click("format-more");
    settle(&mut rt);
    assert!(rt.find("menu-table").is_some());
}

#[test]
fn slash_commands_work_by_key_and_pointer_without_leaving_the_editor() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    rt.ime(Ime::Commit("/h2".into()));
    settle(&mut rt);
    assert!(rt.find("slash-menu").is_some());
    rt.key(KeyEvent::from(Key::Enter));
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "## ");
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, "/h2");
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(rt.find("slash-menu").is_none());
    command(&mut rt, 'a');
    rt.ime(Ime::Commit("/code".into()));
    settle(&mut rt);
    assert!(rt.find("slash-code").is_some());
    rt.click("slash-code");
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "```\n\n```");
    rt.ime(Ime::Commit("/h2".into()));
    settle(&mut rt);
    assert!(rt.find("slash-menu").is_none());
    assert_eq!(rt.state.notes[0].edit.text, "```\n/h2\n```");
}

#[test]
fn frontmatter_inserts_above_existing_text_and_keeps_yaml_editable() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    rt.ime(Ime::Commit("Body with an emoji 🌿\n\n/frontmatter".into()));
    settle(&mut rt);
    assert!(rt.find("slash-frontmatter").is_some());
    rt.key(KeyEvent::from(Key::Enter));
    settle(&mut rt);
    assert_eq!(
        rt.state.notes[0].edit.text,
        "---\n{}\n---\n\nBody with an emoji 🌿\n\n"
    );
    rt.ime(Ime::Commit("title: Field notes # Keep the comment".into()));
    settle(&mut rt);
    let source = "---\ntitle: Field notes # Keep the comment\n---\n\nBody with an emoji 🌿\n\n";
    assert_eq!(rt.state.notes[0].edit.text, source);
    let body = source.find("Body").unwrap();
    let [x, y, _, h] = rt.text_line(EDITOR, body).unwrap().rect;
    rt.pointer_down(x + 5.0, y + h / 2.0);
    rt.pointer_up(x + 5.0, y + h / 2.0);
    settle(&mut rt);
    assert!(rt.find("frontmatter-properties").is_some());
    rt.click("frontmatter-properties");
    settle(&mut rt);
    assert!(rt.find("property-0").is_some());
    rt.click("properties-source");
    settle(&mut rt);
    assert!(rt.find("frontmatter-properties").is_none());
    assert_eq!(rt.state.notes[0].edit.focus, 4);
    assert_eq!(rt.state.notes[0].edit.text, source);
    command(&mut rt, 'z');
    assert!(rt.state.notes[0].edit.text.starts_with("---\n{}\n---"));
    command(&mut rt, 'z');
    assert_eq!(
        rt.state.notes[0].edit.text,
        "Body with an emoji 🌿\n\n/frontmatter"
    );
}

#[test]
fn vim_changes_words_and_uses_the_shared_undo_stack_only_in_source() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    rt.ime(Ime::Commit("hello world".into()));
    rt.update(|s: &mut State, tx| {
        s.ui.prefs.editor.keys = crate::prefs::Keybindings::Vim;
        s.show_view(crate::panes::View::Source, tx);
        s.notes[0].edit.set_caret(0);
        s.focus_active(tx);
    });
    settle(&mut rt);
    let press = |rt: &mut Runtime<State>, c: &str| {
        rt.key(KeyEvent::from(Key::Text(c.into())));
        settle(rt);
    };
    assert!(rt.find("vim-mode").is_some());
    for c in ["g", "g", "0", "c", "i", "w"] {
        press(&mut rt, c);
    }
    rt.ime(Ime::Commit("goodbye".into()));
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "goodbye world");
    press(&mut rt, "u");
    assert_eq!(rt.state.notes[0].edit.text, " world");
    press(&mut rt, "u");
    assert_eq!(rt.state.notes[0].edit.text, "hello world");
    press(&mut rt, ":");
    assert!(rt.find("vim-command").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(!rt.state.modal());
    rt.update(|s: &mut State, tx| {
        s.show_view(crate::panes::View::Normal, tx);
        s.focus_active(tx);
    });
    settle(&mut rt);
    assert!(rt.find("vim-mode").is_none());
    press(&mut rt, "i");
    assert_eq!(rt.state.notes[0].edit.text.matches('i').count(), 1);
}

#[test]
fn vim_substitution_honors_line_ranges_and_undoes_in_one_step() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    let original = "a/A a/a\r\na/a a/A\r\nA/a a/a";
    rt.update(|s: &mut State, tx| {
        s.notes[0].edit.replace_text_recorded(original);
        s.edited(0, tx);
        s.ui.prefs.editor.keys = crate::prefs::Keybindings::Vim;
        s.show_view(crate::panes::View::Source, tx);
        s.notes[0].edit.set_caret(0);
        s.focus_active(tx);
    });
    settle(&mut rt);
    let ex = |rt: &mut Runtime<State>, command: &str| {
        rt.key(KeyEvent::from(Key::Text(":".into())));
        settle(rt);
        assert!(rt.find("vim-command").is_some());
        rt.ime(Ime::Commit(command.into()));
        rt.key(KeyEvent::from(Key::Enter));
        settle(rt);
    };
    ex(&mut rt, r"2,$s/(a)\/a/[&:\1]/gi");
    assert_eq!(
        rt.state.notes[0].edit.text,
        "a/A a/a\r\n[a/a:a] [a/A:a]\r\n[A/a:A] [a/a:a]"
    );
    rt.key(KeyEvent::from(Key::Text("u".into())));
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, original);
    for key in ["g", "g"] {
        rt.key(KeyEvent::from(Key::Text(key.into())));
    }
    settle(&mut rt);
    ex(&mut rt, "s#a/A#one#");
    assert_eq!(rt.state.notes[0].edit.text, "one a/a\r\na/a a/A\r\nA/a a/a");
}

#[test]
fn typed_properties_preserve_yaml_comments_and_the_document_body() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    let source = "---\r\ncount: 3 # keep\r\ntags: [garden]\r\n---\r\n\r\nContent 🌿";
    rt.ime(Ime::Commit(source.into()));
    settle(&mut rt);
    let source = rt.state.notes[0].edit.text.clone();
    rt.click("frontmatter-properties");
    settle(&mut rt);
    assert!(rt.find("property-0").is_some());
    rt.click("property-0");
    settle(&mut rt);
    rt.click("properties-value");
    command(&mut rt, 'a');
    rt.ime(Ime::Commit("7".into()));
    settle(&mut rt);
    rt.click("properties-apply");
    settle(&mut rt);
    assert!(rt.state.properties.is_none());
    assert_eq!(
        rt.state.notes[0].edit.text,
        source.replace("count: 3", "count: 7")
    );
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, source);
}

#[test]
fn tab_titles_start_at_the_left() {
    let rt = samples();
    let elements = rt.elements();
    let tab = elements
        .iter()
        .find(|el| el.key.as_deref() == Some("t-note-0"))
        .expect("the first tab")
        .rect;
    let title = elements
        .iter()
        .find(|el| {
            el.key.as_deref() == Some("label")
                && (tab[0]..tab[0] + tab[2]).contains(&el.rect[0])
                && el.rect[1] < tab[1] + tab[3]
        })
        .expect("its title")
        .rect;
    let gap = title[0] - tab[0];
    assert!((8.0..16.0).contains(&gap), "{gap}");
}

#[test]
#[ignore = "release memory and latency probe"]
fn document_benchmark() {
    let dir = tempfile::tempdir().unwrap();
    let count: usize = std::env::var("HIBI_COUNT")
        .unwrap_or("100".into())
        .parse()
        .unwrap();
    let kb: usize = std::env::var("HIBI_KB")
        .unwrap_or("64".into())
        .parse()
        .unwrap();
    assert!(count > 0 && (1..=8192).contains(&kb));
    let paths: Vec<_> = (0..count)
        .map(|i| {
            let path = dir.path().join(format!("note-{i}.md"));
            std::fs::write(
                &path,
                format!(
                    "{:62}\n\n",
                    "A paragraph of **Markdown** with a [link](local.md)."
                )
                .repeat(kb * 16),
            )
            .unwrap();
            path
        })
        .collect();
    let mut rt = runtime(State::load(None).unwrap());
    let report = |phase: &str, rt: &Runtime<State>| {
        let bytes: usize = rt
            .state
            .notes
            .iter()
            .map(|n| {
                n.edit.resident().map_or(0, |e| e.text.capacity())
                    + n.tree.text.capacity()
                    + if n.original.shared(&n.tree.text) {
                        0
                    } else {
                        n.original.capacity()
                    }
            })
            .sum();
        let nodes: usize = rt
            .state
            .notes
            .iter()
            .filter_map(|n| n.nodes.get())
            .map(|nodes| nodes.capacity() * std::mem::size_of::<hibi_lezer_md::Span>())
            .sum();
        let mapped: usize = rt
            .state
            .notes
            .iter()
            .filter(|n| n.original.capacity() == 0)
            .map(|n| n.original.len())
            .sum();
        let rss = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        println!(
            "bench {count}x{kb}KiB {phase} text={bytes} nodes={nodes} mapped={mapped} rss_KiB={}",
            String::from_utf8_lossy(&rss.stdout).trim()
        );
    };
    report("empty", &rt);
    let start = Instant::now();
    command(&mut rt, 'o');
    rt.resolve_file_dialog_files(Some(paths)).unwrap();
    rt.frame(DT);
    assert_eq!(rt.state.tabs.len(), count);
    println!("open {:?}", start.elapsed());
    report("open", &rt);
    let mut times = Vec::new();
    for _ in 0..10 {
        let start = Instant::now();
        rt.ime(Ime::Commit("a".into()));
        rt.frame(DT);
        times.push(start.elapsed());
    }
    assert_eq!(rt.state.notes[count - 1].edit.text.len(), kb * 1024 + 10);
    times.sort();
    println!("edit median {:?}", times[5]);
    command(&mut rt, 'z');
    assert!(!rt.state.notes[count - 1].changed());
    for _ in 0..count {
        command(&mut rt, 'w');
    }
    settle(&mut rt);
    assert!(rt.state.tabs.is_empty());
    report("closed", &rt);
}

#[test]
#[ignore = "release latency probe for edits inside a paragraph"]
fn paragraph_edit_benchmark() {
    let kb: usize = std::env::var("HIBI_KB").map_or(1024, |n| n.parse().unwrap());
    let rounds: usize = std::env::var("HIBI_ROUNDS").map_or(31, |n| n.parse().unwrap());
    let paragraph = "A paragraph of **Markdown** with a [link](local.md) in it.\n\n";
    let source = paragraph.repeat(kb * 1024 / paragraph.len());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("note.md");
    std::fs::write(&path, &source).unwrap();
    let mut state = State::load(Some(&path)).unwrap();
    state.ui.prefs.autosave.enabled = false;
    let middle = source.len() / paragraph.len() / 2 * paragraph.len() + "A para".len();
    state.notes[0].edit.set_caret(middle);
    let mut rt = runtime(state);
    rt.update(|s: &mut State, tx| tx.focus(s.editor(), false));
    settle(&mut rt);
    let mut times: [Vec<std::time::Duration>; 4] = Default::default();
    let timed = |rt: &mut Runtime<State>, typed: Option<&str>| {
        let started = Instant::now();
        match typed {
            Some(typed) => rt.ime(Ime::Commit(typed.into())),
            None => rt.key(KeyEvent::from(Key::Backspace)),
        }
        rt.frame(DT);
        started.elapsed()
    };
    for _ in 0..rounds {
        times[0].push(timed(&mut rt, Some("a")));
        times[1].push(timed(&mut rt, None));
        times[2].push(timed(&mut rt, Some(" ")));
        timed(&mut rt, None);
        times[3].push(timed(&mut rt, Some("7")));
        timed(&mut rt, None);
        assert_eq!(rt.state.notes[0].edit.text, source);
    }
    for (name, mut times) in ["letter", "backspace", "space", "digit"]
        .into_iter()
        .zip(times)
    {
        times.sort();
        println!("bench {kb}KiB {name} {:.2?}", times[times.len() / 2]);
    }
}

#[test]
fn clean_files_release_layout_and_reopen_with_selection_and_undo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cold.md");
    let original = "One **bold** word.\n\nTwo 🌱\n";
    std::fs::write(&path, original).unwrap();
    let mut rt = runtime(State::load(Some(&path)).unwrap());
    settle(&mut rt);
    rt.update(|s: &mut State, tx| {
        s.notes[0].edit.set_caret(2);
        tx.focus(s.editor(), false);
    });
    rt.ime(Ime::Commit("hello".into()));
    rt.frame(DT);
    let edited = rt.state.notes[0].edit.text.clone();
    assert_eq!(edited, "Onhelloe **bold** word.\n\nTwo 🌱\n");
    assert_eq!(
        rt.state.notes[0].nodes(),
        rt.state.parser.parse(&edited).unwrap()
    );
    command(&mut rt, 's');
    settle(&mut rt);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
    command(&mut rt, 'w');
    settle(&mut rt);
    assert!(rt.find("welcome").is_some());
    let note = &rt.state.notes[0];
    assert!(!note.changed());
    assert!(note.nodes.get().is_none() && note.block_tree.get().is_none());
    assert!(note.edit.resident().is_none());
    assert!(note.original.shared(&note.tree.text));
    rt.click("file-0");
    settle(&mut rt);
    assert!(rt.find(EDITOR).is_some());
    assert_eq!(rt.state.notes[0].edit.focus, 7);
    assert_eq!(rt.state.notes[0].edit.text, edited);
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, original);
    command(&mut rt, 'w');
    assert!(rt.state.notes[0].changed());
    assert!(rt.state.notes[0].edit.resident().is_some());
}

#[test]
fn paged_note_survives_removal_and_detaches_on_edit() {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<_> = ["first.txt", "second.md", "last.md"]
        .map(|name| dir.path().join(name))
        .into();
    let text = "A **garden** 🌱\n\n".repeat(1024);
    std::fs::write(&paths[0], "x".repeat(crate::snapshot::BUDGET)).unwrap();
    std::fs::write(&paths[1], &text).unwrap();
    std::fs::write(&paths[2], "Last").unwrap();
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'o');
    rt.resolve_file_dialog_files(Some(paths.clone())).unwrap();
    settle(&mut rt);
    let note = &rt.state.notes[1];
    assert_eq!(note.original.capacity(), 0);
    assert!(note.edit.resident().is_none());
    std::fs::remove_file(&paths[1]).unwrap();
    rt.click("file-1");
    settle(&mut rt);
    assert!(rt.find(EDITOR).is_some());
    assert_eq!(rt.state.notes[1].edit.text, text);
    rt.ime(Ime::Commit("x".into()));
    rt.frame(DT);
    let note = &rt.state.notes[1];
    assert!(note.changed());
    assert_eq!(*note.original, text);
    assert_eq!(*note.tree.text, note.edit.text);
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[1].edit.text, text);
}

#[test]
fn typing_and_deleting_in_a_paragraph_reparses_only_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("typing.md");
    let original = "# Title\n\nA **bold** start\n\n- item\n";
    std::fs::write(&path, original).unwrap();
    let mut rt = runtime(State::load(Some(&path)).unwrap());
    rt.update(|s: &mut State, tx| {
        s.ui.prefs.autosave.enabled = false;
        s.notes[0]
            .edit
            .set_caret("# Title\n\nA **bold** start".len());
        tx.focus(s.editor(), false);
    });
    settle(&mut rt);
    // Each press changes the text, stays local and leaves what a full parse would.
    let check = |rt: &mut Runtime<State>, local: usize, what: &str| {
        rt.frame(DT);
        let note = &rt.state.notes[0];
        assert_eq!(note.local_parses, local, "{what}: {:?}", note.edit.text);
        assert_eq!(
            note.nodes(),
            rt.state.parser.parse(&note.edit.text).unwrap(),
            "{what}"
        );
    };
    let mut local = 0;
    for typed in [" ", "n", "o", "w", " ", "4", "2", ",", " ", "é", "🌱", "."] {
        rt.ime(Ime::Commit(typed.into()));
        local += 1;
        check(&mut rt, local, typed);
    }
    let paragraph = |rt: &Runtime<State>| {
        let text = &rt.state.notes[0].edit.text;
        text[9..text.find("\n\n- item").unwrap()].to_owned()
    };
    assert_eq!(paragraph(&rt), "A **bold** start now 42, é🌱.");
    for _ in 0..3 {
        rt.key(KeyEvent::from(Key::Backspace));
        local += 1;
        check(&mut rt, local, "backspace");
    }
    rt.key(KeyEvent::from(Key::Left));
    rt.key(KeyEvent::from(Key::Left));
    rt.key(KeyEvent::from(Key::Delete));
    local += 1;
    check(&mut rt, local, "delete");
    assert_eq!(paragraph(&rt), "A **bold** start now 42 ");
    // Type over a selection.
    for _ in 0..3 {
        rt.key(KeyEvent {
            key: Key::Left,
            mods: Mods::SHIFT,
        });
    }
    rt.ime(Ime::Commit("!".into()));
    local += 1;
    check(&mut rt, local, "replace a selection");
    assert_eq!(paragraph(&rt), "A **bold** start now! ");
    rt.key(KeyEvent::from(Key::Enter));
    local += 1;
    check(&mut rt, local, "enter");
    rt.ime(Ime::Commit("next".into()));
    local += 1;
    check(&mut rt, local, "after enter");
    // Undo parses the whole note, and typing afterwards is local again.
    let edited = rt.state.notes[0].edit.text.clone();
    command(&mut rt, 'z');
    check(&mut rt, local, "undo");
    assert_ne!(rt.state.notes[0].edit.text, edited);
    rt.ime(Ime::Commit("x".into()));
    local += 1;
    check(&mut rt, local, "after undo");
    for _ in 0..20 {
        command(&mut rt, 'z');
    }
    check(&mut rt, local, "undo everything");
    assert_eq!(rt.state.notes[0].edit.text, original);
}

#[test]
fn idle_tabs_are_filled_and_their_close_button_matches() {
    let mut rt = samples();
    rt.click("new-tab");
    settle(&mut rt);
    let (rest, hovered) = ui::idle_tab(&rt.state.ui.scheme(true).colors);
    assert_ne!(rest, hovered);
    // Painting layers can move a channel by a rounding step.
    let bytes = |c: Color| [c.r, c.g, c.b, c.a].map(|v| (v * 1000.0).round() as u16);
    let fill = |rt: &Runtime<State>, path: &str| {
        let elements = rt.elements();
        elements
            .iter()
            .find(|e| e.path.ends_with(path))
            .unwrap_or_else(|| panic!("{path}"))
            .effective_fill
            .map(bytes)
    };
    let (rest, hovered) = (bytes(rest), bytes(hovered));
    // The first tab is no longer the current one.
    assert_eq!(fill(&rt, "t-note-0"), Some(rest));
    let tab = rt
        .elements()
        .iter()
        .find(|e| e.path.ends_with("t-note-0"))
        .unwrap()
        .rect;
    rt.pointer_move(tab[0] + 10.0, tab[1] + tab[3] / 2.0);
    settle(&mut rt);
    assert_eq!(fill(&rt, "t-note-0"), Some(hovered));
    assert_eq!(fill(&rt, "t-note-0/pill/status"), None);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.path.contains("t-note-0/pill/status/ground"))
    );
}

#[test]
fn tabs_wipe_open_and_closed_with_the_new_tab_button_on_their_edge() {
    let mut rt = samples();
    // The room between the last tab and the button after it.
    let span = |rt: &Runtime<State>, key: &str| {
        let [x, _, width, _] = rt.presented(key).expect(key).0;
        (x, x + width)
    };
    let button = |rt: &Runtime<State>| span(rt, "new-tab").0;
    command(&mut rt, 't');
    settle(&mut rt);
    let first = format!("t-{}", rt.state.tabs[0].key());
    let last = format!("t-{}", rt.state.active.unwrap().key());
    let rest = button(&rt) - span(&rt, &last).1;

    let before = button(&rt);
    rt.click("new-tab");
    rt.frame(DT);
    rt.frame(DT);
    let during = button(&rt);
    settle(&mut rt);
    let after = button(&rt);
    assert!(
        before < during && during < after,
        "{before} {during} {after}"
    );

    // Closing the first tab slides the rest left. They and the button keep their spacing.
    rt.click(&first);
    settle(&mut rt);
    let last = format!("t-{}", rt.state.tabs.last().unwrap().key());
    command(&mut rt, 'w');
    for _ in 0..20 {
        rt.frame(DT);
        let room = button(&rt) - span(&rt, &last).1;
        assert!((room - rest).abs() < 1.0, "{room} {rest}");
    }
}

/// The link scene, with its tabs arrived.
fn linking() -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    crate::tab_motion::scene(&mut state);
    let mut rt = runtime(state);
    frames(&mut rt, 1.0);
    rt
}

/// Follows `target` from the current note as a ⌘ click does, with ⇧ to open it behind.
fn follow(rt: &mut Runtime<State>, target: &str, shift: bool) {
    let target = target.to_owned();
    rt.update(move |s: &mut State, tx| {
        s.motion.click = Some(shift);
        s.open_link(&target, tx);
    });
    for _ in 0..3 {
        rt.frame(DT);
    }
}

fn frames(rt: &mut Runtime<State>, seconds: f64) {
    for _ in 0..(seconds / DT) as usize {
        rt.frame(DT);
    }
}

fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.presented(key).expect(key).0
}

fn titles(rt: &Runtime<State>) -> Vec<String> {
    let s = &rt.state;
    s.tabs.iter().map(|&tab| s.tab_title(tab).0).collect()
}

#[test]
fn a_linked_tab_slides_out_next_to_the_tab_it_came_from() {
    let mut rt = linking();
    follow(&mut rt, "Garden plan", false);
    frames(&mut rt, 1.0);
    rt.click("t-note-0");
    frames(&mut rt, 1.0);
    follow(&mut rt, "Recipes", false);
    assert_eq!(
        titles(&rt),
        ["Index.md", "Garden plan.md", "Recipes.md", "Journal.md"]
    );
    assert_eq!(rt.state.active_note(), Some(3));
    let started = rect(&rt, "t-note-3")[0];
    frames(&mut rt, 1.0);
    assert!(started < rect(&rt, "t-note-3")[0]);
}

#[test]
fn a_shift_command_link_opens_behind_with_a_line_that_leaves() {
    let mut rt = linking();
    follow(&mut rt, "Recipes", true);
    assert_eq!(rt.state.active_note(), Some(0));
    assert_eq!(titles(&rt), ["Index.md", "Recipes.md", "Journal.md"]);
    frames(&mut rt, 0.3);
    let line = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("sweep"))
    };
    // It runs along the foot of the new tab.
    let ([x, _, width, _], tab) = (rect(&rt, "sweep"), rect(&rt, "t-note-3"));
    assert!(x > tab[0] && width > tab[2] / 2.0, "{x} {width} {tab:?}");
    frames(&mut rt, 1.0);
    assert!(!line(&rt));
    // Back has nothing new to go to, and a plain ⌘ click still goes there.
    command(&mut rt, '[');
    assert_eq!(rt.state.active_note(), Some(0));
    follow(&mut rt, "Garden plan", false);
    assert_eq!(rt.state.active_note(), Some(2));
}

#[test]
fn the_tint_glides_between_tabs_that_have_arrived() {
    let mut rt = linking();
    let at = |rt: &Runtime<State>| rect(rt, "tab-selection")[0];
    let from = at(&rt);
    rt.click("t-note-1");
    frames(&mut rt, 0.04);
    let during = at(&rt);
    frames(&mut rt, 1.0);
    let after = at(&rt);
    assert!(from < during && during < after, "{from} {during} {after}");
    // A new tab brings its own, rather than having it fly in through the wipe.
    rt.click("new-tab");
    frames(&mut rt, 0.05);
    let new = format!("t-{}", rt.state.active.unwrap().key());
    assert!((at(&rt) - rect(&rt, &new)[0]).abs() < 1.0);
}

/// Two parts sharing a wake key cancel and overwrite each other's timers.
#[test]
fn every_wake_key_is_its_own() {
    fn visit(dir: &std::path::Path, seen: &mut std::collections::HashMap<String, String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(&path, seen);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                // Split so that this test doesn't find itself.
                for found in source.split(concat!("WakeKey::", "new(")).skip(1) {
                    let key = found.split(')').next().unwrap().to_owned();
                    let file = path.display().to_string();
                    if let Some(other) = seen.insert(key.clone(), file.clone()) {
                        panic!("{key} is used by both {other} and {file}");
                    }
                }
            }
        }
    }
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    visit(&source, &mut Default::default());
}
