//! History of a selection: the passage followed back, shown alone, restored and put back.

use super::compare::Repo;
use super::*;
use crate::panes::View;
use std::time::{Duration, Instant};

const BEFORE: &str = "# Notes\n\nIntro line.\n\nOutro.\n";
const MAT: &str = "# Notes\n\nIntro line.\n\nThe cat sat on the mat.\n\nOutro.\n";
const MAT_LATER: &str = "# Notes\n\nIntro changed.\n\nThe cat sat on the mat.\n\nOutro.\n";
const DOG: &str = "# Notes\n\nIntro changed.\n\nThe dog sat on the mat.\n\nOutro.\n";
const RUG: &str = "# Notes\n\nIntro changed.\n\nThe dog sat on the rug.\n\nOutro more.\n";
const PASSAGE: &str = "The dog sat on the rug.";

/// Five commits, a day apart: `history-git-0` is [`RUG`] and `history-git-4` [`BEFORE`].
/// The passage appeared in `git-3`, and `git-2` and `git-4` didn't change it.
fn story() -> Repo {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", BEFORE);
    repo.backup("2025-03-02T10:00:00", MAT);
    repo.backup("2025-03-03T10:00:00", MAT_LATER);
    repo.backup("2025-03-04T10:00:00", DOG);
    repo.backup("2025-03-05T10:00:00", RUG);
    repo
}

/// Selects the first `phrase` of the note in use.
fn select(rt: &mut Runtime<State>, phrase: &str) {
    let phrase = phrase.to_owned();
    rt.update(move |s, _| {
        let note = s.active_note().expect("a note");
        let edit = &mut s.notes[note].edit;
        let at = edit.text.find(&phrase).expect("the phrase");
        edit.set_selection(at, at + phrase.len());
    });
    settle(rt);
}

/// History of `phrase`, once Git is read.
fn of(rt: &mut Runtime<State>, phrase: &str) {
    select(rt, phrase);
    rt.update(crate::history::show_selection);
    wait_for(rt, "git commits", |rt| {
        !rt.state.history.loading() && !entries(rt).is_empty()
    });
    settle(rt);
}

fn scoped(rt: &Runtime<State>) -> bool {
    rt.find("history-scope").is_some()
}

/// The diff's line numbers, old then new, for each changed line in order.
fn numbers(rt: &Runtime<State>) -> Vec<(String, String)> {
    let elements = rt.elements();
    let mut lines: Vec<(f32, String, String)> = elements
        .iter()
        .filter(|e| {
            e.key.as_deref().is_some_and(|k| {
                k.starts_with("history-diff-line-added-")
                    || k.starts_with("history-diff-line-removed-")
            })
        })
        .map(|row| {
            let cell = |side: &str| {
                let key = row.key.as_deref().unwrap().replace("-line-", side);
                label(rt, &key)
            };
            (row.target[1], cell("-old-"), cell("-new-"))
        })
        .collect();
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines.into_iter().map(|(_, a, b)| (a, b)).collect()
}

fn pair(old: &str, new: &str) -> (String, String) {
    (old.to_owned(), new.to_owned())
}

#[test]
fn only_the_moments_that_changed_the_passage_are_listed_and_it_shows_alone() {
    let repo = story();
    let mut rt = repo.open();
    of(&mut rt, PASSAGE);
    assert!(scoped(&rt));
    assert_eq!(
        entries(&rt),
        ["history-git-0", "history-git-1", "history-git-3"]
    );
    assert_eq!(element(&rt, "history-count").text.unwrap(), "3");
    // The newest version of the passage alone, numbered where it stands.
    assert_eq!(super::compare::source_lines(&rt), [PASSAGE]);
    assert_eq!(label(&rt, "history-source-number-1"), "5");
    assert!(
        element(&rt, "history-caption")
            .text
            .unwrap()
            .ends_with("6 words")
    );
    // Against the one before it that changed the passage.
    against_before(&mut rt);
    let preview = preview_text(&rt);
    assert!(preview.contains("The dog sat on the "), "{preview}");
    assert!(!preview.contains("Outro"), "{preview}");
    assert!(!preview.contains("Intro"), "{preview}");
    // Real line numbers.
    assert_eq!(numbers(&rt), [pair("5", ""), pair("", "5")]);

    // A version shown alone has nothing to put back.
    click(&mut rt, "history-git-3");
    assert_eq!(label(&rt, "history-source-number-1"), "5");
    assert!(rt.elements().iter().all(|e| {
        !e.key
            .as_deref()
            .is_some_and(|k| k.starts_with("history-put-back"))
    }));
    // A comparison, formatted, is of the passage too.
    against_now(&mut rt);
    assert!(!preview_text(&rt).contains("Intro"));
    show_as(&mut rt, "rendered");
    assert_eq!(
        rt.state
            .history
            .page_shown()
            .map(|page| page.text().to_owned()),
        Some("The cat dog sat on the mat rug.".to_owned())
    );
}

