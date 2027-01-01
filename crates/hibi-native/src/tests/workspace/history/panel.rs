//! Where History's panel, its footer and the other dialogs sit.

use super::compare::{Repo, show, week};
use super::*;

/// The top of a palette's panel and its footer.
fn frame(rt: &Runtime<State>) -> [[f32; 4]; 2] {
    ["palette-search", "palette-footer"].map(|key| element(rt, key).target)
}

#[track_caller]
fn assert_near(found: [[f32; 4]; 2], wanted: [[f32; 4]; 2]) {
    for (a, b) in found.iter().flatten().zip(wanted.iter().flatten()) {
        assert!((a - b).abs() < 0.01, "{found:?} is not {wanted:?}");
    }
}

/// Recorded before History's panel grew.
#[test]
fn the_other_dialogs_sit_where_they_did() {
    type Frame = [[f32; 4]; 2];
    let row = |x, y, w, foot| -> Frame { [[x, y, w, 50.0], [x, foot, w, 36.0]] };
    let cases: [((f32, f32), [Frame; 4]); 3] = [
        (
            (1050.0, 720.0),
            [
                row(245.0, 86.4, 560.0, 504.4),
                row(245.0, 86.4, 560.0, 358.4),
                row(65.0, 86.4, 920.0, 554.0),
                row(65.0, 86.4, 920.0, 554.0),
            ],
        ),
        (
            (1440.0, 900.0),
            [
                row(440.0, 108.0, 560.0, 526.0),
                row(440.0, 108.0, 560.0, 380.0),
                row(260.0, 108.0, 920.0, 638.0),
                row(260.0, 108.0, 920.0, 638.0),
            ],
        ),
        (
            (700.0, 500.0),
            [
                row(70.0, 60.0, 560.0, 464.0),
                row(70.0, 60.0, 560.0, 332.0),
                row(16.0, 60.0, 668.0, 400.0),
                row(16.0, 60.0, 668.0, 400.0),
            ],
        ),
    ];
    let samples = |size| {
        let mut state = State::load(None).unwrap();
        state.samples();
        let mut rt = runtime(state);
        rt.set_viewport(size, 2.0);
        rt
    };
    for (size, [commands, quick, backlinks, search]) in cases {
        let dir = fixture();
        dir.file("workspace/Other.md", "[[Alpha]] mercury\n");
        let mut rt = notes(&dir);
        rt.set_viewport(size, 2.0);
        rt.update(|s, _| crate::palette::show(s, crate::palette::Mode::Commands));
        settle(&mut rt);
        assert_near(frame(&rt), commands);
        rt.update(|s, _| crate::palette::show(s, crate::palette::Mode::QuickOpen));
        settle(&mut rt);
        assert_near(frame(&rt), quick);
        let mut rt = samples(size);
        rt.update(|s, _| crate::peek::scene(s));
        settle(&mut rt);
        assert_near(frame(&rt), backlinks);
        let mut rt = samples(size);
        rt.update(|s, _| crate::peek::search_scene(s, "mercury"));
        settle(&mut rt);
        assert_near(frame(&rt), search);
    }
}

/// The History panel is as wide as the window allows, 85% of it tall and centered, with its
/// list at the left.
#[track_caller]
fn assert_panel(rt: &Runtime<State>, (width, height): (f32, f32), list: Option<f32>) {
    let [top, foot] = frame(rt);
    let wide = (width - 32.0).min(1240.0);
    let tall = (height * 0.85).round();
    let near = |a: f32, b: f32, what: &str| assert!((a - b).abs() <= 1.0, "{what}: {a} {b}");
    near(top[2], wide, "width");
    near(top[0], (width - wide) / 2.0, "left");
    near(top[1], (height - tall) / 2.0, "top");
    near(foot[1] + foot[3], top[1] + tall, "bottom");
    if let Some(list) = list {
        near(element(rt, "history-entries").target[2], list, "list");
    }
}

