//! The preview's two choices, what to compare and how to show it, and the marks the formatted
//! page carries.

use super::compare::{Repo, show};
use super::two::shift_click;
use super::*;

const DELTA: &str = "history-show-this-edit";
const NET: &str = "history-show-since-then";
const PAGE: &str = "history-show-rendered";
const SOURCE: &str = "history-show-source";
const FIELD: &str = "history-version-text";

const OLD: &str = "# Field\n\nA paragraph that will be dropped.\n\nRead [the guide](https://a.example) in Zürich 東京.\n\n- lamp\n- old entry\n\n| Site | Depth |\n| --- | --- |\n| north | 4 |\n\n$$\nx + y\n$$\n\nThe last line stays.\n";
const NEW: &str = "# Field\n\nRead [the guide](https://a.example) in Zürich and 東京.\n\n- **lamp**\n\n| Site | Depth |\n| --- | --- |\n| north | 9 |\n\n$$\nx + z\n$$\n\nThe last line stays.\n";

/// History open over commits of `texts`, oldest first, with the last one the note now, on the
/// newest commit.
fn opened(texts: &[&str]) -> (Repo, Runtime<State>) {
    let repo = Repo::new();
    for (day, text) in texts.iter().enumerate() {
        repo.backup(&format!("2025-03-{:02}T10:00:00", day + 1), text);
    }
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-git-0");
    (repo, rt)
}

fn rendered(texts: &[&str]) -> (Repo, Runtime<State>) {
    let (repo, mut rt) = opened(texts);
    click(&mut rt, PAGE);
    settle(&mut rt);
    (repo, rt)
}

/// The added text and the removed text, as the page marks them.
fn marks(rt: &Runtime<State>) -> (Vec<String>, Vec<String>) {
    let (text, marks) = rt.state.history.page_marks().expect("a marked page");
    (
        marks.added.iter().map(|r| text[r.clone()].into()).collect(),
        marks.removed.iter().map(|r| r.text.clone()).collect(),
    )
}

/// The keys starting with `prefix`, top to bottom.
fn keys(rt: &Runtime<State>, prefix: &str) -> Vec<String> {
    let mut found: Vec<(f32, String)> = rt
        .elements()
        .into_iter()
        .filter_map(|e| Some((e.rect[1], e.key?)))
        .filter(|(_, key)| key.starts_with(prefix))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, key)| key).collect()
}

/// Where `part` of the page's text is drawn, from the top left of the field.
fn placed(rt: &Runtime<State>, part: &str) -> [f32; 2] {
    let (text, _) = rt.state.history.page_marks().unwrap();
    let from = text.find(part).unwrap();
    let rect = rt.text_range_rects(FIELD, from..from + part.len())[0];
    let field = element(rt, FIELD).rect;
    [rect[0] - field[0], rect[1] - field[1]]
}

/// Which view the preview pane holds.
fn view(rt: &Runtime<State>) -> (bool, bool) {
    let both = (
        rt.find("history-rendered").is_some(),
        rt.find("history-diff").is_some(),
    );
    assert!(both.0 != both.1, "one view: {both:?}");
    (both.0, both.1)
}

#[test]
fn the_two_choices_are_independent_and_kept() {
    let (_repo, mut rt) = opened(&["one\n", "two\n", "three\n"]);
    click(&mut rt, "history-git-1");
    // As History looks before anything is chosen.
    assert!(checked(&rt, DELTA) && checked(&rt, SOURCE));
    for (choice, net, page) in [
        (NET, true, false),
        (PAGE, true, true),
        (DELTA, false, true),
        (SOURCE, false, false),
    ] {
        click(&mut rt, choice);
        assert_eq!(
            (checked(&rt, NET), checked(&rt, DELTA)),
            (net, !net),
            "{choice}"
        );
        assert_eq!(
            (checked(&rt, PAGE), checked(&rt, SOURCE)),
            (page, !page),
            "{choice}"
        );
        assert_eq!(view(&rt), (page, !page), "{choice}");
        let caption = element(&rt, "history-caption").text.unwrap();
        assert_eq!(caption.contains("→ Now"), net, "{choice}: {caption}");
    }
    click(&mut rt, NET);
    click(&mut rt, PAGE);
    // Across versions.
    click(&mut rt, "history-git-2");
    assert!(checked(&rt, NET) && checked(&rt, PAGE));
    // Across reopening.
    press(&mut rt, Key::Escape);
    show(&mut rt);
    click(&mut rt, "history-git-0");
    assert!(checked(&rt, NET) && checked(&rt, PAGE));
}