#[test]
fn restore_replaces_only_the_passage_as_one_edit() {
    let repo = story();
    let mut rt = repo.open();
    of(&mut rt, PASSAGE);
    click(&mut rt, "history-git-3");
    let button = element(&rt, "history-restore");
    assert_eq!(
        label(&rt, "history-restore"),
        "Restore passage · Mar 2, 2025"
    );
    assert_eq!(
        button.label.as_deref(),
        Some("Restore passage from Mar 2, 2025, 10:00 AM")
    );
    assert_eq!(button.help.as_deref(), button.label.as_deref());
    click(&mut rt, "history-restore");
    assert!(!rt.state.history.open());
    let expected = RUG.replace(PASSAGE, "The cat sat on the mat.");
    assert_eq!(text(&rt), expected);
    // What was put back is selected, ready to be asked about again.
    let edit = &rt.state.notes[0].edit;
    assert_eq!(
        &edit.text[edit.anchor..edit.focus],
        "The cat sat on the mat."
    );
    command(&mut rt, 'z');
    assert_eq!(text(&rt), RUG);
}

#[test]
fn the_restore_button_keeps_its_place_as_the_selection_moves() {
    let repo = story();
    let mut rt = repo.open();
    of(&mut rt, PASSAGE);
    let at = element(&rt, "history-show").rect;
    for row in ["history-git-1", "history-git-3", "history-git-0"] {
        click(&mut rt, row);
        assert_eq!(element(&rt, "history-show").rect, at, "{row}");
    }
}

#[test]
fn a_narrow_footer_still_dates_the_passage_button() {
    let repo = story();
    let mut state = State::load(None).unwrap();
    state.use_recents(Recents::new(&repo.0.support()));
    state.open_workspace(&repo.0.0.join("workspace")).unwrap();
    let mut rt = app(state).headless_runtime((680.0, 420.0), Env::new(true, 2.0));
    rt.frame(0.0);
    click(&mut rt, "Alpha.md");
    of(&mut rt, PASSAGE);
    click(&mut rt, "history-git-3");
    assert_eq!(
        label(&rt, "history-restore"),
        "Restore passage · Mar 2, 2025"
    );
    let button = element(&rt, "history-restore").rect;
    assert!(
        button[0] >= 0.0 && button[0] + button[2] <= 680.0,
        "{button:?}"
    );
}

#[test]
fn the_chip_shows_the_whole_note_again_on_the_same_version() {
    let repo = story();
    let mut rt = repo.open();
    of(&mut rt, PASSAGE);
    click(&mut rt, "history-git-1");
    click(&mut rt, "history-scope-close");
    assert!(!scoped(&rt));
    assert_eq!(entries(&rt).len(), 5);
    assert_eq!(super::two::chosen(&rt), ["history-git-1"]);
    assert!(preview_text(&rt).contains("unmodified line") || preview_text(&rt).contains("Intro"));
    // Escape still closes History.
    press(&mut rt, Key::Escape);
    assert!(!rt.state.history.open());

    of(&mut rt, PASSAGE);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.history.open());
}

