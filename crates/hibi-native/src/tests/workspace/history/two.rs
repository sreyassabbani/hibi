//! Comparing any two rows, by Shift-click or Shift with an arrow.

use super::compare::{Repo, show, week};
use super::*;
use rune::PhysicalInput;

pub(super) fn shift_click(rt: &mut Runtime<State>, key: &str) {
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.click(key);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    settle(rt);
}

fn shift_press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::SHIFT,
    });
    settle(rt);
}

/// The keys of the rows marked selected.
pub(super) fn chosen(rt: &Runtime<State>) -> Vec<String> {
    let tree = rt.accessibility_tree();
    let labels: Vec<String> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.is_selected() == Some(true))
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect();
    let mut found: Vec<(f32, String)> = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "option")
        .filter(|e| e.label.as_ref().is_some_and(|l| labels.contains(l)))
        .filter_map(|e| Some((e.target[1], e.key?)))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, key)| key).collect()
}

/// Which of the four preview buttons are chosen.
fn pressed(rt: &Runtime<State>) -> Vec<&'static str> {
    ["this-edit", "since-then", "rendered", "source"]
        .into_iter()
        .filter(|name| checked(rt, &format!("history-show-{name}")))
        .collect()
}

fn shows_diff(rt: &Runtime<State>, removed: &str, added: &str) -> bool {
    let preview = preview_text(rt);
    preview.contains(removed) && preview.contains(added) && rt.find("history-diff").is_some()
}

fn disabled(rt: &Runtime<State>) -> bool {
    element(rt, "history-restore").disabled
}

fn caption(rt: &Runtime<State>) -> String {
    element(rt, "history-caption").text.unwrap()
}

/// The rail runs from the top of `first` to the bottom of `last`.
#[track_caller]
fn assert_rail(rt: &Runtime<State>, first: &str, last: &str) {
    let rail = element(rt, "history-rail").target;
    let (top, bottom) = (element(rt, first).target, element(rt, last).target);
    assert_eq!(rail[1], top[1], "top");
    assert_eq!(rail[1] + rail[3], bottom[1] + bottom[3], "bottom");
}

fn opened() -> (Repo, Runtime<State>) {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    open_days(&mut rt);
    (repo, rt)
}

#[test]
fn shift_click_compares_two_rows_older_to_newer_in_either_order() {
    let (_repo, mut rt) = opened();
    click(&mut rt, "history-git-1");
    shift_click(&mut rt, "history-git-3");
    assert_eq!(chosen(&rt), ["history-git-1", "history-git-3"]);
    assert!(shows_diff(&rt, "count two", "count four"));
    assert_eq!(
        caption(&rt),
        "Mar 2, 2025, 9:00 AM → Mar 2, 2025, 11:00 AM · 2 words"
    );
    assert!(rt.find("history-selection-second").is_some());
    assert_rail(&rt, "history-git-1", "history-git-3");
    // Neither comparison, while two rows are compared.
    assert_eq!(pressed(&rt), ["source"]);
    assert!(disabled(&rt));
    press(&mut rt, Key::Enter);
    assert!(rt.state.history.open());
    assert_eq!(text(&rt), "count now\n");

    // The other way round gives the same comparison.
    click(&mut rt, "history-git-3");
    shift_click(&mut rt, "history-git-1");
    assert!(shows_diff(&rt, "count two", "count four"));
    // Now stands for the live text.
    shift_click(&mut rt, "history-now");
    assert_eq!(chosen(&rt), ["history-now", "history-git-3"]);
    assert!(shows_diff(&rt, "count two", "count now"));
    assert!(caption(&rt).contains("→ Now"), "{}", caption(&rt));
    // Shift-clicking the first row again leaves only it.
    shift_click(&mut rt, "history-git-3");
    assert_eq!(chosen(&rt), ["history-git-3"]);
    assert_eq!(pressed(&rt), ["this-edit", "source"]);
    assert!(!disabled(&rt));
    assert!(rt.find("history-selection-second").is_none());
}

