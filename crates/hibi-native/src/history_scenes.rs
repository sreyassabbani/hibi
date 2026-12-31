//! Captures of History for `--snap`.

use std::fs;
use std::time::{Duration, Instant};

use rune::TextEdit;

use super::compare::pick_second;
use super::controls::{Choice, choose};
use super::load::{keep_git, load_git, take_versions};
use super::{GIT_LIMIT, TEXT_CAP, new_panel, open_list, relist, select, selection, timeline};
use crate::session::Origin;
use crate::{State, undo_history};

/// A capture of History over a note with an abandoned branch.
pub fn points_scene(s: &mut State) {
    s.samples();
    let edit = |s: &mut State, seconds: u64, change: fn(&mut TextEdit)| {
        s.history.skew += seconds * 1000;
        let now = s.history.now();
        let note = &mut s.notes[0];
        change(&mut note.edit);
        note.tree.observe(&note.edit, now);
        note.reparse(&s.parser);
    };
    edit(s, 0, |e| {
        e.set_caret(e.text.len());
        e.undo_group(|e| e.insert("\nThe first thought of the morning, kept.\n"));
    });
    edit(s, 20, |e| {
        e.undo_group(|e| e.insert("Then a second thought, which was taken back.\n"));
    });
    edit(s, 20, TextEdit::undo);
    edit(s, 30, |e| {
        e.undo_group(|e| e.insert("A different direction altogether.\n"));
    });
    s.history.panel = Some(new_panel(s, 0));
    open_list(s, false, None);
}

pub fn steps_scene(s: &mut State) {
    points_scene(s);
    open_list(s, true, None);
    select(s, 2, None);
}

/// [`git_scene`] showing what changed since the version.
pub fn since_scene(s: &mut State) {
    git_scene(s);
    choose(s, Choice::Net, None);
}

/// [`git_scene`] formatted.
pub fn rendered_scene(s: &mut State) {
    git_scene(s);
    choose(s, Choice::Rendered, None);
}

/// [`since_scene`] formatted.
pub fn since_rendered_scene(s: &mut State) {
    since_scene(s);
    choose(s, Choice::Rendered, None);
}

/// [`git_scene`] with the unmodified lines showing.
pub fn unfolded_scene(s: &mut State) {
    git_scene(s);
    s.history.show_unmodified = true;
}

const SCENE_V1: &str = "# Complex Analysis\n\nI rip through the Amazon packaging a week later.\n\nHave I ever felt a joy greater than holding this textbook?\n\nGeometry proofs, waves, celestial mechanics.\n\nJunior year (2025). I practice Quizbowl.\n\nSo I find Dr. Jorge S. Diaz's YouTube channel. They made and lost relationships, as wars came and passed.\n";
const SCENE_V2: &str = "# Complex Analysis\n\nI rip through the Amazon packaging a week later.\n\n*Have I ever felt a joy greater than holding this textbook?*\n\nGeometry proofs, waves, celestial mechanics.\n\nJunior year (2025). I practice Quizbowl.\n\nSo I find Dr. Jorge S. Diaz's YouTube channel. They made and lost relationships, as wars came and passed.\n";
const SCENE_V3: &str = "# Complex Analysis\n\nI rip through the Amazon packaging a week later.\n\n*Have I ever felt a joy greater than holding this textbook?*\n\nGeometry proofs, waves, celestial mechanics.\n\nJunior year (2025). I practice Quizbowl.\n\nSo I find Dr. Jorge S. Diaz's YouTube channel. They made and lost friends, as they split atoms and the world.\n";

/// A capture of History over a temporary Git repository with scattered edits across commits.
pub fn git_scene(s: &mut State) {
    let commits = [
        (
            "2026-10-12T15:32:16-04:00",
            SCENE_V1,
            "vault backup: 2026-10-12 15:32:16",
        ),
        (
            "2026-10-13T22:59:34-04:00",
            SCENE_V2,
            "vault backup: 2026-10-13 22:59:34",
        ),
        (
            "2026-10-14T19:11:26-04:00",
            SCENE_V3,
            "vault backup: 2026-10-14 19:11:26",
        ),
    ];
    repository_scene(s, &commits, &[], None);
    select(s, 2, None);
}

const INTRO: &str =
    "# Complex Analysis\n\nI rip through the Amazon packaging a week later.\n\n## The channel\n\n";
const AFTER: &str = "\n\n## Notes\n\nGeometry proofs, waves, celestial mechanics.\n";

