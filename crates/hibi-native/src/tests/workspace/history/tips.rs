//! The tooltips of the footer's preview buttons.

use super::compare::{Repo, show, week};
use super::*;

const BUTTONS: [&str; 4] = [
    "history-show-this-edit",
    "history-show-since-then",
    "history-show-rendered",
    "history-show-source",
];
const TIP: &str = "history-tip-tooltip";

/// Lets `seconds` of frames pass, a sixtieth at a time.
fn wait(rt: &mut Runtime<State>, seconds: f64) {
    for _ in 0..(seconds / DT).round() as usize {
        rt.frame(DT);
    }
}

/// Moves the pointer to the middle of `key`, and draws one frame.
fn point(rt: &mut Runtime<State>, key: &str) {
    let [x, y, w, h] = element(rt, key).target;
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.frame(DT);
}

fn leave(rt: &mut Runtime<State>) {
    rt.pointer_move(2.0, 2.0);
    rt.frame(DT);
}

/// The open tooltip's name, keys and description, or nothing.
fn tip(rt: &Runtime<State>) -> Option<[String; 2]> {
    rt.find(TIP)?;
    Some(["history-tip-name", "history-tip-description"].map(|key| element(rt, key).text.unwrap()))
}

fn name(rt: &Runtime<State>) -> Option<String> {
    tip(rt).map(|[name, _]| name)
}

/// History open over a week of commits. The repository goes when it is dropped.
fn opened() -> (Repo, Runtime<State>) {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    (repo, rt)
}

/// The rectangles of everything in the footer.
fn footer(rt: &Runtime<State>) -> Vec<[f32; 4]> {
    let elements = rt.elements();
    let bar = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("palette-footer"))
        .unwrap();
    elements
        .iter()
        .filter(|e| e.path.starts_with(&bar.path))
        .map(|e| e.target)
        .collect()
}

#[test]
fn a_tooltip_opens_once_the_pointer_has_rested_and_moves_nothing() {
    let (_repo, mut rt) = opened();
    let before = footer(&rt);
    let focused = element(&rt, "history-query").focused;
    point(&mut rt, BUTTONS[0]);
    wait(&mut rt, 0.2);
    assert_eq!(tip(&rt), None, "too soon");
    wait(&mut rt, 0.15);
    assert_eq!(
        tip(&rt).unwrap(),
        ["Consecutive diff", "This version against the one before it"]
    );
    assert_eq!(footer(&rt), before);
    assert_eq!(element(&rt, "history-query").focused, focused);
    // Above the button, centred on it.
    let (button, card) = (element(&rt, BUTTONS[0]).target, element(&rt, TIP).target);
    assert!(
        (button[1] - (card[1] + card[3]) - 6.0).abs() < 1.0,
        "{button:?} {card:?}"
    );
    let middle = |r: [f32; 4]| r[0] + r[2] / 2.0;
    assert!(
        (middle(button) - middle(card)).abs() < 1.0,
        "{button:?} {card:?}"
    );
    // The pointer passes through it.
    let [x, y, w, h] = card;
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.frame(DT);
    assert_eq!(tip(&rt), None, "the pointer left the button");
}

#[test]
fn each_button_says_what_it_shows() {
    let (_repo, mut rt) = opened();
    let expected = [
        ("Consecutive diff", "This version against the one before it"),
        ("Net diff", "This version against the note now"),
        ("Rendered", "Formatted, with the changes marked"),
        ("Source", "Line by line, as plain Markdown"),
    ];
    for lower in [false, true] {
        rt.update(|s, _| s.ui.prefs.lowercase_ui = lower);
        settle(&mut rt);
        for (button, (title, detail)) in BUTTONS.iter().zip(expected) {
            let case = |text: &str| crate::ui::case(lower, text);
            point(&mut rt, button);
            wait(&mut rt, 0.4);
            assert_eq!(tip(&rt).unwrap(), [case(title), case(detail)]);
            let found = element(&rt, button);
            assert_eq!(found.help, None, "no system tooltip");
            assert_eq!(found.label, Some(case(title)));
            assert_eq!(found.description, Some(case(detail)));
            leave(&mut rt);
            wait(&mut rt, 0.5);
        }
    }
    assert!(
        element(&rt, "history-unmodified").help.is_some(),
        "others keep theirs"
    );
}

#[test]
fn a_text_note_has_only_the_comparison_to_explain() {
    let dir = fixture();
    dir.file("workspace/Paper.typ", "= Paper\n");
    let mut rt = open(&dir, false);
    rt.state.use_history(dir.support().join("history"));
    click(&mut rt, "Paper.typ");
    type_text(&mut rt, "new ");
    command(&mut rt, 's');
    history(&mut rt);
    wait_for(&mut rt, "the footer", |rt| rt.find(BUTTONS[1]).is_some());
    assert!(rt.find(BUTTONS[3]).is_none());
    point(&mut rt, BUTTONS[1]);
    wait(&mut rt, 0.4);
    assert_eq!(tip(&rt).unwrap()[1], "This version against the note now");
}

