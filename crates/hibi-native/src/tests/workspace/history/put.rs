//! Putting one change back from the diff, by its button.

use super::compare::{Repo, show};
use super::two::{chosen, shift_click};
use super::*;

/// The change buttons, top to bottom: key, and whether it can be pressed.
pub(super) fn buttons(rt: &Runtime<State>) -> Vec<(String, bool)> {
    let mut found: Vec<(f32, String, bool)> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("history-put-back-"))
        })
        .map(|e| (e.rect[1], e.key.unwrap(), !e.disabled))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, k, on)| (k, on)).collect()
}

#[track_caller]
fn put(rt: &mut Runtime<State>, at: usize) {
    let key = buttons(rt)[at].0.clone();
    click(rt, &key);
}

/// History comparing the one commit, of `old`, with the note now, `now`.
fn opened(old: &str, now: &str) -> (Repo, Runtime<State>) {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", old);
    repo.write(now);
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    (repo, rt)
}

fn undo(rt: &mut Runtime<State>) {
    rt.click("format-undo");
    settle(rt);
}

fn close(rt: &mut Runtime<State>) {
    press(rt, Key::Escape);
    assert!(!rt.state.history.open());
}

const OLD: &str = "one\n\nkeep a\nkeep b\nkeep c\nkeep d\nkeep e\nkeep f\ntwo\n";
const NOW: &str = "ONE\n\nkeep a\nkeep b\nkeep c\nkeep d\nkeep e\nkeep f\nTWO\n";

#[test]
fn a_button_puts_one_change_back_and_the_panel_stays() {
    let (_repo, mut rt) = opened(OLD, NOW);
    let labels: Vec<_> = buttons(&rt)
        .iter()
        .map(|(key, on)| (element(&rt, key).label.unwrap(), *on))
        .collect();
    assert_eq!(
        labels,
        [
            ("Put this back, line 1".to_owned(), true),
            ("Put this back, line 9".to_owned(), true)
        ]
    );
    assert_eq!(
        element(&rt, &buttons(&rt)[0].0).help.as_deref(),
        Some("Put this back")
    );
    put(&mut rt, 0);
    assert_eq!(text(&rt), NOW.replace("ONE", "one"));
    assert!(rt.state.history.open());
    assert!(rt.find("history-error").is_none());
    assert_eq!(chosen(&rt), ["history-now", "history-git-0"]);
    assert_eq!(buttons(&rt).len(), 1);
    assert!(element(&rt, "history-restore").disabled);
    // A second one, without opening History again.
    put(&mut rt, 0);
    assert_eq!(text(&rt), OLD);
    assert_eq!(preview_text(&rt), "Both have the same text.");
    // Each is one step, and closing keeps the way back.
    close(&mut rt);
    undo(&mut rt);
    assert_eq!(text(&rt), NOW.replace("ONE", "one"));
    undo(&mut rt);
    assert_eq!(text(&rt), NOW);
    redo(&mut rt);
    assert_eq!(text(&rt), NOW.replace("ONE", "one"));
}

#[test]
fn restore_still_works_after_a_change_is_put_back() {
    let (_repo, mut rt) = opened(OLD, NOW);
    put(&mut rt, 1);
    // Restore brings back the version on screen, so the version is shown alone first.
    click(&mut rt, "history-git-0");
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), OLD);
    assert!(!rt.state.history.open());
    undo(&mut rt);
    assert_eq!(text(&rt), NOW.replace("TWO", "two"));
}

#[test]
fn a_part_changed_again_since_cannot_be_put_back() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "a\nfirst\nz\n");
    repo.backup("2025-03-02T10:00:00", "a\nsecond\nz\n");
    repo.write("a\nthird\nz\n");
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-git-0");
    shift_click(&mut rt, "history-git-1");
    // It is asked about only once the pointer or the keyboard is on it.
    let at = element(&rt, &buttons(&rt)[0].0).rect;
    rt.pointer_move(at[0] + 10.0, at[1] + 9.0);
    settle(&mut rt);
    let found = buttons(&rt);
    assert_eq!(found.len(), 1);
    assert!(!found[0].1);
    assert_eq!(
        element(&rt, &found[0].0).help.as_deref(),
        Some("This part changed again since")
    );
    put(&mut rt, 0);
    assert_eq!(text(&rt), "a\nthird\nz\n");
    assert!(rt.find("history-error").is_none());
}