#[test]
fn rendered_and_source_show_the_newer_of_two_and_keep_comparing() {
    let (_repo, mut rt) = opened();
    click(&mut rt, "history-git-3");
    shift_click(&mut rt, "history-git-1");
    for (digit, name) in [('3', "rendered"), ('4', "source")] {
        mode(&mut rt, digit);
        assert_eq!(pressed(&rt), [name]);
        assert_eq!(chosen(&rt), ["history-git-1", "history-git-3"]);
        assert!(preview_text(&rt).contains("count four"), "{name}");
        // The page holds the newer text; the diff, the older one beside it.
        assert_eq!(
            preview_text(&rt).contains("count two"),
            name == "source",
            "{name}"
        );
        assert_rail(&rt, "history-git-1", "history-git-3");
        assert!(disabled(&rt));
    }
}

#[test]
fn day_rows_stand_for_their_last_text_and_shift_arrows_move_the_far_end() {
    let (_repo, mut rt) = opened();
    let day = rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .find(|k| k.starts_with("history-day-"))
        .unwrap();
    click(&mut rt, &day);
    shift_click(&mut rt, "history-git-4");
    assert!(shows_diff(&rt, "count one", "count four"));

    // Down from a row extends below it, Up comes back, and past it goes above.
    click(&mut rt, "history-git-2");
    shift_press(&mut rt, Key::Down);
    assert_eq!(chosen(&rt), ["history-git-2", "history-git-3"]);
    assert!(shows_diff(&rt, "count two", "count three"));
    shift_press(&mut rt, Key::Down);
    assert_eq!(chosen(&rt), ["history-git-2", "history-git-4"]);
    shift_press(&mut rt, Key::Up);
    shift_press(&mut rt, Key::Up);
    assert_eq!(chosen(&rt), ["history-git-2"]);
    assert_eq!(pressed(&rt), ["this-edit", "source"]);
    shift_press(&mut rt, Key::Up);
    assert_eq!(chosen(&rt), ["history-git-1", "history-git-2"]);
    assert!(shows_diff(&rt, "count three", "count four"));
    // The ends of the list stop it.
    for _ in 0..9 {
        shift_press(&mut rt, Key::Down);
    }
    assert_eq!(chosen(&rt), ["history-git-2", "history-git-4"]);
}

#[test]
fn any_plain_click_arrow_or_change_button_ends_a_comparison() {
    let (_repo, mut rt) = opened();
    let compare = |rt: &mut Runtime<State>| {
        click(rt, "history-git-1");
        shift_click(rt, "history-git-3");
    };
    compare(&mut rt);
    click(&mut rt, "history-git-3");
    assert_eq!(chosen(&rt), ["history-git-3"]);
    assert_eq!(pressed(&rt), ["this-edit", "source"]);
    // Arrows go on from the far end.
    compare(&mut rt);
    press(&mut rt, Key::Down);
    assert_eq!(chosen(&rt), ["history-git-4"]);
    compare(&mut rt);
    press(&mut rt, Key::Up);
    assert_eq!(chosen(&rt), ["history-git-2"]);
    compare(&mut rt);
    press(&mut rt, Key::Home);
    assert_eq!(chosen(&rt), ["history-now"]);
    // Left on a child goes to its day, from the far end.
    compare(&mut rt);
    press(&mut rt, Key::Left);
    assert_eq!(chosen(&rt).len(), 1);
    assert!(chosen(&rt)[0].starts_with("history-day-"));

    for (end, shown) in [('1', "this-edit"), ('2', "since-then")] {
        compare(&mut rt);
        mode(&mut rt, end);
        assert_eq!(chosen(&rt), ["history-git-1"]);
        assert_eq!(pressed(&rt), [shown, "source"]);
        assert!(!disabled(&rt));
    }
    compare(&mut rt);
    // The mode in use before is pressed again.
    click(&mut rt, "history-show-since-then");
    assert_eq!(chosen(&rt), ["history-git-1"]);
}

