//! Undo branches and points, driven through `Runtime` as a person uses them.

use super::*;
use rune::{Key, KeyEvent, Mods};
use std::path::Path;

mod axes;
mod compare;
mod find;
mod list;
mod panel;
mod put;
mod restore;
mod review;
mod selection;
mod tips;
mod two;

const FIRST: &str = "The first thought of the morning. ";
const SECOND: &str = "Then a second thought, much later. ";
const OTHER: &str = "A different direction altogether. ";

fn notes(dir: &Dir) -> Runtime<State> {
    let mut rt = open(dir, false);
    rt.state.use_history(dir.support().join("history"));
    rt.click("Alpha.md");
    settle(&mut rt);
    rt
}

/// Lets `seconds` pass without an edit.
fn pause(rt: &mut Runtime<State>, seconds: u64) {
    rt.state.history.skew += seconds * 1000;
}

fn text(rt: &Runtime<State>) -> String {
    rt.state.notes[0].edit.text.clone()
}

fn history(rt: &mut Runtime<State>) {
    rt.update(crate::history::show);
    settle(rt);
}

/// Chooses how the preview shows what is selected.
fn show_as(rt: &mut Runtime<State>, name: &str) {
    click(rt, &format!("history-show-{name}"));
}

/// Compares what is selected with the note now.
fn against_now(rt: &mut Runtime<State>) {
    two::shift_click(rt, "history-now");
}

/// Compares what is selected with the row below it, the one before.
fn against_before(rt: &mut Runtime<State>) {
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::SHIFT,
    });
    settle(rt);
}

/// Whether the radio button `key` is the chosen one of its group.
fn checked(rt: &Runtime<State>, key: &str) -> bool {
    let label = element(rt, key).label;
    rt.accessibility_tree().nodes.iter().any(|(_, node)| {
        node.label() == label.as_deref() && format!("{:?}", node.toggled()) == "Some(True)"
    })
}

fn click(rt: &mut Runtime<State>, key: &str) {
    rt.click(key);
    settle(rt);
}

/// The text the History list shows for the entry `key`.
fn label(rt: &Runtime<State>, key: &str) -> String {
    let elements = rt.elements();
    let row = elements
        .iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no {key}"));
    elements
        .iter()
        .filter(|e| e.path.starts_with(&row.path))
        .filter_map(|e| e.text.clone())
        .collect()
}

fn element(rt: &Runtime<State>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no {key}"))
}

/// The text shown inside the preview pane (whether a plain status message or diff rows).
fn preview_text(rt: &Runtime<State>) -> String {
    label(rt, "history-preview")
}

/// The keys of the entries the list shows, top to bottom.
fn entries(rt: &Runtime<State>) -> Vec<String> {
    let mut found: Vec<(f32, String)> = rt
        .elements()
        .iter()
        .filter_map(|e| {
            let key = e.key.as_deref()?;
            let entry = [
                "history-step-",
                "history-point-",
                "history-version-",
                "history-git-",
            ]
            .iter()
            .any(|kind| key.starts_with(kind));
            entry.then(|| (e.target[1], key.to_owned()))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, key)| key).collect()
}

fn find_entry(rt: &Runtime<State>, containing: &str) -> String {
    entries(rt)
        .into_iter()
        .find(|key| label(rt, key).contains(containing))
        .unwrap_or_else(|| {
            let all: Vec<_> = entries(rt).iter().map(|k| label(rt, k)).collect();
            panic!("no entry with {containing:?} in {all:#?}")
        })
}

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    settle(rt);
}

fn redo(rt: &mut Runtime<State>) {
    rt.click("format-redo");
    settle(rt);
}

/// Types, pauses, types more, takes it all back and writes something else: the shape that
/// loses text in a linear history. Returns the abandoned text and the current one.
fn branch(rt: &mut Runtime<State>) -> (String, String) {
    type_text(rt, FIRST);
    pause(rt, 10);
    type_text(rt, SECOND);
    let abandoned = text(rt);
    command(rt, 'z');
    assert_eq!(
        text(rt),
        "# Alpha\n",
        "one undo takes back the typing run, as before"
    );
    pause(rt, 10);
    type_text(rt, OTHER);
    (abandoned, text(rt))
}

