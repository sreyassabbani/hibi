//! What the preview compares for each row, and what History does when a text is missing, late
//! or out of date.

use super::*;

/// A repository with `Alpha.md`, to be committed to on chosen dates.
pub(super) struct Repo(pub(super) Dir);

impl Repo {
    pub(super) fn new() -> Self {
        let dir = fixture();
        run_git(&dir.0.join("workspace"), &["init", "-q"]);
        Self(dir)
    }

    fn commit(&self, date: &str, text: impl AsRef<[u8]>, message: &str) {
        let root = self.0.0.join("workspace");
        std::fs::write(root.join("Alpha.md"), text).unwrap();
        run_git(&root, &["add", "Alpha.md"]);
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .args([
                "-c",
                "user.name=Test Author",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty-message",
                "-m",
                message,
            ])
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// An automatic backup, `vault backup: <date>`.
    pub(super) fn backup(&self, date: &str, text: impl AsRef<[u8]>) {
        self.commit(date, text, "vault backup: 2025-03-01 10:00:00");
    }

    pub(super) fn write(&self, text: &str) {
        self.0.file("workspace/Alpha.md", text);
    }

    pub(super) fn open(&self) -> Runtime<State> {
        let mut rt = open(&self.0, false);
        click(&mut rt, "Alpha.md");
        rt
    }
}

/// Opens History and waits until Git's commits are listed.
pub(super) fn show(rt: &mut Runtime<State>) {
    history(rt);
    wait_for(rt, "git commits", |rt| rt.find("history-git-0").is_some());
    settle(rt);
}

/// The lines the diff removes and adds, without their numbers.
fn changes(rt: &Runtime<State>) -> (Vec<String>, Vec<String>) {
    let elements = rt.elements();
    let side = |prefix: &str| {
        let mut lines: Vec<(f32, String)> = elements
            .iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
            .map(|row| {
                // The line numbers come first, and a marked word is its own text after it.
                let text = elements
                    .iter()
                    .filter(|e| e.path.starts_with(&row.path))
                    .filter_map(|e| e.text.clone())
                    .find(|t| t.parse::<u32>().is_err())
                    .unwrap_or_default();
                (row.target[1], text)
            })
            .collect();
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        lines.into_iter().map(|(_, text)| text).collect()
    };
    (
        side("history-diff-line-removed-"),
        side("history-diff-line-added-"),
    )
}

/// The diff takes `older` out and puts `newer` in.
#[track_caller]
fn assert_change(rt: &Runtime<State>, older: &str, newer: &str) {
    let expected = |line: &str| {
        if line.is_empty() {
            Vec::new()
        } else {
            vec![line.to_owned()]
        }
    };
    assert_eq!(changes(rt), (expected(older), expected(newer)));
}

fn caption(rt: &Runtime<State>) -> String {
    element(rt, "history-caption").text.unwrap()
}

fn restorable(rt: &Runtime<State>) -> bool {
    !element(rt, "history-restore").disabled
}

/// The day row's key, the list having one.
fn day(rt: &Runtime<State>) -> String {
    rt.elements()
        .into_iter()
        .filter_map(|e| e.key)
        .find(|k| k.starts_with("history-day-"))
        .expect("a day row")
}

/// One backup, then a day of three, then a commit with a message, then an unsaved line.
/// Newest first the commits are `history-git-0` to `history-git-4`.
pub(super) fn week() -> Repo {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "count one\n");
    repo.backup("2025-03-02T09:00:00", "count two\n");
    repo.backup("2025-03-02T10:00:00", "count three\n");
    repo.backup("2025-03-02T11:00:00", "count four\n");
    repo.commit("2025-03-03T10:00:00", "count five\n", "Count to five");
    repo.write("count now\n");
    repo
}

