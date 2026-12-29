//! Tab groups: making, naming, folding and dragging them, and bringing them back.

use super::tabs::{choose, four, launch, plain, press, quit, right_click, shown, strip, tab};
use super::*;

/// The strip as it is drawn: headers as `[name]`, a fold as `[name …]`.
fn drawn(rt: &Runtime<State>) -> Vec<String> {
    let s = &rt.state;
    let name = |slot: &tab_groups::Slot| match *slot {
        tab_groups::Slot::Tab(tab) => s.tab_title(tab).0.replace(".md", ""),
        tab_groups::Slot::Group(id) => {
            let look = &s.group(id).unwrap().look;
            let fold = if look.collapsed { " …" } else { "" };
            format!("[{}{fold}]", look.name)
        }
    };
    s.strip_slots().iter().map(name).collect()
}

/// Where an element is, by the end of its path.
fn rect(rt: &Runtime<State>, path: &str) -> [f32; 4] {
    let elements = rt.elements();
    let found = elements.iter().find(|e| e.path.ends_with(path));
    found.unwrap_or_else(|| panic!("no element {path}")).rect
}

fn middle([x, y, w, h]: [f32; 4]) -> (f32, f32) {
    (x + w / 2.0, y + h / 2.0)
}

/// Drags from the middle of one point to another, a frame at a time.
fn drag(rt: &mut Runtime<State>, (x, y): (f32, f32), to: f32) {
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.frame(DT);
    for step in 1..=10 {
        rt.pointer_move(x + (to - x) * step as f32 / 10.0, y);
        rt.frame(DT);
    }
}

fn drop_at(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_up(x, y);
    settle(rt);
}

/// `Alpha [Set Bravo Charlie] Delta`, grouped and named by hand.
fn grouped(dir: &Dir) -> Runtime<State> {
    let mut rt = four(dir);
    plain(&mut rt, "note-1");
    tab(&mut rt, "note-2", Mods::CMD);
    right_click(&mut rt, "t-note-2");
    choose(&mut rt, "group");
    type_text(&mut rt, "Set");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(drawn(&rt), ["Alpha", "[Set]", "Bravo", "Charlie", "Delta"]);
    rt
}

fn chip(rt: &Runtime<State>) -> (f32, f32) {
    middle(rect(rt, "/chip"))
}

fn click_chip(rt: &mut Runtime<State>) {
    settle(rt);
    let (x, y) = chip(rt);
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn chip_menu(rt: &mut Runtime<State>, item: &str) {
    settle(rt);
    let (x, y) = chip(rt);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
    choose(rt, item);
}

#[test]
fn a_selection_becomes_a_named_group_and_typing_goes_back_to_the_note() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    type_text(&mut rt, "typed ");
    assert!(rt.state.notes[1].edit.text.contains("typed "));
    // Escape keeps the old name.
    chip_menu(&mut rt, "rename");
    type_text(&mut rt, "Other");
    press(&mut rt, Key::Escape, Mods::NONE);
    assert_eq!(drawn(&rt)[1], "[Set]");
    // A click elsewhere keeps the new one.
    chip_menu(&mut rt, "rename");
    type_text(&mut rt, "Other");
    rt.click("note-editor");
    settle(&mut rt);
    assert_eq!(drawn(&rt)[1], "[Other]");
}

#[test]
fn tabs_that_were_apart_come_together() {
    let dir = fixture();
    let mut rt = four(&dir);
    tab(&mut rt, "note-3", Mods::CMD);
    rt.update(State::group_picked);
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(drawn(&rt), ["[]", "Alpha", "Delta", "Bravo", "Charlie"]);
}

#[test]
fn a_group_is_named_after_the_folder_its_tabs_share() {
    let dir = fixture();
    dir.file("workspace/Trips/Japan.md", "a");
    dir.file("workspace/Trips/Peru.md", "b");
    let mut rt = open(&dir, false);
    rt.update(|s: &mut State, tx| {
        s.open_workspace_file("Trips/Japan.md", tx);
        s.open_workspace_file("Trips/Peru.md", tx);
        let tabs = s.tabs.clone();
        s.group_tabs_together(&tabs, tx);
    });
    settle(&mut rt);
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(drawn(&rt), ["[Trips]", "Japan", "Peru"]);
}