/// A capture of the history of two paragraphs, among versions that didn't change them.
pub fn passage_scene(s: &mut State) {
    let paragraphs = [
        "",
        "I found a channel about physics.\n\nThe first video is on waves.",
        "I found a channel about physics.\n\nThe first video is on waves.",
        "So I find Dr. Jorge S. Diaz's channel.\n\nThe first video is on waves.",
        "So I find Dr. Jorge S. Diaz's channel.\n\nThe first video is on *waves*, and it is superb.",
        "So I find Dr. Jorge S. Diaz's channel.\n\nThe first video is on *waves*, and it is superb.",
        "So I find Dr. Jorge S. Diaz's **YouTube** channel.\n\nThe first video is on *waves*, and it is superb.",
    ];
    let texts: Vec<String> = paragraphs
        .iter()
        .enumerate()
        .map(|(i, part)| {
            let heading = if i == 2 || i == 5 {
                "Analysis, again"
            } else {
                "Complex Analysis"
            };
            let intro = INTRO.replace("Complex Analysis", heading);
            if part.is_empty() {
                format!("{intro}Nothing yet.{AFTER}")
            } else {
                format!("{intro}{part}{AFTER}")
            }
        })
        .collect();
    let dates = [
        "2026-10-05T18:20:00-04:00",
        "2026-10-08T12:00:00-04:00",
        "2026-10-09T09:41:00-04:00",
        "2026-10-12T15:32:16-04:00",
        "2026-10-13T11:00:00-04:00",
        "2026-10-14T09:00:00-04:00",
        "2026-10-14T19:11:26-04:00",
    ];
    let mut commits: Vec<(&str, &str, &str)> = dates
        .iter()
        .zip(&texts)
        .map(|(&date, text)| (date, text.as_str(), "vault backup: 2026-10-05 18:20:00"))
        .collect();
    commits[4].2 = "Say what the first video is";
    repository_scene(s, &commits, &[], Some(("So I find", "is superb.")));
    select(s, 2, None);
}

/// [`passage_scene`] formatted, against the note now.
pub fn passage_rendered_scene(s: &mut State) {
    passage_scene(s);
    choose(s, Choice::Net, None);
    choose(s, Choice::Rendered, None);
}

/// A capture of a day of several edits, a commit with a message and an unsaved change.
pub fn day_scene(s: &mut State) {
    let first = SCENE_V1.replace("Quizbowl", "chess");
    let second = SCENE_V1.replace("waves, ", "");
    let commits = [
        (
            "2026-10-12T09:10:00-04:00",
            first.as_str(),
            "vault backup: 2026-10-12 09:10:00",
        ),
        (
            "2026-10-12T15:32:16-04:00",
            second.as_str(),
            "vault backup: 2026-10-12 15:32:16",
        ),
        (
            "2026-10-12T21:05:00-04:00",
            SCENE_V1,
            "vault backup: 2026-10-12 21:05:00",
        ),
        (
            "2026-10-13T11:00:00-04:00",
            SCENE_V2,
            "Set the question in italics",
        ),
        (
            "2026-10-14T19:11:26-04:00",
            SCENE_V3,
            "vault backup: 2026-10-14 19:11:26",
        ),
    ];
    repository_scene(s, &commits, &[], None);
    // The day of the first three.
    open_day(s, 0, 0);
}

/// A capture of a longer timeline: several days, one of them open, a commit with a long
/// message, saved versions among the commits and an unsaved change.
pub fn timeline_scene(s: &mut State) {
    let draft = |n: usize| SCENE_V1.replace("a week later", &format!("{n} days later"));
    let drafts: Vec<String> = (2..11).map(draft).collect();
    let dates = [
        "2026-10-05T18:20:00-04:00",
        "2026-10-05T21:02:00-04:00",
        "2026-10-08T12:00:00-04:00",
        "2026-10-09T09:41:00-04:00",
        "2026-10-09T16:08:00-04:00",
        "2026-10-12T15:32:16-04:00",
        "2026-10-12T21:05:00-04:00",
        "2026-10-13T22:59:34-04:00",
    ];
    let mut commits: Vec<(&str, &str, &str)> = dates
        .iter()
        .zip(&drafts)
        .map(|(&date, text)| (date, text.as_str(), "vault backup: 2026-10-05 18:20:00"))
        .collect();
    commits[2].2 = "youtube v6 start";
    commits[7].2 =
        "Set the question in italics and rewrite the closing paragraph about the channel";
    commits.push((
        "2026-10-14T19:11:26-04:00",
        SCENE_V3,
        "vault backup: 2026-10-14 19:11:26",
    ));
    // Oct 12 at 1:31 and 5:39 PM.
    let saved = [
        (1_791_826_260_000, draft(20)),
        (1_791_841_140_000, draft(21)),
    ];
    repository_scene(s, &commits, &saved, None);
    // The day with the saved versions, and its second moment.
    open_day(s, 0, 2);
}

/// [`timeline_scene`] with two rows of it compared.
pub fn compare_scene(s: &mut State) {
    timeline_scene(s);
    let Some(last) = super::items(s).iter().rev().nth(1).map(|item| item.key) else {
        return;
    };
    pick_second(s, last, None);
}

/// [`compare_scene`] formatted.
pub fn compare_rendered_scene(s: &mut State) {
    compare_scene(s);
    choose(s, Choice::Rendered, None);
}