#[test]
fn the_whole_note_selected_is_plain_history_and_blank_space_is_nothing() {
    let repo = story();
    let mut rt = repo.open();
    select(&mut rt, RUG);
    rt.update(crate::history::show_selection);
    wait_for(&mut rt, "git", |rt| entries(rt).len() == 5);
    assert!(!scoped(&rt));
    press(&mut rt, Key::Escape);
    select(&mut rt, "\n\n");
    rt.update(crate::history::show_selection);
    settle(&mut rt);
    assert!(!rt.state.history.open());
}

#[test]
fn a_change_from_outside_is_never_written_over() {
    let repo = story();
    let mut rt = repo.open();
    of(&mut rt, PASSAGE);
    click(&mut rt, "history-git-3");
    repo.write("replaced\n");
    rt.state.reload_from_disk(0);
    settle(&mut rt);
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), "replaced\n");
    assert_eq!(
        element(&rt, "history-error").text.as_deref(),
        Some("The note changed while History was open. Open it again.")
    );
}

#[test]
fn a_change_put_back_stays_in_the_passage_and_the_list_still_follows_it() {
    let repo = Repo::new();
    let old = "top\n\nalpha one\nbeta two\ngamma three\n\nbottom\n";
    let new = "top\n\nalpha 1\nbeta two\ngamma 3\n\nbottom\n";
    repo.backup("2025-03-01T10:00:00", old);
    repo.backup("2025-03-02T10:00:00", new);
    let mut rt = repo.open();
    of(&mut rt, "alpha 1\nbeta two\ngamma 3");
    click(&mut rt, "history-git-1");
    against_now(&mut rt);
    let puts = |rt: &Runtime<State>| {
        let mut found: Vec<(f32, String, String)> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("history-put-back-"))
            })
            .map(|e| (e.rect[1], e.key.unwrap(), e.label.unwrap()))
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found
    };
    let buttons = puts(&rt);
    assert_eq!(
        buttons.iter().map(|b| b.2.as_str()).collect::<Vec<_>>(),
        ["Put this back, line 3", "Put this back, line 5"]
    );
    click(&mut rt, &buttons[0].1.clone());
    assert_eq!(text(&rt), new.replace("alpha 1", "alpha one"));
    assert!(rt.state.history.open());
    assert!(rt.find("history-error").is_none());
    assert!(scoped(&rt));
    assert_eq!(entries(&rt), ["history-git-0", "history-git-1"]);
    let second = puts(&rt);
    click(&mut rt, &second[0].1.clone());
    assert_eq!(text(&rt), old);
    // The passage is found from the edits, so Restore still knows it.
    assert!(element(&rt, "history-restore").disabled);
    click(&mut rt, "history-git-0");
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), new);
}

#[test]
fn a_formatted_selection_takes_the_marks_it_hides() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "A strong word here.\n\nTail.\n");
    repo.backup("2025-03-02T10:00:00", "A **strong** word here.\n\nTail.\n");
    let mut rt = repo.open();
    of(&mut rt, "strong");
    assert_eq!(entries(&rt), ["history-git-0", "history-git-1"]);
    let preview = preview_text(&rt);
    assert!(preview.contains("**strong**"), "{preview}");
    click(&mut rt, "history-git-1");
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), "A strong word here.\n\nTail.\n");
}

#[test]
fn a_part_of_code_math_or_a_table_is_rendered_as_it_is_there() {
    let before = "```rust\nfn a() {}\nlet depth = 4;\n```\n\n| a | b |\n| --- | --- |\n| one | 2 |\n| north | 4 |\n\n$$\nx + 1\ny + 2\n$$\n";
    let after = before
        .replace("depth = 4", "depth = 9")
        .replace("north | 4", "north | 9")
        .replace("y + 2", "y + 3");
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", before);
    repo.backup("2025-03-02T10:00:00", &after);
    let mut rt = repo.open();
    for (selected, rendered) in [
        ("let depth = 9;", "```rust\nlet depth = 9;\n```"),
        ("| north | 9 |", "| a | b |\n| --- | --- |\n| north | 9 |"),
        ("y + 3", "$$\ny + 3\n$$"),
    ] {
        of(&mut rt, selected);
        assert_eq!(
            entries(&rt),
            ["history-git-0", "history-git-1"],
            "{selected}"
        );
        show_as(&mut rt, "rendered");
        let page = rt
            .state
            .history
            .page_shown()
            .map(|page| page.text().to_owned());
        assert_eq!(page.as_deref(), Some(rendered));
        show_as(&mut rt, "source");
        press(&mut rt, Key::Escape);
    }
}