#[test]
fn an_earlier_edit_is_put_back_where_it_is_now_and_only_once() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "top\nfirst\nend\n");
    repo.backup("2025-03-02T10:00:00", "top\nsecond\nend\n");
    repo.write("new line\ntop\nsecond\nend\nmore\n");
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-git-0");
    shift_click(&mut rt, "history-git-1");
    put(&mut rt, 0);
    assert_eq!(text(&rt), "new line\ntop\nfirst\nend\nmore\n");
    // The diff is still that edit's, and there is nothing left to do with it.
    assert_eq!(chosen(&rt), ["history-git-0", "history-git-1"]);
    assert_eq!(
        buttons(&rt).iter().map(|b| b.1).collect::<Vec<_>>(),
        [false]
    );
}

#[test]
fn of_repeated_paragraphs_only_the_changed_one_changes() {
    let old = "Same.\n\nSame.\n\nSame.\n";
    let now = "Same.\n\nDifferent.\n\nSame.\n";
    let (_repo, mut rt) = opened(old, now);
    put(&mut rt, 0);
    assert_eq!(text(&rt), old);
}

/// Takes every change back one by one, then undoes each.
#[track_caller]
fn round_trip(old: &str, now: &str) {
    let (_repo, mut rt) = opened(old, now);
    assert_eq!(text(&rt), now);
    let mut states = vec![now.to_owned()];
    while !buttons(&rt).is_empty() {
        assert!(buttons(&rt)[0].1, "{:?}", text(&rt));
        put(&mut rt, 0);
        states.push(text(&rt));
        assert!(states.len() < 10);
    }
    assert_eq!(text(&rt), old);
    close(&mut rt);
    states.pop();
    for state in states.iter().rev() {
        undo(&mut rt);
        assert_eq!(&text(&rt), state);
    }
}

#[test]
fn first_and_last_lines_without_a_final_newline_come_back_exactly() {
    round_trip(
        "alpha\nm\nn\no\np\nq\nr\nomega",
        "ALPHA\nm\nn\no\np\nq\nr\nOMEGA",
    );
    round_trip("alpha\nomega", "alpha\nomega\n");
    round_trip("alpha\nomega", "alpha\nomega\nmore");
    round_trip("alpha\nomega\n", "omega\n");
    round_trip("omega\n", "alpha\nomega\n");
    round_trip("alpha\nomega", "alpha");
}

#[test]
fn line_endings_and_wide_characters_come_back_exactly() {
    round_trip(
        "héllo 🌍 wörld\nκόσμος\n日本語\n",
        "héllo 🌎 wörld\nκόσμος\n日本\n",
    );
}

#[test]
fn a_note_keeps_its_own_line_endings_whatever_git_stored() {
    for (stored, now, back) in [
        ("a\nb\nc\n", "a\r\nB\r\nc\r\n", "a\r\nb\r\nc\r\n"),
        ("a\r\nb\r\nc\r\n", "a\nB\nc\n", "a\nb\nc\n"),
    ] {
        let repo = Repo::new();
        run_git(
            &repo.0.0.join("workspace"),
            &["config", "core.autocrlf", "false"],
        );
        repo.backup("2025-03-01T10:00:00", stored);
        repo.write(now);
        let mut rt = repo.open();
        show(&mut rt);
        click(&mut rt, "history-git-0");
        against_now(&mut rt);
        put(&mut rt, 0);
        assert_eq!(text(&rt), back);
    }
}

#[test]
fn an_unsaved_edit_elsewhere_stays() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", OLD);
    repo.write(NOW);
    let mut rt = repo.open();
    rt.update(|s, tx| {
        s.notes[0].edit.set_selection(0, 0);
        s.notes[0].edit.insert("Unsaved. ");
        s.edited(0, tx);
    });
    show(&mut rt);
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    // The first change now holds the unsaved words too.
    put(&mut rt, 1);
    assert_eq!(text(&rt), format!("Unsaved. {}", NOW.replace("TWO", "two")));
    assert_ne!(
        std::fs::read_to_string(_repo_file(&repo)).unwrap(),
        text(&rt)
    );
}

fn _repo_file(repo: &Repo) -> std::path::PathBuf {
    repo.0.0.join("workspace/Alpha.md")
}

