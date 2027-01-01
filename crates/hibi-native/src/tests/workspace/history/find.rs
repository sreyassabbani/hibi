//! Finding lost text: the filter lists where a phrase appeared or vanished, and the diff marks
//! it there.

use std::time::Instant;

use super::compare::{Repo, show};
use super::two::chosen;
use super::*;

fn filter(rt: &mut Runtime<State>, query: &str) {
    click(rt, "history-query");
    type_text(rt, query);
    settle(rt);
}

/// The rows listed, each with what it says at the right.
fn found(rt: &Runtime<State>) -> Vec<(String, String)> {
    let mut rows: Vec<(f32, String)> = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "option")
        .filter_map(|e| Some((e.target[1], e.key?)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter()
        .map(|(_, key)| {
            let text = label(rt, &key);
            let said = ["added", "removed"]
                .into_iter()
                .find(|said| text.ends_with(said))
                .unwrap_or("");
            (key, said.to_owned())
        })
        .collect()
}

fn pairs(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|&(a, b)| (a.to_owned(), b.to_owned()))
        .collect()
}

fn marked(rt: &Runtime<State>) -> (Vec<String>, Vec<String>) {
    rt.state.history.marked()
}

fn strings(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| (*s).to_owned()).collect()
}

/// The line `row` of the diff is on screen.
#[track_caller]
fn assert_in_view(rt: &Runtime<State>, row: &str) {
    let line = element(rt, &format!("history-diff-line-{row}")).rect;
    let diff = element(rt, "history-diff").rect;
    assert!(
        line[1] >= diff[1] && line[1] + line[3] <= diff[1] + diff[3],
        "{line:?} {diff:?}"
    );
}

/// Line `n` of the version shown alone is on screen.
#[track_caller]
fn assert_line_in_view(rt: &Runtime<State>, n: u32) {
    let line = element(rt, &format!("history-source-line-{n}")).rect;
    let page = element(rt, "history-preview").rect;
    assert!(
        line[1] >= page[1] && line[1] + line[3] <= page[1] + page[3],
        "{line:?} {page:?}"
    );
}

/// The phrase is there from the start, is rewrapped, goes, comes back over two lines, and moves.
/// The live text has lost it again. Newest first `history-git-0` to `-4`.
fn story() -> Repo {
    let repo = Repo::new();
    let filler: String = (0..60).map(|i| format!("line {i}\n")).collect();
    let text = |end: &str| format!("{filler}{end}");
    repo.backup("2025-03-01T10:00:00", text("The quick Brown fox\nend\n"));
    repo.backup("2025-03-02T10:00:00", text("The quick Brown\nfox\nend\n"));
    repo.backup("2025-03-03T10:00:00", text("end\n"));
    repo.backup("2025-03-04T10:00:00", text("end\nbrown\nfox\n"));
    repo.backup("2025-03-05T10:00:00", format!("brown fox\n{filler}end\n"));
    repo.write(&text("end\n"));
    repo
}

#[test]
fn a_phrase_is_found_where_it_appeared_or_vanished_and_marked_there() {
    let repo = story();
    let mut rt = repo.open();
    show(&mut rt);
    filter(&mut rt, "BROWN  fox");
    // Rewrapping it keeps one copy, and so does adding one while removing another.
    assert_eq!(
        found(&rt),
        pairs(&[
            ("history-now", "removed"),
            ("history-git-1", "added"),
            ("history-git-2", "removed"),
            ("history-git-4", "added"),
        ])
    );
    assert_eq!(element(&rt, "history-count").text.unwrap(), "4 of 6");
    assert!(rt.find("history-unsearched").is_none());

    // Added: that version alone, the phrase marked over its line break.
    click(&mut rt, "history-git-1");
    assert_eq!(marked(&rt), (vec![], strings(&["brown\nfox"])));
    assert!(rt.find("history-diff").is_none());
    assert_line_in_view(&rt, 62);
    // Removed: compared with the version before, marked in the old lines.
    click(&mut rt, "history-git-2");
    assert_eq!(marked(&rt), (strings(&["Brown", "fox"]), vec![]));
    assert_in_view(&rt, "removed-61");
    // Gone from the live text, the newest version still having it.
    click(&mut rt, "history-now");
    assert_eq!(marked(&rt), (strings(&["brown fox"]), vec![]));
    assert!(element(&rt, "history-restore").disabled);
    // The first moment ever.
    click(&mut rt, "history-git-4");
    assert_eq!(marked(&rt), (vec![], strings(&["Brown fox"])));
    assert_line_in_view(&rt, 61);

    // Compared with a text that has lost it, it is marked where it was.
    click(&mut rt, "history-git-1");
    against_now(&mut rt);
    assert_eq!(marked(&rt), (strings(&["brown", "fox"]), vec![]));
}