#[test]
fn the_panel_fills_most_of_the_window_in_every_state() {
    let sizes = [
        ((1440.0, 900.0), 224.0),
        ((1100.0, 700.0), 224.0),
        ((700.0, 500.0), 224.0),
        ((600.0, 500.0), (568.0 * 0.38_f32).round()),
        ((480.0, 640.0), (448.0 * 0.38_f32).round()),
    ];
    let repo = week();
    let mut rt = repo.open();
    for (size, list) in sizes {
        rt.set_viewport(size, 2.0);
        // Still reading, then full.
        rt.state.history.local_wait = Some(std::time::Duration::ZERO);
        rt.update(crate::history::show);
        assert!(rt.state.history.loading());
        rt.frame(0.0);
        assert_panel(&rt, size, None);
        show_loaded(&mut rt);
        assert_panel(&rt, size, Some(list));
        click(&mut rt, "history-query");
        type_text(&mut rt, "nothing says this");
        assert!(rt.find("history-empty").is_some());
        assert_panel(&rt, size, None);
        press(&mut rt, Key::Escape);
    }
    // No history at all.
    let dir = fixture();
    let mut rt = notes(&dir);
    for (size, _) in sizes {
        rt.set_viewport(size, 2.0);
        history(&mut rt);
        assert_panel(&rt, size, None);
        // The message sits midway down the panel.
        let message = element(&rt, "history-empty").target;
        let below = message[1] + message[3] / 2.0 - size.1 / 2.0;
        assert!((0.0..60.0).contains(&below), "{size:?}: {below}");
        press(&mut rt, Key::Escape);
    }
}

fn show_loaded(rt: &mut Runtime<State>) {
    wait_for(rt, "history", |rt| !rt.state.history.loading());
    settle(rt);
}

#[test]
fn the_footer_fits_every_width() {
    let repo = week();
    let mut rt = repo.open();
    for (width, caption, counts) in [
        (1440.0, true, true),
        (1100.0, true, true),
        (700.0, true, true),
        (600.0, false, true),
        (480.0, false, true),
        (440.0, false, false),
    ] {
        rt.set_viewport((width, 500.0), 2.0);
        show(&mut rt);
        super::two::shift_click(&mut rt, "history-now");
        assert_eq!(rt.find("history-caption").is_some(), caption, "{width}");
        assert_eq!(rt.find("history-diff-counts").is_some(), counts, "{width}");
        let footer = element(&rt, "palette-footer");
        let [left, _, wide, _] = footer.target;
        let elements = rt.elements();
        let mut parts: Vec<[f32; 4]> = elements
            .iter()
            .filter(|e| e.path.starts_with(&footer.path) && e.path != footer.path)
            .filter(|e| {
                e.text.is_some() || e.role == "button" || e.key.as_deref() == Some("history-show")
            })
            .filter(|e| {
                // The buttons stand for what is inside them.
                !elements.iter().any(|outer| {
                    outer.role == "button"
                        && outer.path != e.path
                        && e.path.starts_with(&format!("{}/", outer.path))
                })
            })
            .filter(|e| e.key.as_deref() != Some("history-show"))
            .map(|e| e.target)
            .collect();
        parts.sort_by(|a, b| a[0].total_cmp(&b[0]));
        for part in &parts {
            assert!(
                part[0] >= left && part[0] + part[2] <= left + wide + 0.5,
                "{width}: {part:?} leaves the footer {:?}",
                footer.target
            );
        }
        for pair in parts.windows(2) {
            assert!(
                pair[0][0] + pair[0][2] <= pair[1][0] + 0.5,
                "{width}: {pair:?} overlap"
            );
        }
        press(&mut rt, Key::Escape);
    }
}