#[test]
fn each_group_is_a_named_radio_group_that_arrows_move_within() {
    let (_repo, mut rt) = opened(&["one\n", "two\n"]);
    let tree = rt.accessibility_tree();
    for name in ["Compare with", "Show as"] {
        let found = tree.nodes.iter().find(|(_, n)| n.label() == Some(name));
        let role = found.map(|(_, n)| format!("{:?}", n.role()));
        assert_eq!(role.as_deref(), Some("RadioGroup"), "{name}");
    }
    let row = entries(&rt);
    let selected = |rt: &Runtime<State>| super::two::chosen(rt);
    let before = selected(&rt);
    click(&mut rt, DELTA);
    // The arrows are the group's while it has the keyboard, not the list's.
    rt.update(|_, tx| tx.focus(DELTA, true));
    settle(&mut rt);
    press(&mut rt, Key::Right);
    assert!(checked(&rt, NET));
    assert!(element(&rt, NET).focused);
    press(&mut rt, Key::Left);
    assert!(checked(&rt, DELTA));
    assert_eq!(selected(&rt), before);
    assert_eq!(entries(&rt), row);
}

#[test]
fn the_controls_stay_put_when_the_unmodified_button_comes_and_goes() {
    let filler: String = (0..30).map(|i| format!("line {i}\n")).collect();
    let (old, new) = (format!("{filler}a\n"), format!("{filler}b\n"));
    let (_repo, mut rt) = opened(&[&old, &new]);
    let at = |rt: &Runtime<State>| {
        [DELTA, NET, PAGE, SOURCE, "history-restore"].map(|key| element(rt, key).target)
    };
    assert!(rt.find("history-unmodified").is_some());
    let before = at(&rt);
    assert_eq!(element(&rt, "history-compare").target[3], 24.0);
    assert_eq!(before[4][3], 24.0, "as tall as Restore");
    click(&mut rt, PAGE);
    assert!(rt.find("history-unmodified").is_none());
    assert_eq!(at(&rt), before);
}

#[test]
fn the_page_marks_what_the_diff_holds() {
    let (_repo, rt) = rendered(&[OLD, NEW]);
    let (added, removed) = marks(&rt);
    let has = |all: &[String], part: &str| all.iter().any(|t| t.contains(part));
    assert!(has(&added, "and "), "{added:?}");
    assert!(has(&added, "**"), "{added:?}");
    assert!(has(&added, "9"), "{added:?}");
    assert!(has(&added, "z"), "{added:?}");
    assert!(
        has(&removed, "A paragraph that will be dropped."),
        "{removed:?}"
    );
    assert!(has(&removed, "- old entry"), "{removed:?}");
    // One mark for each place, each named for what it holds.
    let notes = keys(&rt, "history-removal-");
    assert_eq!(notes.len(), removed.len(), "{removed:?}");
    let labels: Vec<String> = notes
        .iter()
        .map(|k| element(&rt, k).label.unwrap())
        .collect();
    assert_eq!(labels[0], "Removed: A paragraph that will be dropped.");
    assert_eq!(
        element(&rt, &notes[0]).help.as_deref(),
        Some(labels[0].as_str())
    );
    // The dropped paragraph's mark is below the heading, where the next paragraph starts.
    let mark = element(&rt, &notes[0]).rect;
    let field = element(&rt, FIELD).rect;
    let middle = mark[1] + mark[3] / 2.0 - field[1];
    assert!(middle > placed(&rt, "Field")[1], "{middle}");
    assert!(middle < placed(&rt, "Read")[1] + mark[3], "{middle}");
    // Widgets (the table and the math) carry a bar on their edge.
    assert_eq!(keys(&rt, "history-edge-").len(), 2);
}

#[test]
fn a_removal_mark_stands_where_the_words_were() {
    let (_repo, rt) = rendered(&[
        "Zürich **and** 東京 keep the old bridge.\n",
        "Zürich **and** 東京 keep the bridge.\n",
    ]);
    assert_eq!(marks(&rt), (vec![], vec!["old ".to_owned()]));
    let note = element(&rt, &keys(&rt, "history-removal-")[0]).rect;
    let field = element(&rt, FIELD).rect;
    let middle = note[0] + note[2] / 2.0 - field[0];
    assert!((middle - placed(&rt, "bridge")[0]).abs() <= 3.0, "{middle}");
}