#[test]
fn each_row_compares_the_span_the_plan_gives_it_newer_in_green() {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    open_days(&mut rt);

    // The newest row below Now is selected: the commit with a message, under This edit.
    assert!(label(&rt, "history-git-0").starts_with("Count to five"));
    assert_change(&rt, "count four", "count five");
    assert_eq!(
        caption(&rt),
        "Mar 2, 2025, 11:00 AM → Mar 3, 2025, 10:00 AM · 2 words"
    );
    assert_eq!(element(&rt, "history-count").text.unwrap(), "5");

    // A moment: the one before it → it, or it → Now.
    click(&mut rt, "history-git-2");
    assert_change(&rt, "count two", "count three");
    mode(&mut rt, '2');
    assert_change(&rt, "count three", "count now");
    assert_eq!(caption(&rt), "Mar 2, 2025, 10:00 AM → Now · 2 words");

    // A day: the moment before its first → its last, or its last → Now.
    let day = day(&rt);
    assert_eq!(
        label(&rt, &day),
        "Sun, Mar 2, 2025 · 3 edits".replace(" · ", "")
    );
    click(&mut rt, &day);
    assert_change(&rt, "count four", "count now");
    mode(&mut rt, '1');
    assert_change(&rt, "count one", "count four");

    // Now: the newest moment → Now, and nothing since.
    click(&mut rt, "history-now");
    assert_change(&rt, "count five", "count now");
    assert!(!restorable(&rt));
    click(&mut rt, "history-show-since-then");
    assert_eq!(preview_text(&rt), "This is the note now.");
    assert!(!restorable(&rt));

    // The first moment ever: nothing → it, or it → Now.
    click(&mut rt, "history-git-4");
    assert_change(&rt, "count one", "count now");
    click(&mut rt, "history-show-this-edit");
    assert_change(&rt, "", "count one");
    assert!(caption(&rt).starts_with("Nothing → Mar 1, 2025"));

    // Restoring a day puts back its last text, whichever diff shows, as one edit.
    click(&mut rt, &day);
    mode(&mut rt, '2');
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), "count four\n");
    command(&mut rt, 'z');
    assert_eq!(text(&rt), "count now\n");
}

#[test]
fn a_commit_without_a_message_is_a_named_moment() {
    let repo = Repo::new();
    repo.backup("2025-03-02T09:00:00", "one\n");
    repo.commit("2025-03-02T10:00:00", "two\n", "");
    repo.backup("2025-03-02T11:00:00", "three\n");
    let mut rt = repo.open();
    show(&mut rt);
    // It keeps the backups around it apart.
    assert!(label(&rt, "history-git-1").starts_with("(no message)"));
    assert!(!rt.elements().iter().any(|e| {
        e.key
            .as_deref()
            .is_some_and(|k| k.starts_with("history-day-"))
    }));
}

#[test]
fn filtering_lists_moments_flat_with_their_date_and_time() {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-query");
    type_text(&mut rt, "3/2/2025");
    settle(&mut rt);
    assert_eq!(
        entries(&rt),
        ["history-git-1", "history-git-2", "history-git-3"]
    );
    assert!(label(&rt, "history-git-1").starts_with("Mar 2, 2025, 11:00 AM"));
    assert!(rt.find("history-now").is_none());
    assert_eq!(element(&rt, "history-count").text.unwrap(), "3 of 5");
}

/// Good, binary, invalid UTF-8, too large, good: newest first `history-git-0` to `-4`.
#[test]
fn a_row_that_cant_be_read_says_why_in_every_mode_and_its_neighbors_skip_it() {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "old words\n");
    repo.backup("2025-03-02T10:00:00", vec![b'x'; 2 * 1024 * 1024 + 1]);
    repo.backup("2025-03-03T10:00:00", [0xff, 0xfe, b'\n']);
    repo.backup("2025-03-04T10:00:00", b"a\0b\n");
    repo.backup("2025-03-05T10:00:00", "new words\n");
    let mut rt = repo.open();
    show(&mut rt);
    assert_change(&rt, "old words", "new words");

    for (row, why) in [
        ("history-git-1", "This revision isn’t plain text."),
        ("history-git-2", "This revision isn’t valid UTF-8."),
        ("history-git-3", "This copy is larger than 2 MiB."),
    ] {
        click(&mut rt, row);
        for digit in ['1', '2', '3', '4'] {
            command(&mut rt, digit);
            assert!(preview_text(&rt).ends_with(why), "{}", preview_text(&rt));
            assert!(!restorable(&rt));
        }
        press(&mut rt, Key::Enter);
        assert!(rt.state.history.open());
    }
    assert_eq!(text(&rt), "new words\n");
}