const MARKS_OLD: &str = "---\ntags: [field]\n---\n# Field notes\n\nA paragraph that will be dropped entirely.\n\nRead [the guide](https://example.com/old) before Zürich 東京 trips.\n\n- pack the lamp\n- charge the radio\n- old entry\n\n| Site | Depth |\n| --- | --- |\n| north | 4 |\n\n```rust\nlet depth = 4;\n```\n\n$$\nx^2 + y^2\n$$\n\nThe last line stays.\n";
const MARKS_NEW: &str = "---\ntags: [field, cave]\n---\n## Field notes\n\nRead [the guide](https://example.com/new) before Zürich and 東京 trips.\n\n- pack the **lamp**\n- charge the radio\n\n| Site | Depth |\n| --- | --- |\n| north | 9 |\n\n```rust\nlet depth = 9;\n```\n\n$$\nx^2 + z^2\n$$\n\n---\n\nThe last line stays, mostly.\n";

/// A capture of every kind of mark on the formatted page.
pub fn marks_scene(s: &mut State) {
    let commits = [
        ("2026-10-12T15:32:16-04:00", MARKS_OLD, "vault backup: 1"),
        ("2026-10-13T22:59:34-04:00", MARKS_NEW, "vault backup: 2"),
    ];
    repository_scene(s, &commits, &[], None);
    select(s, 1, None);
    choose(s, Choice::Rendered, None);
}

/// [`day_scene`] filtered to a phrase one version lost and the next got back.
pub fn search_scene(s: &mut State) {
    day_scene(s);
    if let Some(panel) = &mut s.history.panel {
        panel.query = TextEdit::new("waves");
        panel.query.set_caret(5);
    }
    super::filter_scene(s);
}

/// [`git_scene`] against the note now, with the keyboard on the button of its first change.
pub fn put_back_scene(s: &mut State) {
    git_scene(s);
    choose(s, Choice::Net, None);
    select(s, 3, None);
    if let Some(panel) = &mut s.history.panel {
        panel.scene_focus = Some("history-put-back-5-5");
    }
}

/// Opens the `nth` day row and selects the row `down` from it.
fn open_day(s: &mut State, nth: usize, down: usize) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let day = panel
        .items
        .iter()
        .filter(|item| matches!(item.key, timeline::Key::Run(_)))
        .nth(nth)
        .map(|item| item.key);
    let Some(day) = day else { return };
    panel.timeline.set_expanded(&mut panel.expanded, day, true);
    relist(s);
    let at = super::items(s).iter().position(|item| item.key == day);
    if let Some(at) = at {
        select(s, at + down, None);
    }
}

/// Opens History over a new repository holding `commits` of one note: date, text and message.
/// `saved` are versions Hibi kept, each with its time in milliseconds. `passage` narrows it to
/// the history of that selection.
fn repository_scene(
    s: &mut State,
    commits: &[(&str, &str, &str)],
    saved: &[(u64, String)],
    passage: Option<(&str, &str)>,
) {
    let dir = std::env::temp_dir().join(format!("hibi-history-scene-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    let git_cmd = |date: &str, args: &[&str]| {
        let _ = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .args([
                "-c",
                "user.name=Sreyas",
                "-c",
                "user.email=sreyas@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status();
    };
    git_cmd(commits[0].0, &["init", "-q"]);
    let file = dir.join("YouTube.md");
    for &(date, body, message) in commits {
        let _ = fs::write(&file, body);
        git_cmd(date, &["add", "YouTube.md"]);
        git_cmd(date, &["commit", "-q", "-m", message]);
    }
    let _ = s.open_workspace(&dir);
    let _ = s.open_file(&file);
    s.sidebar = false;
    let Some(index) = s.active_note() else { return };
    if let Origin::File(path) = &s.notes[index].origin
        && !saved.is_empty()
    {
        let folder = dir.join(".history");
        let versions = undo_history::directory(&folder, path);
        let _ = fs::create_dir_all(&versions);
        for (time, body) in saved {
            let _ = fs::write(versions.join(format!("{time}-manual.txt")), body);
        }
        s.history.folder = Some(folder);
    }
    if let Some((from, to)) = passage {
        let edit = &mut s.notes[index].edit;
        if let (Some(start), Some(end)) = (edit.text.find(from), edit.text.find(to)) {
            edit.set_selection(start, end + to.len());
        }
    }
    let scope = passage.and_then(|_| selection::scope_of(&s.notes[index]));
    let mut panel = new_panel(s, index);
    panel.scope = scope;
    take_versions(&mut panel, Some(Instant::now() + Duration::from_secs(5)));
    if let Ok(Some(loaded)) = load_git(&file, GIT_LIMIT, TEXT_CAP) {
        keep_git(&mut panel, loaded);
    }
    s.history.panel = Some(panel);
    open_list(s, false, None);
}