#[test]
fn an_abandoned_branch_is_listed_returned_to_and_kept_across_a_restart() {
    let dir = fixture();
    let mut rt = notes(&dir);
    let (abandoned, current) = branch(&mut rt);
    // Undo and redo stay on the current branch.
    command(&mut rt, 'z');
    assert_eq!(text(&rt), "# Alpha\n");
    redo(&mut rt);
    assert_eq!(text(&rt), current);

    history(&mut rt);
    open_days(&mut rt);
    let stopped = find_entry(&rt, "Before undo");
    assert!(element(&rt, &stopped).help.unwrap().contains("words added"));
    find_entry(&rt, "Pause");
    // Returning to a point is one new edit, which undo takes back.
    click(&mut rt, &stopped);
    against_now(&mut rt);
    let preview = preview_text(&rt);
    assert!(preview.contains("first thought") && preview.contains("different direction"));
    click(&mut rt, &stopped);
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), abandoned);
    assert!(!rt.state.history.open());
    command(&mut rt, 'z');
    assert_eq!(text(&rt), current);

    // All steps moves along the branches, and undo and redo follow the one gone to.
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    let current_key = find_entry(&rt, "Current");
    assert!(label(&rt, "history-step--1").contains("Oldest kept text"));
    // The abandoned branch is the steps that added the second thought.
    click(&mut rt, "history-step-1");
    assert_ne!("history-step-1", current_key);
    click(&mut rt, "history-jump");
    assert_eq!(text(&rt), abandoned);
    command(&mut rt, 'z');
    assert_eq!(text(&rt), "# Alpha\n");
    redo(&mut rt);
    assert_eq!(text(&rt), abandoned);

    command(&mut rt, 's');
    rt.state.history.writer.flush();
    drop(rt);

    let mut rt = notes(&dir);
    assert_eq!(text(&rt), abandoned);
    command(&mut rt, 'z');
    assert_eq!(
        text(&rt),
        "# Alpha\n",
        "kept steps group as they did before"
    );
    redo(&mut rt);
    assert_eq!(text(&rt), abandoned);
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    let other = entries(&rt)
        .into_iter()
        .find(|key| {
            click(&mut rt, key);
            preview_text(&rt).contains("different direction")
        })
        .expect("the other branch is still listed");
    click(&mut rt, &other);
    click(&mut rt, "history-jump");
    assert_eq!(text(&rt), current);
    command(&mut rt, 'z');
    assert_eq!(text(&rt), "# Alpha\n");
}

#[test]
fn the_list_is_driven_by_the_keyboard_and_says_when_it_is_empty() {
    let dir = fixture();
    let mut rt = notes(&dir);
    history(&mut rt);
    assert_eq!(
        element(&rt, "history-empty").text.unwrap(),
        "Saved versions, Git commits, and edit checkpoints appear here as you edit and save this note."
    );
    click(&mut rt, "history-undo-tree");
    assert_eq!(
        element(&rt, "history-empty").text.unwrap(),
        "Your edits and undo branches appear here as you edit this note."
    );
    click(&mut rt, "palette-close");

    let (abandoned, current) = branch(&mut rt);
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    // The current step is chosen, so there is nothing to jump to.
    assert!(element(&rt, "history-jump").disabled);
    press(&mut rt, Key::Home);
    assert!(label(&rt, "history-step--1").contains("Oldest kept text"));
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert!(!rt.state.history.open());
    assert_eq!(text(&rt), abandoned);
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    press(&mut rt, Key::End);
    press(&mut rt, Key::Enter);
    assert_eq!(text(&rt), current);
    history(&mut rt);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.history.open());
}

#[test]
fn a_large_paste_and_steady_typing_get_their_own_points() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, "Some words written before the paste. ");
    let before = text(&rt);
    type_text(&mut rt, &"pasted words ".repeat(30));
    for _ in 0..80 {
        pause(&mut rt, 4);
        type_text(&mut rt, "more ");
    }
    let end = text(&rt);
    history(&mut rt);
    open_days(&mut rt);
    let large = find_entry(&rt, "Before a large edit");
    find_entry(&rt, "While typing");
    click(&mut rt, &large);
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), before);
    command(&mut rt, 'z');
    assert_eq!(text(&rt), end);
}