#[test]
fn search_and_two_rows_work_on_the_passage_alone() {
    let repo = story();
    let mut rt = repo.open();
    of(&mut rt, PASSAGE);
    click(&mut rt, "history-query");
    type_text(&mut rt, "changed");
    // Only the rest of the note ever had it.
    assert_eq!(entries(&rt), Vec::<String>::new());
    press(&mut rt, Key::Escape);
    of(&mut rt, PASSAGE);
    click(&mut rt, "history-query");
    type_text(&mut rt, "cat");
    assert_eq!(entries(&rt), ["history-git-1", "history-git-3"]);
    press(&mut rt, Key::Escape);
    of(&mut rt, PASSAGE);
    super::two::shift_click(&mut rt, "history-git-3");
    let preview = preview_text(&rt);
    assert!(
        preview.contains("mat") && preview.contains("rug"),
        "{preview}"
    );
    assert!(!preview.contains("Outro"), "{preview}");
}

#[test]
fn the_palette_and_the_editor_menu_offer_it_only_with_text_selected() {
    let repo = story();
    let mut rt = repo.open();
    let editor = rt.state.editor();
    rt.click(editor);
    command(&mut rt, 'k');
    type_text(&mut rt, "history of sel");
    settle(&mut rt);
    let listed = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("History of selection"))
    };
    assert!(!listed(&rt));
    press(&mut rt, Key::Escape);

    let menu = |rt: &mut Runtime<State>| {
        press(rt, Key::ContextMenu);
        let enabled = rt
            .popup_menu()
            .and_then(|menu| menu.find("history-selection"))
            .map(|item| item.enabled);
        assert!(rt.popup_menu().and_then(|menu| menu.find("copy")).is_some());
        enabled
    };
    assert_eq!(menu(&mut rt), Some(false));
    rt.resolve_popup(None).unwrap();
    settle(&mut rt);

    select(&mut rt, "Outro more.");
    command(&mut rt, 'k');
    type_text(&mut rt, "history of sel");
    settle(&mut rt);
    assert!(listed(&rt));
    press(&mut rt, Key::Enter);
    assert!(rt.state.history.open() && scoped(&rt));
    press(&mut rt, Key::Escape);

    // From the menu, over the selection, opened by the Menu key.
    rt.click(editor);
    select(&mut rt, "Intro changed.");
    press(&mut rt, Key::ContextMenu);
    rt.resolve_popup(Some("history-selection")).unwrap();
    settle(&mut rt);
    assert!(rt.state.history.open() && scoped(&rt));
}

#[test]
fn each_pane_of_a_split_asks_about_its_own_selection() {
    let repo = story();
    let mut rt = repo.open();
    split(&mut rt);
    let index = rt.state.active_note().unwrap();
    for view in ["formatted", "source"] {
        assert_eq!(rt.state.in_source(index), view == "source");
        select(&mut rt, PASSAGE);
        rt.update(crate::history::show_selection);
        wait_for(&mut rt, "git", |rt| !rt.state.history.loading());
        settle(&mut rt);
        assert!(scoped(&rt), "{view}");
        assert_eq!(
            entries(&rt),
            ["history-git-0", "history-git-1", "history-git-3"],
            "{view}"
        );
        press(&mut rt, Key::Escape);
        rt.update(|s, tx| s.show_view(View::Source, tx));
        settle(&mut rt);
    }
}