#[test]
fn the_footer_buttons_switch_the_preview_and_keep_focus() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "one\n");
    repo.backup("2025-03-02T10:00:00", "two\n");
    let mut rt = repo.open();
    show(&mut rt);
    let buttons = [
        ("history-show-rendered", "Rendered"),
        ("history-show-source", "Source"),
    ];
    let mut left = 0.0;
    for (i, (key, name)) in buttons.iter().enumerate() {
        let button = element(&rt, key);
        assert_eq!(button.help, None);
        assert_eq!(button.label.as_deref(), Some(*name));
        // One group.
        if i == 1 {
            assert_eq!(button.target[0] - left, 0.0, "{name}");
        }
        left = button.target[0] + button.target[2];
    }
    let pressed = |rt: &Runtime<State>| -> Vec<&str> {
        buttons
            .iter()
            .filter(|(key, _)| checked(rt, key))
            .map(|(key, _)| *key)
            .collect()
    };
    assert_eq!(pressed(&rt), ["history-show-source"]);
    for (key, _) in buttons {
        click(&mut rt, key);
        assert!(pressed(&rt).contains(&key), "{key}");
        assert_eq!(pressed(&rt).len(), 1, "one of them");
        type_text(&mut rt, "x");
        assert_eq!(element(&rt, "history-query").text.as_deref(), Some("x"));
        press(&mut rt, Key::Backspace);
    }
    // The unmodified lines are a setting of source comparisons, not a third way to show.
    assert!(rt.find("history-unmodified").is_none());
    against_now(&mut rt);
    let unmodified = element(&rt, "history-unmodified").target;
    assert!(element(&rt, buttons[0].0).target[0] - (unmodified[0] + unmodified[2]) >= 8.0);
    show_as(&mut rt, "rendered");
    assert!(rt.find("history-unmodified").is_none());
    rt.update(|s, _| s.ui.prefs.lowercase_ui = true);
    settle(&mut rt);
    assert_eq!(element(&rt, buttons[1].0).label.as_deref(), Some("source"));
}

#[test]
fn the_undo_tree_keeps_one_line_rows_with_their_summaries() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, "one two ");
    pause(&mut rt, 10);
    type_text(&mut rt, "three");
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    for key in entries(&rt) {
        assert_eq!(element(&rt, &key).rect[3], 30.0, "{key}");
        assert_eq!(element(&rt, &key).expanded, None);
    }
    assert!(label(&rt, "history-step-0").starts_with("2 words added"));
    let help = element(&rt, "history-step-0").help.unwrap();
    assert!(help.starts_with("2 words added\n"), "{help}");
    assert!(label(&rt, "history-step-1").ends_with("Current"));
    assert!(rt.find("history-rail").is_none());
}

#[test]
fn nothing_in_the_preview_paints_over_the_divider_beside_the_list() {
    let filler: String = (0..40).map(|i| format!("line {i}\n")).collect();
    let text = |word: &str| format!("{filler}{word}\n{filler}");
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", text("one"));
    repo.backup("2025-03-02T10:00:00", text("two"));
    let mut rt = repo.open();
    show(&mut rt);
    for lower in [false, true] {
        rt.update(|s, _| s.ui.prefs.lowercase_ui = lower);
        for (compared, name) in [
            (false, "source"),
            (true, "source"),
            (true, "rendered"),
            (false, "rendered"),
        ] {
            click(&mut rt, "history-git-1");
            if compared {
                against_now(&mut rt);
            }
            show_as(&mut rt, name);
            let line = element(&rt, "history-divider").rect;
            let list = element(&rt, "history-entries").rect;
            let pane = element(&rt, "history-preview-pane").rect;
            assert_eq!(line[2], 1.0);
            assert_eq!((line[1], line[3]), (pane[1], pane[3]), "full height");
            assert_eq!(line[1], list[1]);
            assert_eq!(line[0] + line[2], pane[0]);
            let rows: Vec<_> = rt
                .elements()
                .into_iter()
                .filter(|e| {
                    e.key.as_deref().is_some_and(|k| {
                        k.starts_with("history-diff-gap-")
                            || k.starts_with("history-diff-line-")
                            || k.starts_with("history-source-line-")
                    })
                })
                .collect();
            assert_eq!(rows.is_empty(), name == "rendered", "{compared} {name}");
            for row in rows {
                assert!(row.rect[0] >= line[0] + line[2], "{:?} {line:?}", row.key);
            }
        }
    }
}