#[test]
fn closing_a_day_moves_a_compared_row_in_it_to_the_day() {
    let (_repo, mut rt) = opened();
    let day = rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .find(|k| k.starts_with("history-day-"))
        .unwrap();
    let chevron = day.replacen("history-day-", "history-chevron-", 1);
    click(&mut rt, "history-git-4");
    shift_click(&mut rt, "history-git-2");
    click(&mut rt, &chevron);
    assert_eq!(chosen(&rt), [day.clone(), "history-git-4".to_owned()]);
    // The day's last text, not the hidden row's.
    assert!(shows_diff(&rt, "count one", "count four"));
    // With both ends in the day there is nothing left to compare.
    click(&mut rt, &chevron);
    click(&mut rt, "history-git-1");
    shift_click(&mut rt, "history-git-3");
    click(&mut rt, &chevron);
    assert_eq!(chosen(&rt), std::slice::from_ref(&day));
    assert!(!disabled(&rt));
}

#[test]
fn a_filtered_list_compares_and_shift_arrows_leave_text_selection_to_the_field() {
    let (_repo, mut rt) = opened();
    click(&mut rt, "history-query");
    type_text(&mut rt, "3/2/2025");
    settle(&mut rt);
    click(&mut rt, "history-git-1");
    shift_click(&mut rt, "history-git-3");
    assert!(shows_diff(&rt, "count two", "count four"));
    assert!(rt.find("history-rail").is_none());
    // Up and Down choose rows with text typed, so Shift with them compares.
    shift_press(&mut rt, Key::Up);
    assert_eq!(chosen(&rt), ["history-git-1", "history-git-2"]);
    // Shift with the other keys still selects in the field.
    shift_press(&mut rt, Key::Home);
    type_text(&mut rt, "x");
    assert_eq!(element(&rt, "history-query").text.as_deref(), Some("x"));
    press(&mut rt, Key::Backspace);
    type_text(&mut rt, "3/2");
    shift_press(&mut rt, Key::Left);
    type_text(&mut rt, "3");
    assert_eq!(element(&rt, "history-query").text.as_deref(), Some("3/3"));
}

#[test]
fn a_filter_that_drops_one_of_two_rows_leaves_the_other() {
    let (_repo, mut rt) = opened();
    click(&mut rt, "history-git-4");
    shift_click(&mut rt, "history-git-1");
    click(&mut rt, "history-query");
    type_text(&mut rt, "3/2/2025");
    settle(&mut rt);
    assert_eq!(chosen(&rt), ["history-git-1"]);
    assert!(!disabled(&rt));
}

#[test]
fn git_arriving_keeps_a_comparison_and_the_undo_tree_has_none() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, "one ");
    pause(&mut rt, 10);
    type_text(&mut rt, "two ");
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    click(&mut rt, "history-step-0");
    shift_click(&mut rt, "history-step--1");
    assert_eq!(entries(&rt).len(), 3);
    assert!(rt.find("history-selection-second").is_none());
    assert_eq!(chosen(&rt), ["history-step--1"]);

    let repo = week();
    let mut rt = repo.open();
    rt.state.use_history(repo.0.support().join("history"));
    command(&mut rt, 'a');
    type_text(&mut rt, "typed\n");
    command(&mut rt, 's');
    rt.update(crate::history::show);
    rt.frame(0.0);
    assert!(rt.find("history-git-0").is_none());
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.click("history-now");
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    super::compare::show_arrival(&mut rt);
    assert_eq!(chosen(&rt).len(), 2, "{:?}", chosen(&rt));
    assert!(chosen(&rt).contains(&"history-now".to_owned()));
    assert!(disabled(&rt));
}