#[test]
fn multi_byte_writing_under_front_matter_is_followed_and_restored_exactly() {
    let text = |title: &str, line: &str| {
        format!("---\ntitle: {title}\n---\n\nÉté 🌊 first.\n\n{line}\n\nFin.\n")
    };
    let repo = Repo::new();
    repo.backup(
        "2025-03-01T10:00:00",
        text("a", "Le café — très chaud 🔥 ici."),
    );
    repo.backup(
        "2025-03-02T10:00:00",
        text("b", "Le café — très chaud 🔥 ici."),
    );
    repo.backup(
        "2025-03-03T10:00:00",
        text("b", "Le café — très froid 🧊 ici."),
    );
    let mut rt = repo.open();
    of(&mut rt, "Le café — très froid 🧊 ici.");
    assert_eq!(entries(&rt), ["history-git-0", "history-git-2"]);
    click(&mut rt, "history-git-2");
    click(&mut rt, "history-restore");
    assert_eq!(self::text(&rt), text("b", "Le café — très chaud 🔥 ici."));
    // Front matter is a passage like any other.
    of(&mut rt, "title: b");
    assert!(scoped(&rt));
    assert!(entries(&rt).contains(&"history-git-1".to_owned()));
}

#[test]
fn a_passage_is_followed_to_where_it_was_moved_from() {
    let kept = "Waves carry energy and not matter.";
    let repo = Repo::new();
    repo.backup(
        "2025-03-01T10:00:00",
        format!("One.\n\n{kept}\n\nTwo.\n\nThree.\n\nFour.\n\nFive.\n"),
    );
    repo.backup(
        "2025-03-02T10:00:00",
        format!("One.\n\nTwo.\n\nThree.\n\nFour.\n\nFive.\n\n{kept}\n"),
    );
    let mut rt = repo.open();
    of(&mut rt, kept);
    // Moving it didn't change it, so it only appeared once.
    assert_eq!(entries(&rt), ["history-git-1"]);
    assert_eq!(label(&rt, "history-source-number-1"), "3");
}

#[test]
fn a_passage_taken_out_and_written_again_starts_at_the_rewrite() {
    let kept = "Waves carry energy and not matter.";
    let with = format!("One.\n\n{kept}\n\nTwo.\n");
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", &with);
    repo.backup("2025-03-02T10:00:00", "One.\n\nTwo.\n");
    repo.backup("2025-03-03T10:00:00", &with);
    let mut rt = repo.open();
    of(&mut rt, kept);
    assert_eq!(entries(&rt), ["history-git-0"]);
}

#[test]
fn a_split_or_joined_paragraph_and_one_character_stay_a_passage() {
    let joined = "Start.\n\nThe tide came in and the boats rose with it.\n\nEnd.\n";
    let apart = "Start.\n\nThe tide came in\nand the boats rose with it.\n\nEnd.\n";
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", joined);
    repo.backup("2025-03-02T10:00:00", apart);
    repo.backup("2025-03-03T10:00:00", joined);
    let mut rt = repo.open();
    of(&mut rt, "The tide came in and the boats rose with it.");
    assert_eq!(
        entries(&rt),
        ["history-git-0", "history-git-1", "history-git-2"]
    );
    click(&mut rt, "history-git-1");
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), apart);
    // One character stands for its word.
    of(&mut rt, "b");
    assert!(scoped(&rt));
    assert!(preview_text(&rt).contains("boats") || entries(&rt).len() == 1);
}

#[test]
fn a_version_that_cannot_be_read_is_counted_and_passed_over() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", MAT);
    repo.backup("2025-03-02T10:00:00", [0xff, 0xfe, b'\n']);
    repo.backup("2025-03-03T10:00:00", DOG);
    let mut rt = repo.open();
    of(&mut rt, "The dog sat on the mat.");
    assert_eq!(entries(&rt), ["history-git-0", "history-git-2"]);
    click(&mut rt, "history-query");
    type_text(&mut rt, "cat");
    let texts: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t.ends_with("1 version couldn’t be read.")),
        "{texts:?}"
    );
}