#[test]
fn folding_keeps_the_tab_on_screen_and_the_rest_out_of_the_way() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    click_chip(&mut rt);
    assert_eq!(drawn(&rt), ["Alpha", "[Set …]", "Bravo", "Delta"]);
    assert_eq!(shown(&rt), "Bravo", "folding changes nothing on screen");
    assert!(rt.find("t-note-2").is_none());

    // Leaving folds that one away too, and cycling passes over the group.
    press(&mut rt, Key::Tab, Mods::CTRL);
    assert_eq!(shown(&rt), "Delta");
    assert_eq!(drawn(&rt), ["Alpha", "[Set …]", "Delta"]);
    press(&mut rt, Key::Tab, Mods::CTRL | Mods::SHIFT);
    assert_eq!(shown(&rt), "Alpha");
    // A range takes no tab that is out of sight.
    tab(&mut rt, "note-3", Mods::SHIFT);
    assert_eq!(rt.state.picked_tabs(), [Tab::Note(0), Tab::Note(3)]);
    // Closing what is left on screen goes to a tab that shows.
    command(&mut rt, 'w');
    settle(&mut rt);
    assert_eq!(strip(&rt), ["Bravo", "Charlie"]);
    assert_eq!(shown(&rt), "Bravo");

    click_chip(&mut rt);
    assert_eq!(drawn(&rt), ["[Set]", "Bravo", "Charlie"]);
}

#[test]
fn a_dragged_tab_goes_into_out_of_and_past_a_group() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    let line = |rt: &Runtime<State>, key: &str| {
        let path = format!("t-{key}/group-line");
        rt.elements().iter().any(|e| e.path.ends_with(&path))
    };
    // In, between its tabs. The line appears before it is let go.
    let from = middle(rect(&rt, "t-note-0"));
    let to = rect(&rt, "t-note-1");
    assert!(!line(&rt, "note-0"));
    drag(&mut rt, from, to[0] + to[2] * 0.9);
    assert!(line(&rt, "note-0"), "it shows where it would go");
    drop_at(&mut rt, to[0] + to[2] * 0.9, from.1);
    assert_eq!(drawn(&rt), ["[Set]", "Bravo", "Alpha", "Charlie", "Delta"]);

    // Out, past the tab after the group.
    let from = middle(rect(&rt, "t-note-0"));
    let to = rect(&rt, "t-note-3");
    drag(&mut rt, from, to[0] + to[2]);
    assert!(!line(&rt, "note-0"));
    drop_at(&mut rt, to[0] + to[2], from.1);
    assert_eq!(drawn(&rt), ["[Set]", "Bravo", "Charlie", "Delta", "Alpha"]);

    // Past all of it, and still in no group.
    let from = middle(rect(&rt, "t-note-3"));
    let to = rect(&rt, "/chip");
    drag(&mut rt, from, to[0] - 20.0);
    drop_at(&mut rt, to[0] - 20.0, from.1);
    assert_eq!(drawn(&rt), ["Delta", "[Set]", "Bravo", "Charlie", "Alpha"]);

    // Within the group, to its end, it stays.
    let from = middle(rect(&rt, "t-note-1"));
    let to = middle(rect(&rt, "t-note-2"));
    drag(&mut rt, from, to.0 + 10.0);
    drop_at(&mut rt, to.0 + 10.0, from.1);
    assert_eq!(drawn(&rt), ["Delta", "[Set]", "Charlie", "Bravo", "Alpha"]);

    // From outside onto a group's trailing tab, it joins the group.
    let from = middle(rect(&rt, "t-note-0"));
    let to = rect(&rt, "t-note-1");
    drag(&mut rt, from, to[0] + to[2] * 0.9);
    assert!(line(&rt, "note-0"), "edge drop previews joining");
    drop_at(&mut rt, to[0] + to[2] * 0.9, from.1);
    assert_eq!(drawn(&rt), ["Delta", "[Set]", "Charlie", "Alpha", "Bravo"]);
}

#[test]
fn collapsed_group_header_hides_tab_count() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    plain(&mut rt, "note-0");
    click_chip(&mut rt);
    assert_eq!(drawn(&rt), ["Alpha", "[Set …]", "Delta"]);
    let texts: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("/chip/"))
        .map(|e| e.label.unwrap_or_default())
        .collect();
    assert!(
        !texts.iter().any(|t| t == "2"),
        "collapsed header should not show the hidden tab count: {texts:?}"
    );
}

#[test]
fn a_drag_that_starts_before_the_strip_saw_the_pointer_still_lands() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    let (x, y) = chip(&rt);
    rt.pointer_move(x, y);
    settle(&mut rt);
    let (x, y) = middle(rect(&rt, "t-note-0"));
    let to = rect(&rt, "t-note-1");
    let end = to[0] + to[2] * 0.9;
    rt.pointer_down(x, y);
    for step in 1..=3 {
        rt.pointer_move(x + (end - x) * step as f32 / 3.0, y);
        rt.frame(DT);
    }
    drop_at(&mut rt, end, y);
    assert_eq!(drawn(&rt), ["[Set]", "Bravo", "Alpha", "Charlie", "Delta"]);
}