#[test]
fn saved_versions_sit_beside_points_and_mark_what_they_hold() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, FIRST);
    pause(&mut rt, 10);
    command(&mut rt, 's');
    let saved = text(&rt);
    pause(&mut rt, 10);
    type_text(&mut rt, SECOND);
    history(&mut rt);
    open_days(&mut rt);
    let tips: Vec<String> = entries(&rt)
        .iter()
        .map(|key| element(&rt, key).help.unwrap())
        .collect();
    // The saved state is listed once, as its version; so is the text before the save.
    assert_eq!(tips.len(), 2, "{tips:#?}");
    assert!(tips.iter().all(|tip| tip.contains("Saved version")));
    click(&mut rt, "history-version-0");
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), saved);
}

#[test]
fn a_change_while_history_is_open_is_not_overwritten() {
    let dir = fixture();
    let mut rt = notes(&dir);
    branch(&mut rt);
    history(&mut rt);
    open_days(&mut rt);
    let stopped = find_entry(&rt, "Before undo");
    click(&mut rt, &stopped);
    rt.update(|s, tx| {
        s.notes[0].edit.insert("From elsewhere. ");
        s.edited(0, tx);
    });
    let now = text(&rt);
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), now);
    assert!(rt.find("history-error").is_some());
}

#[test]
fn a_reload_while_history_is_open_leaves_old_entries_unusable() {
    let dir = fixture();
    let mut rt = notes(&dir);
    branch(&mut rt);
    command(&mut rt, 's');
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    std::fs::write(dir.0.join("workspace/Alpha.md"), "Another app's text.\n").unwrap();
    rt.update(|s, _| {
        s.reload_from_disk(0);
    });
    settle(&mut rt);
    assert_eq!(text(&rt), "Another app's text.\n");
    click(&mut rt, "history-step--1");
    assert_eq!(
        element(&rt, "history-error").text.unwrap(),
        "The note changed while History was open. Open it again."
    );
    press(&mut rt, Key::End);
    press(&mut rt, Key::Enter);
    assert_eq!(text(&rt), "Another app's text.\n");
}

#[test]
fn vim_undo_and_redo_keep_the_same_branches() {
    let dir = fixture();
    let mut rt = notes(&dir);
    rt.state.ui.prefs.editor.keys = crate::prefs::Keybindings::Vim;
    rt.state.ui.prefs.editor.start_in_insert = false;
    rt.update(|s, tx| {
        s.show_view(crate::panes::View::Source, tx);
        s.notes[0].edit.set_caret(0);
        s.focus_active(tx);
    });
    settle(&mut rt);
    let key = |rt: &mut Runtime<State>, c: &str| press(rt, Key::Text(c.into()));
    for c in ["x", "x"] {
        key(&mut rt, c);
    }
    assert_eq!(text(&rt), "Alpha\n");
    key(&mut rt, "u");
    key(&mut rt, "u");
    assert_eq!(text(&rt), "# Alpha\n");
    key(&mut rt, "i");
    type_text(&mut rt, "Vim ");
    press(&mut rt, Key::Escape);
    let current = text(&rt);
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    assert!(entries(&rt).len() >= 4, "{:?}", entries(&rt));
    click(&mut rt, "history-step-1");
    click(&mut rt, "history-jump");
    assert_eq!(text(&rt), "Alpha\n");
    key(&mut rt, "u");
    assert_eq!(text(&rt), " Alpha\n");
    rt.key(KeyEvent {
        key: Key::Command('r'),
        mods: Mods::CTRL,
    });
    settle(&mut rt);
    assert_eq!(text(&rt), "Alpha\n");
    assert_ne!(current, text(&rt));
}

#[test]
fn both_panes_of_a_split_share_one_history() {
    let dir = fixture();
    let mut rt = notes(&dir);
    rt.update(|s, tx| s.show_view(crate::panes::View::Beside, tx));
    settle(&mut rt);
    let (abandoned, current) = branch(&mut rt);
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    assert_eq!(entries(&rt).len(), 4);
    click(&mut rt, "palette-close");
    assert_eq!(*rt.state.notes[0].tree.text, current);
    assert!(rt.state.notes[0].tree.text_of(Some(1)).as_deref() == Some(abandoned.as_str()));
}

fn history_dir(dir: &Dir) -> std::path::PathBuf {
    crate::undo_history::directory(
        &dir.support().join("history"),
        Path::new(&dir.0.join("workspace/Alpha.md")),
    )
}