#[test]
fn the_next_button_shows_its_tooltip_at_once() {
    let (_repo, mut rt) = opened();
    point(&mut rt, BUTTONS[0]);
    wait(&mut rt, 0.4);
    for (button, title) in [(BUTTONS[1], "Net diff"), (BUTTONS[2], "Rendered")] {
        point(&mut rt, button);
        assert_eq!(name(&rt).as_deref(), Some(title));
    }
    // Just after, too.
    leave(&mut rt);
    assert_eq!(tip(&rt), None);
    wait(&mut rt, 0.15);
    point(&mut rt, BUTTONS[3]);
    assert_eq!(name(&rt).as_deref(), Some("Source"));
    // Later it waits again.
    leave(&mut rt);
    wait(&mut rt, 0.6);
    point(&mut rt, BUTTONS[0]);
    assert_eq!(tip(&rt), None);
    // Moving on during the wait starts it over.
    wait(&mut rt, 0.2);
    point(&mut rt, BUTTONS[1]);
    wait(&mut rt, 0.2);
    assert_eq!(tip(&rt), None);
    wait(&mut rt, 0.15);
    assert_eq!(name(&rt).as_deref(), Some("Net diff"));
}

#[test]
fn a_press_or_a_key_hides_the_tooltip() {
    let (_repo, mut rt) = opened();
    let shown = |rt: &mut Runtime<State>| {
        leave(rt);
        wait(rt, 0.5);
        point(rt, BUTTONS[1]);
        wait(rt, 0.4);
        assert!(tip(rt).is_some());
    };
    // Leaving before the wait is over opens nothing.
    point(&mut rt, BUTTONS[0]);
    wait(&mut rt, 0.1);
    leave(&mut rt);
    wait(&mut rt, 0.5);
    assert_eq!(tip(&rt), None);

    shown(&mut rt);
    let [x, y, w, h] = element(&rt, BUTTONS[1]).target;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.frame(DT);
    assert_eq!(tip(&rt), None, "pressed");
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    wait(&mut rt, 0.5);
    assert_eq!(
        tip(&rt),
        None,
        "and stays away until the pointer comes back"
    );

    for key in [
        KeyEvent {
            key: Key::Down,
            mods: Mods::default(),
        },
        KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        },
    ] {
        shown(&mut rt);
        rt.key(key.clone());
        rt.frame(DT);
        assert_eq!(tip(&rt), None, "{key:?}");
    }
}

#[test]
fn closing_the_panel_takes_the_tooltip_with_it() {
    let (_repo, mut rt) = opened();
    for waited in [0.1, 0.4] {
        point(&mut rt, BUTTONS[0]);
        wait(&mut rt, waited);
        press(&mut rt, Key::Escape);
        assert!(!rt.state.history.open());
        wait(&mut rt, 0.5);
        assert!(rt.find(TIP).is_none());
        leave(&mut rt);
        show(&mut rt);
        assert!(rt.find(TIP).is_none(), "reopened without it");
    }
}

/// Tabs until `key` has the keyboard.
fn tab_to(rt: &mut Runtime<State>, key: &str) {
    for _ in 0..60 {
        if element(rt, key).focused {
            return;
        }
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(DT);
    }
    panic!("Tab never reached {key}");
}

#[test]
fn the_keyboard_shows_a_tooltip_at_once_and_a_scroll_hides_it() {
    let repo = Repo::new();
    for day in 1..=28 {
        repo.backup(
            &format!("2025-02-{day:02}T10:00:00"),
            format!("day {day}\n"),
        );
    }
    let mut rt = repo.open();
    show(&mut rt);
    tab_to(&mut rt, BUTTONS[0]);
    assert_eq!(name(&rt).as_deref(), Some("Consecutive diff"));
    rt.key(KeyEvent {
        key: Key::Right,
        mods: Mods::default(),
    });
    rt.frame(DT);
    assert!(element(&rt, BUTTONS[1]).focused);
    assert_eq!(name(&rt).as_deref(), Some("Net diff"));
    let [x, y, w, h] = element(&rt, "history-entries").target;
    let before = rt.scroll_offset_f64("history-entries").unwrap().1;
    rt.wheel(x + w / 2.0, y + h / 2.0, -200.0);
    wait(&mut rt, 0.1);
    assert_ne!(rt.scroll_offset_f64("history-entries").unwrap().1, before);
    assert_eq!(tip(&rt), None);
}

#[test]
fn tooltips_stay_inside_the_window() {
    let (_repo, mut rt) = opened();
    for size in [(1440.0, 900.0), (700.0, 500.0), (480.0, 420.0)] {
        rt.set_viewport(size, 2.0);
        settle(&mut rt);
        for button in BUTTONS {
            leave(&mut rt);
            wait(&mut rt, 0.5);
            point(&mut rt, button);
            wait(&mut rt, 0.4);
            let [x, y, w, h] = element(&rt, TIP).target;
            assert!(x >= 0.0 && y >= 0.0, "{size:?} {button}: {x} {y}");
            assert!(
                x + w <= size.0 && y + h <= size.1,
                "{size:?} {button}: {x} {y} {w} {h}"
            );
            // Both lines, whole, inside the card.
            for key in ["history-tip-name", "history-tip-description"] {
                let [left, top, wide, tall] = element(&rt, key).target;
                assert!(
                    left >= x && top >= y && left + wide <= x + w && top + tall <= y + h,
                    "{size:?} {button} {key}"
                );
            }
        }
    }
}

#[test]
fn comparing_two_the_descriptions_say_what_the_buttons_would_show() {
    let (_repo, mut rt) = opened();
    super::two::shift_click(&mut rt, "history-git-4");
    for (button, detail) in BUTTONS.iter().zip([
        "The first selected version against the one before it",
        "The first selected version against the note now",
        "Formatted, with the changes marked",
        "Line by line, as plain Markdown",
    ]) {
        leave(&mut rt);
        wait(&mut rt, 0.5);
        point(&mut rt, button);
        wait(&mut rt, 0.4);
        assert_eq!(tip(&rt).unwrap()[1], detail);
        assert_eq!(element(&rt, button).description.as_deref(), Some(detail));
    }
}