#[test]
fn a_mark_far_from_any_change_is_opened_and_scrolled_to() {
    let repo = Repo::new();
    let filler: String = (0..90).map(|i| format!("line {i}\n")).collect();
    let with = |first: &str| format!("{first}\n{filler}the needle\n");
    repo.backup("2025-03-01T10:00:00", format!("a\n{filler}"));
    repo.backup("2025-03-02T10:00:00", with("a"));
    repo.backup("2025-03-03T10:00:00", format!("a\n{filler}"));
    repo.backup("2025-03-04T10:00:00", with("changed"));
    repo.write(&with("changed"));
    let mut rt = repo.open();
    show(&mut rt);
    filter(&mut rt, "needle");
    assert_eq!(
        found(&rt),
        pairs(&[
            ("history-git-0", "added"),
            ("history-git-1", "removed"),
            ("history-git-2", "added"),
        ])
    );
    click(&mut rt, "history-git-0");
    super::two::shift_click(&mut rt, "history-git-2");
    // Only the first line differs: the phrase is in the lines left folded.
    assert_eq!(marked(&rt), (vec![], strings(&["needle"])));
    assert_in_view(&rt, "context-92");
}

#[test]
fn short_queries_and_row_text_still_filter_and_clearing_keeps_the_selection() {
    let repo = story();
    let mut rt = repo.open();
    show(&mut rt);
    filter(&mut rt, "fo");
    assert!(found(&rt).iter().all(|(_, said)| said.is_empty()));
    type_text(&mut rt, "x");
    settle(&mut rt);
    click(&mut rt, "history-git-2");
    for _ in 0..3 {
        press(&mut rt, Key::Backspace);
    }
    let day_or_row = found(&rt);
    assert!(day_or_row.iter().all(|(_, said)| said.is_empty()));
    assert_eq!(chosen(&rt), ["history-git-2"]);
    assert_eq!(marked(&rt), (vec![], vec![]));
}

#[test]
fn versions_whose_text_was_not_loaded_are_not_searched_and_said_so() {
    let repo = story();
    let mut rt = repo.open();
    rt.state.history.text_cap = Some(1);
    show(&mut rt);
    wait_for(&mut rt, "the preview", |rt| !rt.state.history.loading());
    filter(&mut rt, "brown fox");
    let note = element(&rt, "history-unsearched").text.unwrap();
    assert!(note.ends_with("wasn’t searched."), "{note}");
}

#[test]
fn typing_with_three_hundred_versions_stays_quick() {
    let repo = Repo::new();
    let body: String = (0..40)
        .map(|i| format!("Line {i} of a note about many things, with a few words.\n"))
        .collect();
    for i in 0..300 {
        let extra = if i % 7 == 0 { "the brown fox\n" } else { "" };
        let date = format!("2024-{:02}-{:02}T10:00:00", i / 28 + 1, i % 28 + 1);
        repo.backup(&date, format!("{body}{extra}version {i}\n"));
    }
    repo.write(&format!("{body}version 299\n"));
    let mut rt = repo.open();
    rt.state.history.git_limit = Some(300);
    show(&mut rt);
    click(&mut rt, "history-query");
    let mut times = Vec::new();
    for c in "the brown fox".chars() {
        let start = Instant::now();
        type_text(&mut rt, &c.to_string());
        times.push(start.elapsed());
        settle(&mut rt);
    }
    assert_eq!(element(&rt, "history-count").text.unwrap(), "86 of 300");
    eprintln!("per keystroke: {times:?}");
    // Loose, so a busy machine passes.
    assert!(times.iter().max().unwrap().as_millis() < 250, "{times:?}");
}