#[test]
fn front_matter_and_code_are_marked_in_place() {
    let old = "---\ntags: [a]\n---\ntext\n\n```rust\nlet depth = 4;\n```\n";
    let new = "---\ntags: [a, b]\n---\ntext\n\n```rust\nlet depth = 9;\n```\n\n---\n";
    let (_repo, rt) = rendered(&[old, new]);
    let (added, removed) = marks(&rt);
    assert!(added.iter().any(|t| t.contains('b')), "{added:?}");
    assert!(added.iter().any(|t| t.contains('9')), "{added:?}");
    assert!(removed.contains(&"4".to_owned()), "{removed:?}");
    // A new rule has nothing to tint, so its edge says so.
    assert!(rt.find("history-bar-0").is_some());
    assert!(rt.find("history-bar-1").is_none());
}

#[test]
fn marks_never_move_the_text() {
    let (_repo, mut rt) = rendered(&[OLD, NEW]);
    let parts = ["Read", "lamp", "The last line stays."];
    let marked = parts.map(|part| placed(&rt, part));
    // Against the note now, the same text has nothing to mark.
    click(&mut rt, NET);
    assert_eq!(marks(&rt), (vec![], vec![]));
    assert_eq!(
        element(&rt, "history-same").text.as_deref(),
        Some("The text is the same as now.")
    );
    assert_eq!(parts.map(|part| placed(&rt, part)), marked);
}

#[test]
fn two_rows_and_the_undo_tree_mark_the_newer_text() {
    let (_repo, mut rt) = rendered(&["one two\n", "one two three\n", "one three\n"]);
    click(&mut rt, "history-git-2");
    shift_click(&mut rt, "history-git-0");
    let (added, removed) = marks(&rt);
    assert_eq!(
        (added, removed),
        (vec!["three".to_owned()], vec!["two".to_owned()])
    );
    assert!(!checked(&rt, DELTA) && !checked(&rt, NET));
    assert!(checked(&rt, PAGE));
    assert!(rt.find("history-compare-thumb").is_none());
    click(&mut rt, SOURCE);
    assert_eq!(view(&rt), (false, true));

    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, "first. ");
    pause(&mut rt, 10);
    type_text(&mut rt, "second. ");
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    click(&mut rt, PAGE);
    click(&mut rt, "history-step-1");
    let (added, _) = marks(&rt);
    assert_eq!(added, ["second. "]);
}

#[test]
fn a_phrase_only_the_older_text_had_is_found_on_its_mark() {
    let filler: String = (0..60).map(|i| format!("line {i}\n\n")).collect();
    let old = format!("{filler}the heron left\n");
    let new = format!("{filler}left\n");
    let (_repo, mut rt) = rendered(&[&old, &new]);
    click(&mut rt, "history-query");
    type_text(&mut rt, "heron");
    settle(&mut rt);
    click(&mut rt, "history-git-0");
    // A second frame draws what the first laid out.
    settle(&mut rt);
    let note = element(&rt, &keys(&rt, "history-removal-")[0]).rect;
    let page = element(&rt, "history-rendered").rect;
    assert!(
        note[1] >= page[1] && note[1] + note[3] <= page[1] + page[3],
        "scrolled to: {note:?} in {page:?}"
    );
}

#[test]
fn a_change_is_put_back_from_the_page() {
    let (_repo, mut rt) = rendered(&["one\n\nkeep\n\ntwo\n", "ONE\n\nkeep\n\ntwo\n"]);
    let buttons = keys(&rt, "history-put-back-");
    assert_eq!(buttons.len(), 1);
    click(&mut rt, &buttons[0]);
    assert_eq!(text(&rt), "one\n\nkeep\n\ntwo\n");
    assert!(rt.state.history.open());
}

#[test]
fn the_first_version_has_nothing_to_put_back() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "first words\n");
    repo.write("other words\n");
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-git-0");
    // Nothing came before it, so putting "back" would only delete it.
    for choice in [SOURCE, PAGE] {
        click(&mut rt, choice);
        assert!(keys(&rt, "history-put-back-").is_empty(), "{choice}");
    }
}

#[test]
fn a_very_long_version_is_left_to_source() {
    let long = "words on a line\n".repeat(20_000);
    let (_repo, rt) = rendered(&["short\n", &long]);
    assert!(preview_text(&rt).contains("too long to render"));
}

#[test]
fn a_row_says_that_shift_compares() {
    let (_repo, rt) = opened(&["one\n", "two\n"]);
    let help = element(&rt, "history-git-0").help.unwrap();
    assert!(
        help.ends_with("\n⇧-click to compare with the selected row"),
        "{help}"
    );
}