#[test]
fn a_damaged_history_file_never_blocks_opening_a_note() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, FIRST);
    command(&mut rt, 's');
    let saved = text(&rt);
    drop(rt);
    let file = history_dir(&dir).join("tree.json");
    let whole = std::fs::read(&file).unwrap();
    let mut stale: serde_json::Value = serde_json::from_slice(&whole).unwrap();
    stale["steps"][0][1] = 9999.into();
    let damaged = [
        whole[..whole.len() / 2].to_vec(),
        b"not history".to_vec(),
        vec![0xff; 64],
        b"{\"format\":1}".to_vec(),
        stale.to_string().into_bytes(),
    ];
    for bytes in damaged {
        std::fs::write(&file, bytes).unwrap();
        let mut rt = notes(&dir);
        assert_eq!(text(&rt), saved);
        assert_eq!(rt.state.notes[0].edit.history_len(), (0, 0));
        assert!(rt.state.notes[0].tree.steps.is_empty());
        history(&mut rt);
        click(&mut rt, "palette-close");
        type_text(&mut rt, "x");
        command(&mut rt, 'z');
        assert_eq!(text(&rt), saved);
    }
}

#[test]
fn undo_history_from_an_earlier_build_still_loads() {
    let dir = fixture();
    let folder = history_dir(&dir);
    std::fs::create_dir_all(&folder).unwrap();
    // What the earlier build wrote: one line of Rune history, here with a redo step.
    let mut edit = rune::TextEdit::new("");
    edit.insert("# Alpha\n");
    edit.undo_group(|edit| edit.insert("one\n"));
    edit.undo_group(|edit| edit.insert("two\n"));
    edit.undo();
    let history_json = edit.history_json(200, 1 << 22).unwrap();
    std::fs::write(
        folder.join("undo.json"),
        rune::rune_json::to_vec(&history_json).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.0.join("workspace/Alpha.md"), "# Alpha\none\n").unwrap();

    let mut rt = notes(&dir);
    assert_eq!(rt.state.notes[0].edit.history_len(), (2, 1));
    redo(&mut rt);
    assert_eq!(text(&rt), "# Alpha\none\ntwo\n");
    command(&mut rt, 'z');
    command(&mut rt, 'z');
    assert_eq!(text(&rt), "# Alpha\n");
    history(&mut rt);
    click(&mut rt, "history-undo-tree");
    assert_eq!(entries(&rt).len(), 4);
    click(&mut rt, "palette-close");
    redo(&mut rt);
    command(&mut rt, 's');
    rt.state.history.writer.flush();
    assert!(folder.join("tree.json").exists());
    assert!(!folder.join("undo.json").exists());
}

#[test]
fn renaming_a_note_keeps_its_undo_history_and_turning_history_off_removes_it() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, FIRST);
    command(&mut rt, 's');
    let saved = text(&rt);
    rt.update(|s, tx| s.commit_rename("Alpha.md", "Renamed.md", tx));
    settle(&mut rt);
    rt.state.history.writer.flush();
    drop(rt);

    let mut rt = open(&dir, false);
    rt.state.use_history(dir.support().join("history"));
    click(&mut rt, "Renamed.md");
    assert_eq!(text(&rt), saved);
    assert_eq!(rt.state.notes[0].edit.history_len(), (1, 0));
    rt.update(|s, tx| {
        s.ui.open = true;
        s.ui.section = crate::settings::Section::Editor;
        s.focus_active(tx);
        s.ui.open = true;
        s.history.ask_clear();
    });
    settle(&mut rt);
    rt.click("confirm-clear-undo-history");
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.history_len(), (0, 0));
    drop(rt);
    let mut rt = open(&dir, false);
    rt.state.use_history(dir.support().join("history"));
    click(&mut rt, "Renamed.md");
    assert_eq!(rt.state.notes[0].edit.history_len(), (0, 0));
}

#[test]
fn quitting_keeps_every_version_and_the_undo_steps_of_the_last_save() {
    let dir = fixture();
    let mut rt = notes(&dir);
    let mut saved = vec![dir.read("workspace/Alpha.md")];
    for round in 0..4 {
        pause(&mut rt, 200);
        type_text(&mut rt, &format!("Line {round}. "));
        command(&mut rt, 's');
        saved.push(dir.read("workspace/Alpha.md"));
    }
    assert_eq!(saved.last().unwrap(), &text(&rt));
    assert!(saved.windows(2).all(|pair| pair[0] != pair[1]));
    rt.state.flush_writes();
    let path = dir.0.join("workspace/Alpha.md").canonicalize().unwrap();
    let kept = crate::undo_history::directory(&dir.support().join("history"), &path);
    // Every text the file has held is a version, in the order it was saved.
    let mut versions: Vec<(String, String)> = std::fs::read_dir(&kept)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".txt"))
        .map(|name| {
            let body = std::fs::read_to_string(kept.join(&name)).unwrap();
            (name, body)
        })
        .collect();
    versions.sort();
    let bodies: Vec<String> = versions.into_iter().map(|(_, body)| body).collect();
    assert_eq!(bodies, saved);
    let tree = std::fs::read_to_string(kept.join("tree.json")).unwrap();
    assert!(tree.contains("Line 3."), "{tree}");
}

