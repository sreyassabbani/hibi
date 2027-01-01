//! How the preview shows what is selected, and the marks the formatted comparison carries.

use super::compare::{Repo, show};
use super::two::shift_click;
use super::*;

const PAGE: &str = "history-show-rendered";
const SOURCE: &str = "history-show-source";
const FIELD: &str = "history-version-text";

const OLD: &str = "# Field\n\nA paragraph that will be dropped.\n\nRead [the guide](https://a.example) in Zürich 東京.\n\n- lamp\n- old entry\n\n| Site | Depth |\n| --- | --- |\n| north | 4 |\n\n$$\nx + y\n$$\n\nThe last line stays.\n";
const NEW: &str = "# Field\n\nRead [the guide](https://a.example) in Zürich and 東京.\n\n- **lamp**\n\n| Site | Depth |\n| --- | --- |\n| north | 9 |\n\n$$\nx + z\n$$\n\nThe last line stays.\n";

/// History open over commits of `texts`, oldest first, with the last one the note now,
/// comparing the newest commit with the one before.
fn opened(texts: &[&str]) -> (Repo, Runtime<State>) {
    let repo = Repo::new();
    for (day, text) in texts.iter().enumerate() {
        repo.backup(&format!("2025-03-{:02}T10:00:00", day + 1), text);
    }
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-git-0");
    against_before(&mut rt);
    (repo, rt)
}

fn rendered(texts: &[&str]) -> (Repo, Runtime<State>) {
    let (repo, mut rt) = opened(texts);
    click(&mut rt, PAGE);
    settle(&mut rt);
    (repo, rt)
}

/// The added text and the removed text, as the page marks them: words, then whole blocks.
fn marks(rt: &Runtime<State>) -> (Vec<String>, Vec<String>) {
    let page = rt.state.history.page_shown().expect("a page");
    let composite = &page.composite;
    let said = |words: &[std::ops::Range<usize>], blocks: &[std::ops::Range<usize>]| {
        words
            .iter()
            .chain(blocks)
            .map(|r| page.text()[r.clone()].to_owned())
            .collect()
    };
    (
        said(&composite.added, &composite.new_blocks),
        said(&composite.removed, &composite.old_blocks),
    )
}