#[test]
fn a_slow_read_shows_it_is_looking_and_then_the_passage() {
    let repo = story();
    let mut rt = repo.open();
    rt.state.history.local_wait = Some(Duration::ZERO);
    select(&mut rt, PASSAGE);
    rt.update(crate::history::show_selection);
    wait_for(&mut rt, "the passage", |rt| {
        entries(rt) == ["history-git-0", "history-git-1", "history-git-3"]
    });
    assert!(scoped(&rt));
}

#[test]
fn commits_past_the_cap_are_read_as_far_as_the_passage_goes() {
    let repo = story();
    let mut rt = repo.open();
    rt.state.history.text_cap = Some(RUG.len() as u64 + 1);
    of(&mut rt, PASSAGE);
    wait_for(&mut rt, "the rest", |rt| {
        !rt.state.history.loading()
            && entries(rt) == ["history-git-0", "history-git-1", "history-git-3"]
    });
}

#[test]
fn a_passage_with_no_earlier_version_says_so() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, "Something new. ");
    select(&mut rt, "new");
    rt.update(crate::history::show_selection);
    settle(&mut rt);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("No earlier versions of this passage"))
    );
}

#[test]
fn undo_points_follow_a_passage_and_the_undo_tree_keeps_the_whole_note() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, "The first thought of the morning.\n\n");
    pause(&mut rt, 10);
    type_text(&mut rt, "Something else entirely.\n\n");
    pause(&mut rt, 10);
    select(&mut rt, "first thought");
    rt.update(crate::history::show_selection);
    settle(&mut rt);
    assert!(scoped(&rt));
    let listed = entries(&rt).len();
    click(&mut rt, "history-undo-tree");
    assert!(!scoped(&rt));
    assert!(entries(&rt).len() > listed);
    click(&mut rt, "history-versions");
    assert!(scoped(&rt));
    assert_eq!(entries(&rt).len(), listed);
}

/// Opens `Alpha.md` in a second pane beside itself, which leaves that one in use.
fn split(rt: &mut Runtime<State>) {
    rt.update(|s, tx| {
        let note = s.active_note().expect("a note");
        s.open_tab_right(crate::session::Tab::Note(note), tx);
    });
    settle(rt);
}

/// Two hundred versions of a note of some 150 lines, each with `edit` run over its lines.
fn long_story(edit: fn(&mut Vec<String>, usize)) -> Repo {
    let repo = Repo::new();
    let root = repo.0.0.join("workspace");
    let mut lines: Vec<String> = (0..150)
        .map(|line| format!("Line {line} of a note with some words in it."))
        .collect();
    lines[75] = "A passage kept, round 0.".to_owned();
    for n in 0..200 {
        edit(&mut lines, n);
        std::fs::write(root.join("Alpha.md"), lines.join("\n\n")).unwrap();
        run_git(&root, &["add", "Alpha.md"]);
        run_git(
            &root,
            &["commit", "-q", "--allow-empty", "-m", &format!("step {n}")],
        );
    }
    repo
}

fn opens(edit: fn(&mut Vec<String>, usize), what: &str) {
    let repo = long_story(edit);
    let mut rt = repo.open();
    select(&mut rt, "A passage kept, round 19.");
    let started = Instant::now();
    rt.update(crate::history::show_selection);
    wait_for(&mut rt, "git", |rt| !rt.state.history.loading());
    settle(&mut rt);
    let took = started.elapsed();
    assert!(scoped(&rt));
    assert!(entries(&rt).len() > 1);
    eprintln!("selection history of 200 versions, {what}: {took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn two_hundred_versions_of_small_edits_open_without_a_stall() {
    opens(
        |lines, n| {
            let at = (n * 37) % 150;
            if at != 75 {
                lines[at] = format!("Line {at}, written again at {n}.");
            }
            lines[75] = format!("A passage kept, round {}.", n / 10);
        },
        "a line changed in each",
    );
}

#[test]
fn two_hundred_versions_rewritten_throughout_open_without_a_stall() {
    opens(
        |lines, n| {
            for (at, line) in lines.iter_mut().enumerate() {
                *line = format!("Line {at} of a note, as of {n}.");
            }
            lines[75] = format!("A passage kept, round {}.", n / 10);
        },
        "every line changed in each",
    );
}