fn run_git(root: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.name=Test Author",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed");
}

fn right_click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

#[test]
fn cmd_k_version_history_loads_git_commits_filters_and_restores_across_renames() {
    let dir = Dir::new();
    let root = dir.0.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    run_git(&root, &["init", "-q"]);

    let v1 =
        "# Essay\n\nOpening paragraph.\n\nOld first thought.\n\nMiddle.\n\nOld second thought.\n";
    let v2 =
        "# Essay\n\nOpening paragraph.\n\nNew first thought.\n\nMiddle.\n\nOld second thought.\n";
    let v3 =
        "# Essay\n\nOpening paragraph.\n\nNew first thought.\n\nMiddle.\n\nNew second thought.\n";

    dir.file("workspace/Draft.md", v1);
    run_git(&root, &["add", "Draft.md"]);
    run_git(&root, &["commit", "-q", "-m", "initial draft"]);

    dir.file("workspace/Draft.md", v2);
    run_git(&root, &["add", "Draft.md"]);
    run_git(&root, &["commit", "-q", "-m", "revise first thought"]);

    run_git(&root, &["mv", "Draft.md", "YouTube.md"]);
    run_git(&root, &["commit", "-q", "-m", "rename to YouTube"]);

    dir.file("workspace/YouTube.md", v3);
    run_git(&root, &["add", "YouTube.md"]);
    run_git(&root, &["commit", "-q", "-m", "revise second thought"]);

    let mut rt = open(&dir, false);
    rt.click("YouTube.md");
    settle(&mut rt);
    assert!(rt.state.notes[0].tree.steps.is_empty());

    // Open Version history via Cmd+K, just as a person does.
    command(&mut rt, 'k');
    type_text(&mut rt, "version history");
    press(&mut rt, Key::Enter);
    wait_for(&mut rt, "git commits", |rt| {
        rt.find("history-git-0").is_some()
    });
    settle(&mut rt);

    assert_eq!(entries(&rt).len(), 4);
    assert!(label(&rt, "history-git-0").contains("revise second thought"));
    assert!(label(&rt, "history-git-3").contains("initial draft"));
    // The latest commit matches the unmodified buffer, alone or compared with it.
    against_now(&mut rt);
    assert_eq!(preview_text(&rt), "Both have the same text.");
    assert!(element(&rt, "history-restore").disabled);

    // Selecting the oldest commit (before the rename) previews scattered hunks in DiffView.
    click(&mut rt, "history-git-3");
    against_now(&mut rt);
    wait_for(&mut rt, "oldest git diff", |rt| {
        preview_text(rt).contains("Old first thought")
    });
    let preview = preview_text(&rt);
    assert!(preview.contains("Old first thought"));
    assert!(preview.contains("Old second thought"));
    assert!(preview.contains("unmodified line"));

    // Filtering narrows the list by commit message and restores when chosen.
    click(&mut rt, "history-query");
    type_text(&mut rt, "initial");
    assert_eq!(entries(&rt), ["history-git-3"]);
    assert_eq!(element(&rt, "history-count").text.unwrap(), "1 of 4");
    click(&mut rt, "history-restore");
    assert!(!rt.state.history.open());
    assert_eq!(text(&rt), v1);

    // Restoring a Git commit is a single undoable edit.
    command(&mut rt, 'z');
    assert_eq!(text(&rt), v3);
}