/// What each change of the page is read out as.
fn read_out(rt: &Runtime<State>) -> Vec<String> {
    keys(rt, "history-change-")
        .iter()
        .map(|k| element(rt, k).label.unwrap())
        .collect()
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
    let text = rt.state.history.page_shown().expect("a page").text();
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
fn how_it_is_shown_is_chosen_and_kept() {
    let (_repo, mut rt) = opened(&["one\n", "two\n", "three\n"]);
    click(&mut rt, "history-git-1");
    assert!(checked(&rt, SOURCE));
    click(&mut rt, PAGE);
    assert!(checked(&rt, PAGE) && !checked(&rt, SOURCE));
    assert!(rt.find("history-rendered").is_some());
    // Across versions, comparisons and reopening.
    click(&mut rt, "history-git-2");
    assert!(checked(&rt, PAGE));
    against_now(&mut rt);
    assert_eq!(view(&rt), (true, false));
    click(&mut rt, SOURCE);
    assert_eq!(view(&rt), (false, true));
    click(&mut rt, PAGE);
    press(&mut rt, Key::Escape);
    show(&mut rt);
    assert!(checked(&rt, PAGE));
}

#[test]
fn how_it_is_shown_is_a_named_radio_group_that_arrows_move_within() {
    let (_repo, mut rt) = opened(&["one\n", "two\n"]);
    let tree = rt.accessibility_tree();
    let found = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Show as"));
    let role = found.map(|(_, n)| format!("{:?}", n.role()));
    assert_eq!(role.as_deref(), Some("RadioGroup"));
    let row = entries(&rt);
    let before = super::two::chosen(&rt);
    click(&mut rt, SOURCE);
    // The arrows are the group's while it has the keyboard, not the list's.
    rt.update(|_, tx| tx.focus(SOURCE, true));
    settle(&mut rt);
    press(&mut rt, Key::Left);
    assert!(checked(&rt, PAGE));
    assert!(element(&rt, PAGE).focused);
    press(&mut rt, Key::Right);
    assert!(checked(&rt, SOURCE));
    assert_eq!(super::two::chosen(&rt), before);
    assert_eq!(entries(&rt), row);
}

#[test]
fn the_controls_stay_put_when_the_unmodified_button_comes_and_goes() {
    let filler: String = (0..30).map(|i| format!("line {i}\n")).collect();
    let (old, new) = (format!("{filler}a\n"), format!("{filler}b\n"));
    let (_repo, mut rt) = opened(&[&old, &new]);
    let at =
        |rt: &Runtime<State>| [PAGE, SOURCE, "history-restore"].map(|key| element(rt, key).target);
    assert!(rt.find("history-unmodified").is_some());
    let before = at(&rt);
    assert_eq!(element(&rt, "history-show").target[3], 24.0);
    assert_eq!(before[2][3], 24.0, "as tall as Restore");
    click(&mut rt, PAGE);
    assert!(rt.find("history-unmodified").is_none());
    assert_eq!(at(&rt), before);
}

#[test]
fn removed_writing_stays_on_the_page_and_is_read_out() {
    let (_repo, rt) = rendered(&[OLD, NEW]);
    let (added, removed) = marks(&rt);
    let has = |all: &[String], part: &str| all.iter().any(|t| t.contains(part));
    assert!(
        has(&removed, "A paragraph that will be dropped."),
        "{removed:?}"
    );
    assert!(has(&removed, "old entry"), "{removed:?}");
    assert!(added.contains(&"and".to_owned()), "{added:?}");
    // Both tables and both formulas, the old before the new.
    let page = rt.state.history.page_shown().unwrap().text();
    let (four, nine) = (page.find("| north | 4 |"), page.find("| north | 9 |"));
    assert!(four.is_some() && four < nine, "{page}");
    assert!(page.find("x + y").unwrap() < page.find("x + z").unwrap());
    assert_eq!(keys(&rt, "history-edge-").len(), 4);
    let said = read_out(&rt);
    assert!(
        said.iter()
            .any(|s| s == "Removed: A paragraph that will be dropped."),
        "{said:?}"
    );
    // A word that only became bold is named, over the word.
    let made = element(&rt, "history-formatted-0");
    assert_eq!(made.help.as_deref(), Some("Made bold"));
    assert_eq!(made.label.as_deref(), Some("Made bold"));
    let lamp = placed(&rt, "lamp");
    let field = element(&rt, FIELD).rect;
    assert!((made.rect[0] - field[0] - lamp[0]).abs() <= 8.0, "{made:?}");
    assert!((made.rect[1] - field[1] - lamp[1]).abs() <= 8.0, "{made:?}");
}

#[test]
fn a_word_taken_out_stands_where_it_was() {
    let (_repo, rt) = rendered(&[
        "Zürich **and** 東京 keep the old bridge.\n",
        "Zürich **and** 東京 keep the bridge.\n",
    ]);
    assert_eq!(marks(&rt), (vec![], vec!["old".to_owned()]));
    assert!(placed(&rt, "keep")[0] < placed(&rt, "old")[0]);
    assert!(placed(&rt, "old")[0] < placed(&rt, "bridge")[0]);
    assert_eq!(read_out(&rt), ["Removed: old"]);
}

#[test]
fn front_matter_and_code_are_compared_in_place() {
    let old = "---\ntags: [a]\n---\ntext\n\n```rust\nlet depth = 4;\n```\n";
    let new = "---\ntags: [a, b]\n---\ntext\n\n```rust\nlet depth = 9;\n```\n\n---\n";
    let (_repo, rt) = rendered(&[old, new]);
    let (added, removed) = marks(&rt);
    assert!(added.iter().any(|t| t.contains("[a, b]")), "{added:?}");
    assert!(removed.iter().any(|t| t.contains("[a]")), "{removed:?}");
    assert!(added.contains(&"let depth = 9;".to_owned()), "{added:?}");
    assert!(
        removed.contains(&"let depth = 4;".to_owned()),
        "{removed:?}"
    );
    assert!(added.contains(&"---".to_owned()), "a new rule: {added:?}");
}

#[test]
fn a_moved_paragraph_is_shown_once_and_says_so() {
    let kept = "This paragraph is long enough to be recognized when it moves.";
    let old = format!("{kept}\n\nOne.\n\nTwo.\n\nThree.\n");
    let new = format!("One.\n\nTwo.\n\nThree.\n\n{kept}\n");
    let (_repo, rt) = rendered(&[&old, &new]);
    assert_eq!(marks(&rt), (vec![], vec![]));
    let page = rt.state.history.page_shown().unwrap().text();
    assert_eq!(page.matches(kept).count(), 1);
    assert_eq!(
        element(&rt, "history-moved-0").label.as_deref(),
        Some("Moved here")
    );
}

#[test]
fn one_version_alone_has_no_marks() {
    let (_repo, mut rt) = rendered(&[OLD, NEW]);
    click(&mut rt, "history-git-0");
    assert_eq!(marks(&rt), (vec![], vec![]));
    assert_eq!(rt.state.history.page_shown().unwrap().text(), NEW);
    assert!(keys(&rt, "history-change-").is_empty());
    assert!(keys(&rt, "history-put-back-").is_empty());
    assert!(keys(&rt, "history-edge-").is_empty());
}

#[test]
fn comparing_with_the_same_text_marks_nothing() {
    let (_repo, mut rt) = rendered(&[OLD, NEW]);
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    assert_eq!(marks(&rt), (vec![], vec![]));
    assert_eq!(
        element(&rt, "history-same").text.as_deref(),
        Some("Both have the same text.")
    );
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
    assert!(checked(&rt, PAGE));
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
    shift_click(&mut rt, "history-step-0");
    let (added, _) = marks(&rt);
    assert_eq!(added, ["second."]);
}

#[test]
fn a_phrase_only_the_older_text_had_is_found_where_it_was() {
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
    let text = rt.state.history.page_shown().unwrap().text();
    let from = text.find("heron").unwrap();
    let word = rt.text_range_rects(FIELD, from..from + 5)[0];
    let page = element(&rt, "history-rendered").rect;
    assert!(
        word[1] >= page[1] && word[1] + word[3] <= page[1] + page[3],
        "scrolled to: {word:?} in {page:?}"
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