#[test]
fn autosave_writes_a_put_back_and_the_next_one_still_works() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", OLD);
    repo.write(NOW);
    let mut rt = open(&repo.0, true);
    click(&mut rt, "Alpha.md");
    show(&mut rt);
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    put(&mut rt, 0);
    let delay = rt.state.ui.prefs.autosave.delay as f64;
    for _ in 0..((delay + 0.5) / DT) as usize {
        rt.frame(DT);
    }
    settle(&mut rt);
    assert_eq!(
        std::fs::read_to_string(_repo_file(&repo)).unwrap(),
        text(&rt)
    );
    put(&mut rt, 0);
    assert_eq!(text(&rt), OLD);
    assert!(rt.find("history-error").is_none());
}

#[test]
fn an_edit_from_outside_the_panel_is_never_written_over() {
    let (_repo, mut rt) = opened(OLD, NOW);
    rt.update(|s, tx| {
        s.notes[0].edit.set_selection(0, 0);
        s.notes[0].edit.insert("From elsewhere. ");
        s.edited(0, tx);
    });
    settle(&mut rt);
    let now = text(&rt);
    put(&mut rt, 0);
    assert_eq!(text(&rt), now);
    assert_eq!(
        element(&rt, "history-error").text.unwrap(),
        "The note changed while History was open. Open it again."
    );
}

#[test]
fn both_panes_of_a_split_show_what_was_put_back() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", OLD);
    repo.write(NOW);
    let mut rt = repo.open();
    rt.update(|s: &mut State, tx| s.split_right(crate::session::Tab::Note(0), tx));
    settle(&mut rt);
    show(&mut rt);
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    put(&mut rt, 0);
    close(&mut rt);
    let shown = rt
        .elements()
        .iter()
        .filter(|e| e.text.as_deref().is_some_and(|t| t.starts_with("one")))
        .count();
    assert_eq!(shown, 2, "{:?}", text(&rt));
}

#[test]
fn a_change_between_two_compared_rows_is_put_back() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "a\nfirst\nz\n");
    repo.backup("2025-03-02T10:00:00", "a\nsecond\nz\n");
    repo.write("a\nsecond\nz\nmore\n");
    let mut rt = repo.open();
    show(&mut rt);
    open_days(&mut rt);
    click(&mut rt, "history-git-0");
    shift_click(&mut rt, "history-git-1");
    put(&mut rt, 0);
    assert_eq!(text(&rt), "a\nfirst\nz\nmore\n");
    assert_eq!(chosen(&rt), ["history-git-0", "history-git-1"]);
}

#[test]
fn the_filter_the_open_days_and_the_place_in_the_list_and_diff_stay() {
    let filler: String = (0..80).map(|i| format!("line {i}\n")).collect();
    let text_of = |a: &str, b: &str| format!("{filler}{a}\n{filler}{b}\n{filler}");
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", text_of("apple", "pear"));
    repo.backup("2025-03-01T11:00:00", text_of("apple", "pear") + "x\n");
    repo.backup("2025-03-02T10:00:00", text_of("apple", "pear"));
    repo.write(&text_of("APPLE", "PEAR"));
    let mut rt = repo.open();
    show(&mut rt);
    open_days(&mut rt);
    let rows = entries(&rt);
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    // Scroll to the second change.
    let diff = element(&rt, "history-diff").rect;
    rt.wheel(diff[0] + 50.0, diff[1] + 50.0, -600.0);
    settle(&mut rt);
    let line = |rt: &Runtime<State>| element(rt, "history-diff-line-removed-162").rect[1];
    let before = line(&rt);
    let second = buttons(&rt)[1].0.clone();
    click(&mut rt, &second);
    assert_eq!(text(&rt), text_of("APPLE", "pear"));
    assert_eq!(entries(&rt), rows);
    assert_eq!(chosen(&rt), ["history-now", "history-git-0"]);
    // The line that was put back is still in sight, where it was.
    let after = element(&rt, "history-diff-line-context-162").rect[1];
    assert!((after - before).abs() <= 36.0, "{before} {after}");
}

#[test]
fn the_undo_tree_puts_a_change_back_too() {
    let dir = fixture();
    let mut rt = notes(&dir);
    let (_, current) = branch(&mut rt);
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    let latest = find_entry(&rt, "Current");
    let abandoned = entries(&rt)
        .into_iter()
        .find(|key| {
            click(&mut rt, key);
            preview_text(&rt).contains("second thought")
        })
        .expect("the abandoned step is listed");
    shift_click(&mut rt, &latest);
    put(&mut rt, 0);
    assert_ne!(text(&rt), current);
    assert!(text(&rt).contains("second thought"));
    assert!(rt.state.history.open());
    assert!(chosen(&rt).contains(&abandoned) && chosen(&rt).len() == 2);
    close(&mut rt);
    undo(&mut rt);
    assert_eq!(text(&rt), current);
}