#[test]
fn a_commit_that_deleted_the_note_says_so() {
    let repo = Repo::new();
    let root = repo.0.0.join("workspace");
    repo.backup("2025-03-01T10:00:00", "first\n");
    run_git(&root, &["rm", "-q", "Alpha.md"]);
    run_git(&root, &["commit", "-q", "-m", "drop it"]);
    repo.backup("2025-03-03T10:00:00", "second\n");
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-git-1");
    mode(&mut rt, '2');
    assert_eq!(preview_text(&rt), "This file was deleted in this commit.");
    assert!(!restorable(&rt));
}

#[test]
fn commits_past_the_text_cap_are_read_when_a_span_needs_them() {
    let repo = week();
    let mut rt = repo.open();
    // Room for the newest commit's text and no more.
    rt.state.history.text_cap = Some("count five\n".len() as u64);
    show(&mut rt);
    open_days(&mut rt);
    // This edit needs the base, which wasn't read: it is, rather than passed over.
    wait_for(&mut rt, "the base", |rt| {
        rt.find("history-diff-line-added-1").is_some()
    });
    assert_change(&rt, "count four", "count five");
    // A shown text and its base that weren't read either.
    click(&mut rt, "history-git-3");
    wait_for(&mut rt, "an older diff", |rt| {
        rt.find("history-diff-line-added-1").is_some()
    });
    assert_change(&rt, "count one", "count two");
    // The first commit's text, under Since then, is read and restored.
    mode(&mut rt, '2');
    click(&mut rt, "history-git-4");
    wait_for(&mut rt, "the oldest text", restorable);
    assert_change(&rt, "count one", "count now");
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), "count one\n");
}

#[test]
fn the_oldest_listed_commit_is_compared_with_the_one_past_the_limit() {
    let repo = week();
    let mut rt = repo.open();
    rt.state.history.git_limit = Some(2);
    show(&mut rt);
    assert_eq!(entries(&rt), ["history-git-0", "history-git-1"]);
    click(&mut rt, "history-git-1");
    assert_change(&rt, "count three", "count four");
    // It is a base only, also when it must be read on demand.
    press(&mut rt, Key::Escape);
    rt.state.history.text_cap = Some(1);
    show(&mut rt);
    click(&mut rt, "history-git-1");
    wait_for(&mut rt, "the base", |rt| {
        rt.find("history-diff-line-added-1").is_some()
    });
    assert_change(&rt, "count three", "count four");
}

/// A note with saved versions of its own, an old commit of its first text and, on top, a
/// commit of a text the note hasn't had here.
fn saved_and_committed() -> (Repo, Runtime<State>) {
    let repo = Repo::new();
    repo.backup("2025-03-01T10:00:00", "committed\n");
    let mut rt = open(&repo.0, false);
    rt.state.use_history(repo.0.support().join("history"));
    click(&mut rt, "Alpha.md");
    command(&mut rt, 'a');
    type_text(&mut rt, "typed\n");
    command(&mut rt, 's');
    repo.backup("2030-01-01T10:00:00", "from another machine\n");
    repo.write("typed\n");
    (repo, rt)
}

/// Opens History with Git still on its way.
fn open_before_git(rt: &mut Runtime<State>) {
    rt.update(crate::history::show);
    rt.frame(0.0);
    assert!(rt.find("history-git-0").is_none());
}