#[test]
fn right_clicking_file_tab_or_page_title_opens_version_history() {
    let dir = fixture();
    let root = dir.0.join("workspace");
    run_git(&root, &["init", "-q"]);
    dir.file("workspace/Alpha.md", "# Alpha\n\nfirst\n");
    run_git(&root, &["add", "Alpha.md"]);
    run_git(&root, &["commit", "-q", "-m", "alpha initial"]);
    dir.file("workspace/Alpha.md", "# Alpha\n\nsecond\n");
    run_git(&root, &["add", "Alpha.md"]);
    run_git(&root, &["commit", "-q", "-m", "alpha second"]);

    let mut rt = open(&dir, false);
    // 1. File explorer row (even before the file is open).
    right_click(&mut rt, "Alpha.md");
    assert!(rt.find("menu-history").is_some());
    click(&mut rt, "menu-history");
    wait_for(&mut rt, "explorer git history", |rt| {
        rt.find("history-git-0").is_some()
    });
    assert_eq!(rt.state.active_relative().as_deref(), Some("Alpha.md"));
    press(&mut rt, Key::Escape);
    assert!(!rt.state.history.open());

    // 2. Tab context menu.
    right_click(&mut rt, "t-note-0");
    assert!(rt.find("menu-history").is_some());
    click(&mut rt, "menu-history");
    wait_for(&mut rt, "tab git history", |rt| {
        rt.find("history-git-0").is_some()
    });
    press(&mut rt, Key::Escape);
    assert!(!rt.state.history.open());

    // 3. Inline page title context menu (with sidebar closed too).
    command(&mut rt, '/');
    settle(&mut rt);
    right_click(&mut rt, "note-title");
    assert!(rt.find("menu-history").is_some());
    click(&mut rt, "menu-history");
    wait_for(&mut rt, "title git history", |rt| {
        rt.find("history-git-0").is_some()
    });
    press(&mut rt, Key::Escape);
    assert!(!rt.state.history.open());
}

#[test]
fn pressing_a_fold_row_in_the_diff_shows_the_lines_it_hides() {
    let dir = fixture();
    let root = dir.0.join("workspace");
    run_git(&root, &["init", "-q"]);
    let lines: String = (1..=12).map(|n| format!("line {n}\n")).collect();
    dir.file("workspace/Alpha.md", &lines);
    run_git(&root, &["add", "Alpha.md"]);
    run_git(&root, &["commit", "-q", "-m", "long"]);
    dir.file("workspace/Alpha.md", &lines.replace("line 12", "last line"));

    let mut rt = open(&dir, false);
    right_click(&mut rt, "Alpha.md");
    click(&mut rt, "menu-history");
    wait_for(&mut rt, "git history", |rt| {
        rt.find("history-git-0").is_some()
    });
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    wait_for(&mut rt, "the diff", |rt| {
        rt.find("history-diff-gap-0").is_some()
    });
    assert!(rt.find("history-diff-line-context-1").is_none());

    click(&mut rt, "history-diff-gap-0");
    assert!(rt.find("history-diff-gap-0").is_none());
    assert!(rt.find("history-diff-line-context-1").is_some());

    // The footer toggle unfolds every version, also after History is opened again.
    press(&mut rt, Key::Escape);
    right_click(&mut rt, "Alpha.md");
    click(&mut rt, "menu-history");
    wait_for(&mut rt, "git history again", |rt| {
        rt.find("history-git-0").is_some()
    });
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    wait_for(&mut rt, "the folded diff", |rt| {
        rt.find("history-diff-gap-0").is_some()
    });
    click(&mut rt, "history-unmodified");
    assert!(rt.find("history-diff-gap-0").is_none());
    assert!(rt.find("history-diff-line-context-1").is_some());
    press(&mut rt, Key::Escape);
    right_click(&mut rt, "Alpha.md");
    click(&mut rt, "menu-history");
    wait_for(&mut rt, "git history once more", |rt| {
        rt.find("history-git-0").is_some()
    });
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    wait_for(&mut rt, "the unfolded diff", |rt| {
        rt.find("history-diff-line-context-1").is_some()
    });
    click(&mut rt, "history-unmodified");
    assert!(rt.find("history-diff-gap-0").is_some());
}

#[test]
fn automatic_vault_backups_are_listed_by_day_and_found_by_their_message() {
    let dir = fixture();
    let root = dir.0.join("workspace");
    run_git(&root, &["init", "-q"]);
    run_git(&root, &["add", "Alpha.md"]);
    let message = "vault backup: 2026-10-12 15:32:16";
    run_git(&root, &["commit", "-q", "-m", message]);

    let mut rt = open(&dir, false);
    right_click(&mut rt, "Alpha.md");
    click(&mut rt, "menu-history");
    wait_for(&mut rt, "git history", |rt| {
        rt.find("history-git-0").is_some()
    });
    assert!(label(&rt, "history-git-0").starts_with("Today"));
    assert!(!label(&rt, "history-git-0").contains("vault backup"));

    click(&mut rt, "history-query");
    type_text(&mut rt, "15:32");
    settle(&mut rt);
    assert_eq!(entries(&rt), ["history-git-0"]);
}