#[test]
fn a_header_drags_its_whole_group_folded_or_not() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    let from = chip(&rt);
    let to = rect(&rt, "t-note-3");
    drag(&mut rt, from, from.0 + to[2]);
    drop_at(&mut rt, from.0 + to[2], from.1);
    assert_eq!(drawn(&rt), ["Alpha", "Delta", "[Set]", "Bravo", "Charlie"]);
    plain(&mut rt, "note-0");
    click_chip(&mut rt);
    assert_eq!(drawn(&rt), ["Alpha", "Delta", "[Set …]"]);
    let from = chip(&rt);
    let to = rect(&rt, "t-note-0")[0];
    drag(&mut rt, from, to);
    drop_at(&mut rt, to, from.1);
    assert_eq!(drawn(&rt), ["[Set …]", "Alpha", "Delta"]);
    assert_eq!(strip(&rt), ["Bravo", "Charlie", "Alpha", "Delta"]);
}

#[test]
fn headers_stay_put_when_the_pointer_moves_between_them_and_tabs() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    let places = |rt: &Runtime<State>| {
        ["/chip", "t-note-0", "t-note-1", "t-note-3"].map(|path| rect(rt, path))
    };
    let (x, y) = chip(&rt);
    rt.pointer_move(x, y);
    settle(&mut rt);
    let on_header = places(&rt);
    let (x, y) = middle(rect(&rt, "t-note-1"));
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!(places(&rt), on_header);
}

#[test]
fn menus_add_remove_ungroup_and_close() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    right_click(&mut rt, "t-note-0");
    rt.click("menu-group");
    settle(&mut rt);
    let id = rt.state.tab_groups()[0].look.id;
    choose(&mut rt, &format!("group-{id}"));
    assert_eq!(drawn(&rt), ["[Set]", "Bravo", "Charlie", "Alpha", "Delta"]);
    right_click(&mut rt, "t-note-1");
    choose(&mut rt, "ungroup");
    assert_eq!(drawn(&rt), ["Bravo", "[Set]", "Charlie", "Alpha", "Delta"]);

    // Closing it is one step, and it comes back as it was.
    chip_menu(&mut rt, "close");
    assert_eq!(drawn(&rt), ["Bravo", "Delta"]);
    press(&mut rt, Key::Command('t'), Mods::CMD | Mods::SHIFT);
    assert_eq!(drawn(&rt), ["Bravo", "[Set]", "Charlie", "Alpha", "Delta"]);
    chip_menu(&mut rt, "ungroup");
    assert_eq!(drawn(&rt), ["Bravo", "Charlie", "Alpha", "Delta"]);
}

#[test]
fn group_header_and_tabs_sit_above_the_underline_and_close_other_tabs() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    let chip_rect = rect(&rt, "/chip");
    let tab_rect = rect(&rt, "t-note-1");
    let line_rect = rect(&rt, "t-note-1/group-line");
    assert_eq!(chip_rect[3], tab_groups::GROUPED_HEIGHT);
    assert_eq!(chip_rect[1], tab_rect[1], "top aligns with tabs");
    assert!(
        chip_rect[1] + chip_rect[3] < line_rect[1],
        "header stays above the shared underline"
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.path.ends_with("/group-line") && !e.path.contains("t-note-")),
        "header carries the start of the shared underline"
    );
    chip_menu(&mut rt, "close-others");
    assert_eq!(drawn(&rt), ["[Set]", "Bravo", "Charlie"]);
}

#[test]
fn a_color_is_chosen_in_the_menu_which_stays_open() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    let (x, y) = chip(&rt);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    rt.click("tint-amber");
    settle(&mut rt);
    let look = &rt.state.tab_groups()[0].look;
    assert_eq!(look.tint, tab_groups::Tint::Amber);
    assert!(rt.state.menus.is_open());
}

#[test]
fn new_tabs_pins_and_splits_keep_groups_whole() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    // A file opened from the group's new tab takes its place there.
    chip_menu(&mut rt, "new-tab");
    assert_eq!(drawn(&rt)[4], "New tab");
    rt.click("image.png");
    settle(&mut rt);
    let all = ["Alpha", "[Set]", "Bravo", "Charlie", "image.png", "Delta"];
    assert_eq!(drawn(&rt), all);
    // Pinning takes a tab out.
    rt.update(|s: &mut State, _| s.set_pinned(&[Tab::Note(2)], true));
    let pinned = ["Charlie", "Alpha", "[Set]", "Bravo", "image.png", "Delta"];
    assert_eq!(drawn(&rt), pinned);
    // The other half of a split comes along, in and out.
    plain(&mut rt, "note-1");
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(3), tx));
    settle(&mut rt);
    let split = ["Charlie", "Alpha", "[Set]", "Bravo", "Delta", "image.png"];
    assert_eq!(drawn(&rt), split);
    rt.update(|s: &mut State, _| s.remove_from_group(&[Tab::Note(3)]));
    let apart = ["Charlie", "Alpha", "Bravo", "Delta", "[Set]", "image.png"];
    assert_eq!(drawn(&rt), apart);
}