#[test]
fn the_selection_follows_git_only_until_something_is_picked() {
    let (_repo, mut rt) = saved_and_committed();
    open_before_git(&mut rt);
    let local = caption(&rt);
    show_arrival(&mut rt);
    assert_ne!(caption(&rt), local);
    assert!(
        caption(&rt).contains("→ Jan 1, 2030, 10:00 AM"),
        "{}",
        caption(&rt)
    );

    // A row picked before Git arrives stays picked, though it merges into the commit that
    // held the same text first.
    press(&mut rt, Key::Escape);
    open_before_git(&mut rt);
    press_now(&mut rt, Key::End);
    show_arrival(&mut rt);
    assert_eq!(caption(&rt), "Nothing → Mar 1, 2025, 10:00 AM · 1 word");
    assert!(preview_text(&rt).contains("committed"));
}

/// A key press without letting anything arrive.
fn press_now(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
}

#[test]
fn an_edit_while_git_loads_is_never_overwritten() {
    let repo = week();
    let mut rt = repo.open();
    rt.update(crate::history::show);
    rt.update(|s, tx| {
        s.notes[0].edit.insert("From elsewhere. ");
        s.edited(0, tx);
    });
    let changed = text(&rt);
    show_arrival(&mut rt);
    open_days(&mut rt);
    assert_eq!(
        element(&rt, "history-error").text.unwrap(),
        "The note changed while History was open. Open it again."
    );
    assert!(!restorable(&rt));
    click(&mut rt, "history-git-2");
    press(&mut rt, Key::Enter);
    assert_eq!(text(&rt), changed);
}

pub(super) fn show_arrival(rt: &mut Runtime<State>) {
    wait_for(rt, "git", |rt| rt.find("history-git-0").is_some());
    settle(rt);
}

#[test]
fn a_text_note_has_no_rendered_view() {
    let dir = fixture();
    dir.file("workspace/Paper.typ", "= Paper\n");
    let mut rt = open(&dir, false);
    rt.state.use_history(dir.support().join("history"));
    click(&mut rt, "Paper.typ");
    type_text(&mut rt, "new ");
    command(&mut rt, 's');
    history(&mut rt);
    assert!(rt.find("history-show-this-edit").is_some());
    // Nothing to render, so no choice of how to show it: not even a disabled one.
    assert!(rt.find("history-show").is_none());
    assert!(rt.find("history-show-source").is_none());
    assert!(rt.find("history-show-rendered").is_none());
    assert!(rt.find("history-diff").is_some());
}

#[test]
fn the_undo_tree_compares_a_step_with_its_parent_or_with_now() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, "one ");
    pause(&mut rt, 10);
    type_text(&mut rt, "two ");
    pause(&mut rt, 10);
    type_text(&mut rt, "three");
    history(&mut rt);
    click(&mut rt, "history-undo-tree");

    click(&mut rt, "history-step-0");
    assert_change(&rt, "", "one ");
    assert!(caption(&rt).contains(" → "), "{}", caption(&rt));
    assert!(caption(&rt).ends_with("2 words"), "{}", caption(&rt));
    mode(&mut rt, '2');
    assert_change(&rt, "one ", "one two three");
    assert!(caption(&rt).contains("→ Now"), "{}", caption(&rt));

    mode(&mut rt, '1');
    click(&mut rt, "history-step--1");
    assert!(caption(&rt).starts_with("Nothing → "), "{}", caption(&rt));
    click(&mut rt, "history-step-2");
    mode(&mut rt, '2');
    assert_eq!(preview_text(&rt), "The text is the same as now.");
}

#[test]
fn a_note_with_no_file_still_compares_its_undo_points() {
    let mut state = State::load(None).unwrap();
    state.samples();
    let mut rt = runtime(state);
    history(&mut rt);
    assert!(rt.find("history-empty").is_some());
    click(&mut rt, "palette-close");
    rt.update(|s, tx| s.focus_active(tx));
    settle(&mut rt);
    let original = text(&rt);
    pause(&mut rt, 10);
    type_text(&mut rt, "Added here, a good deal of it. ");
    assert_ne!(text(&rt), original);
    history(&mut rt);
    click(&mut rt, "history-now");
    assert!(
        changes(&rt)
            .1
            .iter()
            .any(|line| line.contains("Added here"))
    );
    press(&mut rt, Key::Down);
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), original);
}