#[test]
fn command_g_opens_version_history_for_the_note_in_use() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    click(&mut rt, "Alpha.md");
    command(&mut rt, 'g');
    assert!(rt.state.history.open());
    assert!(rt.find("history-query").is_some());
    press(&mut rt, Key::Escape);
    assert!(!rt.state.history.open());
}

#[test]
fn the_preview_switches_between_changes_the_rendered_version_and_its_source() {
    let dir = fixture();
    let root = dir.0.join("workspace");
    run_git(&root, &["init", "-q"]);
    dir.file("workspace/Alpha.md", "# Old title\n\n**bold** words\n");
    run_git(&root, &["add", "Alpha.md"]);
    run_git(&root, &["commit", "-q", "-m", "first"]);
    dir.file("workspace/Alpha.md", "# New title\n");

    let mut rt = open(&dir, false);
    right_click(&mut rt, "Alpha.md");
    click(&mut rt, "menu-history");
    wait_for(&mut rt, "git history", |rt| {
        rt.find("history-git-0").is_some()
    });
    click(&mut rt, "history-git-0");
    against_now(&mut rt);
    wait_for(&mut rt, "the diff", |rt| {
        rt.find("history-diff-line-removed-1").is_some()
    });

    click(&mut rt, "history-show-rendered");
    assert!(rt.find("history-diff-line-removed-1").is_none());
    assert!(rt.find("history-unmodified").is_none());
    // The comparison shows the newer text, the note now, and marks what the version had.
    let field = element(&rt, "history-version-text");
    assert!(field.text.unwrap().contains("New title"));

    show_as(&mut rt, "source");
    assert!(rt.find("history-diff-line-removed-1").is_some());

    // The choice is kept, and Return still restores what is shown.
    show_as(&mut rt, "rendered");
    press(&mut rt, Key::Escape);
    command(&mut rt, 'g');
    wait_for(&mut rt, "git history again", |rt| {
        rt.find("history-git-0").is_some()
    });
    click(&mut rt, "history-git-0");
    wait_for(&mut rt, "the rendered version", |rt| {
        rt.find("history-rendered").is_some()
    });
    click(&mut rt, "history-restore");
    assert!(text(&rt).contains("Old title"));
}

#[test]
fn the_preview_buttons_have_no_chords_and_are_pressed_by_keyboard_focus() {
    let dir = fixture();
    let mut rt = notes(&dir);
    rt.click("notes");
    rt.click("notes/Beta.md");
    settle(&mut rt);
    rt.click("Alpha.md");
    settle(&mut rt);
    type_text(&mut rt, "More. ");
    command(&mut rt, 's');
    history(&mut rt);
    let (tabs, active) = (rt.state.tabs.clone(), rt.state.active);
    assert!(tabs.len() > 1);
    let shown = |rt: &Runtime<State>| label(rt, "history-preview-pane");
    let before = shown(&rt);
    for digit in ['1', '2', '3', '4'] {
        command(&mut rt, digit);
        settle(&mut rt);
        assert!(rt.state.history.open(), "{digit}");
        assert_eq!(
            (&rt.state.tabs, rt.state.active),
            (&tabs, active),
            "{digit}"
        );
        assert_eq!(shown(&rt), before, "{digit}");
    }
    let note = text(&rt);
    // Tab reaches the chosen one of the two, and an arrow chooses the other.
    {
        let (from, to, key) = ("source", "rendered", Key::Left);
        let button = format!("history-show-{from}");
        for _ in 0..40 {
            if element(&rt, &button).focused {
                break;
            }
            press(&mut rt, Key::Tab);
        }
        assert!(element(&rt, &button).focused, "Tab reaches {from}");
        let before = shown(&rt);
        press(&mut rt, key);
        let other = format!("history-show-{to}");
        assert!(element(&rt, &other).focused, "{to}");
        assert!(checked(&rt, &other), "{to}");
        assert_ne!(shown(&rt), before, "{to}");
        assert!(rt.state.history.open(), "{to} must not restore");
        assert_eq!(text(&rt), note);
    }
}