/// Tabs until a change button has the keyboard.
fn tab_to_button(rt: &mut Runtime<State>) -> String {
    for _ in 0..40 {
        press(rt, Key::Tab);
        if let Some(key) = rt
            .elements()
            .into_iter()
            .filter(|e| e.focused)
            .filter_map(|e| e.key)
            .find(|k| k.starts_with("history-put-back-"))
        {
            return key;
        }
    }
    panic!("Tab reaches no change button");
}

#[test]
fn return_presses_the_button_the_keyboard_is_on_and_never_restores() {
    // Against now, the button goes with its change.
    let (_repo, mut rt) = opened(OLD, NOW);
    tab_to_button(&mut rt);
    press(&mut rt, Key::Enter);
    let once = NOW.replace("ONE", "one");
    assert_eq!(text(&rt), once);
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Enter);
    assert_eq!(text(&rt), once);
    assert!(rt.state.history.open());

    // Against the one before, it stays, unusable.
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "a\nfirst\nz\n");
    repo.backup("2025-03-02T10:00:00", "a\nsecond\nz\n");
    repo.write("a\nsecond\nz\nmore\n");
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-git-0");
    shift_click(&mut rt, "history-git-1");
    let key = tab_to_button(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(text(&rt), "a\nfirst\nz\nmore\n");
    assert!(element(&rt, &key).focused && element(&rt, &key).disabled);
    press(&mut rt, Key::Enter);
    assert_eq!(text(&rt), "a\nfirst\nz\nmore\n");
    assert!(rt.state.history.open());
}

#[test]
fn showing_the_button_moves_nothing_and_it_covers_no_text() {
    let long = "word ".repeat(80);
    let (_repo, mut rt) = opened(&format!("{long}\n"), &format!("{long}end\n"));
    let texts = |rt: &Runtime<State>| -> Vec<[f32; 4]> {
        rt.elements()
            .into_iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("history-diff-text-"))
            })
            .map(|e| e.rect)
            .collect()
    };
    let before = texts(&rt);
    let button = buttons(&rt)[0].0.clone();
    let at = element(&rt, &button).rect;
    rt.pointer_move(at[0] + 10.0, at[1] + 9.0);
    settle(&mut rt);
    assert_eq!(texts(&rt), before);
    let at = element(&rt, &button).rect;
    assert!(before.iter().all(|line| line[0] + line[2] <= at[0]));
    let diff = element(&rt, "history-diff").rect;
    assert!(at[0] + at[2] <= diff[0] + diff[2]);
}

/// Puts every change back from the formatted page, one at a time, until the text is `old`.
fn page_round_trip(old: &str, now: &str) {
    let (_repo, mut rt) = opened(old, now);
    click(&mut rt, "history-show-rendered");
    settle(&mut rt);
    assert!(!buttons(&rt).is_empty(), "{old:?} -> {now:?}");
    for _ in 0..10 {
        if buttons(&rt).is_empty() {
            break;
        }
        put(&mut rt, 0);
        settle(&mut rt);
    }
    assert_eq!(text(&rt), old, "from {now:?}");
}

#[test]
fn whole_blocks_come_back_from_the_page_with_their_blank_lines() {
    for (old, now) in [
        ("one\n\ntwo two two\n\nthree\n", "one\n\nthree\n"),
        ("one\n\nthree\n", "one\n\ntwo two two\n\nthree\n"),
        ("one\n\nthree\n\ntwo two two\n", "one\n\nthree\n"),
        ("one\n\nthree\n", "one\n\nthree\n\ntwo two two\n"),
        ("two two two\n\none\n\nthree\n", "one\n\nthree\n"),
        ("- a\n- bee\n- c\n", "- a\n- c\n"),
        ("```\na\nb\n```\n", "```\na\nc\n```\n"),
        ("say it twice\n", "say *it* twice\n"),
    ] {
        page_round_trip(old, now);
    }
}

#[test]
fn the_keyboard_reaches_and_presses_a_button_on_the_page() {
    let (_repo, mut rt) = opened("one\n\nkeep\n", "ONE\n\nkeep\n");
    click(&mut rt, "history-show-rendered");
    settle(&mut rt);
    let key = tab_to_button(&mut rt);
    assert_eq!(key, buttons(&rt)[0].0);
    press(&mut rt, Key::Enter);
    assert_eq!(text(&rt), "one\n\nkeep\n");
    assert!(rt.state.history.open());
}