#[test]
fn groups_come_back_with_the_workspace() {
    let dir = fixture();
    dir.file("workspace/Bravo.md", "bravo");
    dir.file("workspace/Charlie.md", "charlie");
    let mut rt = launch(&dir);
    for name in ["Alpha.md", "Bravo.md", "Charlie.md"] {
        rt.click(name);
        settle(&mut rt);
    }
    rt.update(|s: &mut State, tx| {
        let tabs = [Tab::Note(0), Tab::Note(1)];
        let id = s.add_group("Set".into(), tab_groups::Tint::Green, false, &tabs);
        s.toggle_group(id, tx);
    });
    settle(&mut rt);
    quit(rt);
    let rt = launch(&dir);
    assert_eq!(drawn(&rt), ["[Set …]", "Charlie"]);
    assert_eq!(strip(&rt), ["Alpha", "Bravo", "Charlie"]);
    let look = &rt.state.tab_groups()[0].look;
    assert_eq!(look.tint, tab_groups::Tint::Green);
}

#[test]
fn closing_one_half_of_a_split_keeps_partner_and_animates_collapse() {
    let dir = fixture();
    let mut rt = four(&dir);
    plain(&mut rt, "note-0");
    rt.update(|s: &mut State, tx| s.split_right(Tab::Note(1), tx));
    settle(&mut rt);
    // Right half (Bravo) is active, with Charlie after the split.
    assert_eq!(shown(&rt), "Bravo");
    command(&mut rt, 'w');
    rt.frame(DT);
    assert_eq!(
        shown(&rt),
        "Alpha",
        "stays on the split partner, not Charlie"
    );
    assert!(
        rt.find("closing-inner").is_some(),
        "collapsing half stays mounted to animate out"
    );
    // Let the poll clock finish the collapse.
    let mut xs = Vec::new();
    for _ in 0..30 {
        rt.frame(0.02);
        if let Some(d) = rt
            .elements()
            .into_iter()
            .find(|e| e.path.ends_with("/split-divider"))
        {
            xs.push(d.rect[0]);
        }
    }
    assert!(
        xs.windows(2).any(|w| w[1] > w[0] + 1.0),
        "divider glides smoothly right while closing the right half: {xs:?}"
    );
    assert!(
        rt.find("closing-inner").is_none(),
        "collapsing half unmounts once finished"
    );
}

#[test]
fn expanding_a_group_reveals_tabs_one_at_a_time_with_one_underline() {
    let dir = fixture();
    let mut rt = four(&dir);
    rt.update(|s: &mut State, tx| {
        let id = s.add_group(
            "Set".into(),
            tab_groups::Tint::Green,
            true,
            &[Tab::Note(0), Tab::Note(1), Tab::Note(2)],
        );
        s.active = Some(Tab::Note(3));
        s.focus_active(tx);
        s.toggle_group(id, tx);
    });
    rt.frame(DT);
    // Only the first tab of the group shows right after expanding, and per-tab lines are suppressed.
    assert_eq!(drawn(&rt), ["[Set]", "Alpha", "Delta"]);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.path.ends_with("t-note-0/group-line")),
        "per-tab underline stays hidden during the single header sweep"
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.path.ends_with("/group-line") && !e.path.contains("t-note-")),
        "header draws the single sweeping underline"
    );
    // Advance until all tabs finish staggering in and the sweep settles.
    for _ in 0..30 {
        rt.frame(0.02);
    }
    assert_eq!(drawn(&rt), ["[Set]", "Alpha", "Bravo", "Charlie", "Delta"]);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.path.ends_with("t-note-0/group-line")),
        "static per-tab underline segments return once settled"
    );
}

#[test]
fn grouped_tabs_swap_the_unsaved_dot_and_close_button_in_place() {
    let dir = fixture();
    let mut rt = grouped(&dir);
    plain(&mut rt, "note-1");
    type_text(&mut rt, "edited");
    rt.pointer_move(550.0, 350.0);
    settle(&mut rt);
    let dot = rect(&rt, "t-note-1/pill/status/status-mark");
    let (x, y) = rt.find("t-note-1").unwrap();
    rt.pointer_move(x, y);
    rt.frame(DT);
    assert_eq!(dot, rect(&rt, "t-note-1/close"));
}

#[test]
fn overflowing_tabs_fade_without_an_overlapping_chevron() {
    let mut state = State::load(None).unwrap();
    crate::tab_groups::scene(&mut state);
    let mut rt = app(state).headless_runtime((960.0, 600.0), Env::new(true, 2.0));
    settle(&mut rt);
    assert!(rt.find("overflow-end").is_none());
    assert!(rt.find("overflow-start").is_none());
}
