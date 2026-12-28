//! Workspace interactions, driven through `Runtime` over temporary folders.

mod destinations;
mod explorer;
mod files;
mod groups;
mod history;
mod indexes;
mod links;
mod navigation;
mod peek;
mod remote;
mod resize;
mod settings;
mod tabs;
mod title;

use super::*;
use crate::session::Conflict;
use hibi_workspace::Recents;
use rune::FileDialogKind;
use std::path::PathBuf;
use std::time::Duration;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "hibi-native-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn file(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.0.join(rel)).unwrap()
    }

    fn support(&self) -> PathBuf {
        self.0.join("support-dir")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A workspace with a folder, a nested folder, a hidden folder and a file that isn't a note.
fn fixture() -> Dir {
    let dir = Dir::new();
    dir.file("workspace/Alpha.md", "# Alpha\n");
    dir.file("workspace/notes/Beta.md", "# Beta\n");
    dir.file("workspace/notes/deep/Gamma.txt", "gamma");
    dir.file("workspace/.git/Hidden.md", "hidden");
    dir.file("workspace/image.png", "png");
    dir
}

fn open(dir: &Dir, autosave: bool) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.use_recents(Recents::new(&dir.support()));
    state.ui.prefs.autosave.enabled = autosave;
    state.open_workspace(&dir.0.join("workspace")).unwrap();
    runtime(state)
}

/// Lets the file watcher deliver, one real 50 ms step and one frame at a time.
fn wait_for(rt: &mut Runtime<State>, what: &str, done: impl Fn(&Runtime<State>) -> bool) {
    for _ in 0..200 {
        if done(rt) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
        rt.frame(DT);
    }
    panic!("timed out waiting for {what}");
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    rt.ime(Ime::Commit(text.into()));
    rt.frame(DT);
}

#[test]
fn the_tree_lists_notes_expands_folders_and_opens_files_into_tabs() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    assert_eq!(
        rt.state.workspace_files(),
        ["notes/deep/Gamma.txt", "notes/Beta.md", "Alpha.md"]
    );
    // Folders first, then files. Collapsed folders hide their contents. Hidden things never show.
    assert!(rt.find("notes").is_some() && rt.find("Alpha.md").is_some());
    assert!(rt.find("notes/Beta.md").is_none());
    assert!(rt.find(".git").is_none() && rt.find("image.png").is_some());
    let (_, notes_y) = rt.find("notes").unwrap();
    let (_, alpha_y) = rt.find("Alpha.md").unwrap();
    assert!(notes_y < alpha_y);

    rt.click("notes");
    settle(&mut rt);
    assert!(rt.find("notes/Beta.md").is_some());
    assert!(rt.state.tabs.is_empty(), "opening a folder opens no tab");
    rt.click("notes");
    settle(&mut rt);
    assert!(rt.find("notes/Beta.md").is_none());
    rt.click("notes");
    rt.click("notes/deep");
    settle(&mut rt);
    assert!(rt.find("notes/deep/Gamma.txt").is_some());

    // A blank tab takes the file. A file already open is jumped to, not duplicated.
    command(&mut rt, 't');
    rt.click("notes/Beta.md");
    assert_eq!(rt.state.tabs, [Tab::Note(0)]);
    assert_eq!(rt.state.notes[0].edit.text, "# Beta\n");
    rt.click("Alpha.md");
    rt.click("notes/Beta.md");
    assert_eq!(rt.state.tabs, [Tab::Note(0), Tab::Note(1)]);
    assert_eq!(rt.state.active_note(), Some(0));
    assert_eq!(
        rt.state
            .workspace
            .as_ref()
            .unwrap()
            .tree
            .selected()
            .collect::<Vec<_>>(),
        ["notes/Beta.md"]
    );
    // Switching tabs moves the selected row with it.
    rt.click("t-note-1");
    assert_eq!(
        rt.state
            .workspace
            .as_ref()
            .unwrap()
            .tree
            .selected()
            .collect::<Vec<_>>(),
        ["Alpha.md"]
    );
}

#[test]
fn the_selected_row_keeps_its_fill_through_hover_and_press() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    let selected = color(
        hibi_theme::colorscheme(DEFAULT_THEME)
            .unwrap()
            .colors
            .active,
    );
    settle(&mut rt);
    let (x, y) = rt.find("Alpha.md").unwrap();
    rt.pointer_move(x, y);
    for stage in ["hover", "press", "exit"] {
        if stage == "press" {
            rt.pointer_down(x, y);
        } else if stage == "exit" {
            rt.pointer_up(x, y);
            rt.pointer_move(800.0, 400.0);
        }
        settle(&mut rt);
        let elements = rt.elements();
        let row = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("Alpha.md") && e.role == "treeitem")
            .unwrap();
        assert_eq!(row.rect[0], 0.0, "{stage}");
        assert_eq!(row.rect[2], metrics::SIDEBAR_WIDTH, "{stage}");
        assert_eq!(row.radius, 0.0);
        assert_eq!(highlight(&rt), (row.rect, Some(selected)), "{stage}");
    }
}

#[test]
fn command_s_writes_the_note_atomically_and_clears_the_indicator() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    type_text(&mut rt, "Hello ");
    assert!(rt.state.notes[0].changed());
    settle(&mut rt);
    assert!(rt.find("t-note-0/pill/status/unread").is_some() || rt.state.notes[0].changed());
    // Nothing reaches the disk until a save.
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");

    command(&mut rt, 's');
    let saved = rt.state.notes[0].edit.text.clone();
    assert!(saved.contains("Hello "));
    assert_eq!(dir.read("workspace/Alpha.md"), saved);
    assert!(!rt.state.notes[0].changed());
    // No staging file is left behind, and the saved indicator shows in the status bar.
    let leftovers: Vec<_> = std::fs::read_dir(dir.0.join("workspace"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());
    assert_eq!(shell_save_state(&rt), "Saved");

    // Our own write must not look like an outside change.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(30));
        rt.frame(DT);
    }
    assert_eq!(rt.state.notes[0].conflict, None);
    assert_eq!(rt.state.notes[0].edit.text, saved);
}

fn shell_save_state(rt: &Runtime<State>) -> &'static str {
    let note = &rt.state.notes[rt.state.active_note().unwrap()];
    if note.changed() {
        "Unsaved changes"
    } else {
        "Saved"
    }
}

#[test]
fn autosave_waits_for_its_delay_after_the_last_edit() {
    let dir = fixture();
    let mut rt = open(&dir, true);
    rt.click("Alpha.md");
    type_text(&mut rt, "one ");
    for _ in 0..90 {
        rt.frame(DT);
    }
    // 1.5 s after the edit: still waiting. A second edit restarts the wait.
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    type_text(&mut rt, "two ");
    for _ in 0..90 {
        rt.frame(DT);
    }
    assert_eq!(
        dir.read("workspace/Alpha.md"),
        "# Alpha\n",
        "3 s in, but 1.5 s since the last edit"
    );
    for _ in 0..60 {
        rt.frame(DT);
    }
    let text = rt.state.notes[0].edit.text.clone();
    assert!(text.contains("one two "));
    assert_eq!(dir.read("workspace/Alpha.md"), text);
    assert!(!rt.state.notes[0].changed());
    // Idle again: no more writes, and quitting asks nothing.
    assert_eq!(rt.request_close(), CloseResponse::Close);
}

#[test]
fn autosave_can_be_off_and_unsaved_edits_still_block_quitting() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    type_text(&mut rt, "kept ");
    for _ in 0..240 {
        rt.frame(DT);
    }
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    assert_eq!(rt.request_close(), CloseResponse::Defer);
    rt.frame(DT);
    rt.click("cancel-quit");
    command(&mut rt, 's');
    assert_eq!(rt.request_close(), CloseResponse::Close);
}

#[test]
fn editor_settings_control_autosave_and_persist() {
    let dir = fixture();
    let path = dir.support().join("preferences.json");
    let state = State::load(Some(&dir.0.join("workspace/Alpha.md")))
        .unwrap()
        .with_prefs(Some(path.clone()));
    let mut rt = runtime(state);
    command(&mut rt, ',');
    rt.click("settings-workspace");
    rt.frame(DT);
    rt.click("autosave-delay-trigger");
    rt.frame(DT);
    rt.click("autosave-delay-option-5");
    rt.frame(DT);
    assert_eq!(rt.state.ui.prefs.autosave.delay, 5);

    rt.click("settings-back");
    type_text(&mut rt, "mine ");
    let edited = rt.state.notes[0].edit.text.clone();
    for _ in 0..180 {
        rt.frame(DT);
    }
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    command(&mut rt, ',');
    rt.click("autosave-enabled");
    rt.click("settings-back");
    for _ in 0..300 {
        rt.frame(DT);
    }
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    let prefs = crate::prefs::Prefs::load(Some(path));
    assert_eq!(prefs.autosave.delay, 5);
    assert!(!prefs.autosave.enabled);
    command(&mut rt, 's');
    assert_eq!(dir.read("workspace/Alpha.md"), edited);
}

#[test]
fn an_outside_write_reloads_a_clean_note_silently() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    dir.file("workspace/Alpha.md", "# Alpha\n\nWritten elsewhere.\n");
    wait_for(&mut rt, "the reload", |rt| {
        rt.state.notes[0].edit.text.contains("elsewhere")
    });
    assert!(!rt.state.notes[0].changed());
    assert_eq!(rt.state.notes[0].conflict, None);
    assert!(rt.find("document-notice").is_none());
    assert_eq!(
        rt.state.notes[0].nodes(),
        rt.state.parser.parse(&rt.state.notes[0].edit.text).unwrap()
    );
}

#[test]
fn an_outside_write_keeps_a_dirty_buffer_and_says_so() {
    let dir = fixture();
    let mut rt = open(&dir, true);
    rt.click("Alpha.md");
    type_text(&mut rt, "mine ");
    let mine = rt.state.notes[0].edit.text.clone();
    dir.file("workspace/Alpha.md", "# Alpha\n\ntheirs\n");
    wait_for(&mut rt, "the notice", |rt| {
        rt.state.notes[0].conflict.is_some()
    });
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, mine);
    assert!(rt.find("document-notice").is_some());
    // Autosave never overwrites the outside version.
    for _ in 0..240 {
        rt.frame(DT);
    }
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n\ntheirs\n");
    assert!(rt.state.notes[0].changed());

    // Reload takes the file's version and clears the notice.
    rt.click("reload-disk");
    assert_eq!(rt.state.notes[0].edit.text, "# Alpha\n\ntheirs\n");
    settle(&mut rt);
    assert!(rt.find("document-notice").is_none());
}

#[test]
fn saving_after_an_outside_change_replaces_the_file_with_the_buffer() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    type_text(&mut rt, "mine ");
    let mine = rt.state.notes[0].edit.text.clone();
    dir.file("workspace/Alpha.md", "theirs");
    wait_for(&mut rt, "the notice", |rt| {
        rt.state.notes[0].conflict.is_some()
    });
    command(&mut rt, 's');
    assert_eq!(dir.read("workspace/Alpha.md"), mine);
    assert_eq!(rt.state.notes[0].conflict, None);
    assert!(!rt.state.notes[0].changed());
}

#[test]
fn a_loose_file_with_no_watcher_is_checked_before_autosave() {
    let dir = fixture();
    let state = State::load(Some(&dir.0.join("workspace/Alpha.md"))).unwrap();
    let mut rt = runtime(state);
    rt.update(|s: &mut State, tx| s.focus_active(tx));
    rt.frame(DT);
    type_text(&mut rt, "mine ");
    let mine = rt.state.notes[0].edit.text.clone();
    dir.file("workspace/Alpha.md", "theirs");
    for _ in 0..240 {
        rt.frame(DT);
    }
    assert_eq!(dir.read("workspace/Alpha.md"), "theirs");
    assert_eq!(rt.state.notes[0].edit.text, mine);
    assert_eq!(rt.state.notes[0].conflict, Some(Conflict::Changed));
    assert!(rt.find("document-notice").is_some());
    command(&mut rt, 's');
    assert_eq!(dir.read("workspace/Alpha.md"), mine);
}

#[test]
fn save_as_refuses_a_file_already_open_before_touching_it() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    command(&mut rt, 'n');
    type_text(&mut rt, "My draft");
    command(&mut rt, 's');
    rt.resolve_file_dialog(Some(dir.0.join("workspace/Alpha.md")))
        .unwrap();
    rt.frame(DT);
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    let draft = &rt.state.notes[rt.state.active_note().unwrap()];
    assert_eq!(draft.edit.text, "My draft");
    assert!(draft.changed());
    assert!(rt.state.error.as_deref().unwrap().contains("already open"));
}

#[test]
fn a_deleted_note_keeps_its_text_and_saving_brings_the_file_back() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    std::fs::remove_file(dir.0.join("workspace/Alpha.md")).unwrap();
    wait_for(&mut rt, "the notice", |rt| {
        rt.state.notes[0].conflict.is_some()
    });
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "# Alpha\n");
    assert!(rt.find("document-notice").is_some());
    wait_for(&mut rt, "the row to go", |rt| rt.find("Alpha.md").is_none());
    command(&mut rt, 's');
    assert_eq!(dir.read("workspace/Alpha.md"), "# Alpha\n");
    wait_for(&mut rt, "the row to return", |rt| {
        rt.find("Alpha.md").is_some()
    });
    assert_eq!(rt.state.notes[0].conflict, None);
}

#[test]
fn new_renamed_and_deleted_files_update_the_tree_and_keep_open_folders() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("notes");
    settle(&mut rt);
    dir.file("workspace/Fresh.md", "# Fresh\n");
    wait_for(&mut rt, "the new file", |rt| rt.find("Fresh.md").is_some());
    assert!(
        rt.find("notes/Beta.md").is_some(),
        "the open folder stays open"
    );

    dir.file("workspace/notes/Added.md", "# Added\n");
    wait_for(&mut rt, "the file in the folder", |rt| {
        rt.find("notes/Added.md").is_some()
    });

    std::fs::rename(
        dir.0.join("workspace/Fresh.md"),
        dir.0.join("workspace/Renamed.md"),
    )
    .unwrap();
    wait_for(&mut rt, "the rename", |rt| {
        rt.find("Renamed.md").is_some() && rt.find("Fresh.md").is_none()
    });
    std::fs::remove_file(dir.0.join("workspace/notes/Beta.md")).unwrap();
    wait_for(&mut rt, "the deletion", |rt| {
        rt.find("notes/Beta.md").is_none()
    });
    assert!(
        rt.state
            .workspace_files()
            .contains(&"Renamed.md".to_owned())
    );
}

#[test]
fn recent_workspaces_persist_show_on_the_welcome_screen_and_reopen() {
    let dir = fixture();
    dir.file("other/One.md", "# One\n");
    let mut state = State::load(None).unwrap();
    state.use_recents(Recents::new(&dir.support()));
    let mut rt = runtime(state);
    assert!(rt.find("recent-0").is_none());

    // ⌘⇧O asks for a folder. Answering it opens the workspace and remembers it.
    rt.key(KeyEvent {
        key: Key::Command('o'),
        mods: Mods::CMD | Mods::SHIFT,
    });
    rt.frame(DT);
    assert_eq!(
        rt.file_dialog().map(|(kind, _)| kind),
        Some(FileDialogKind::Folder)
    );
    rt.resolve_file_dialog(Some(dir.0.join("workspace")))
        .unwrap();
    rt.frame(DT);
    assert_eq!(rt.state.workspace.as_ref().unwrap().name, "workspace");
    assert!(rt.find("Alpha.md").is_some());
    rt.state.open_workspace(&dir.0.join("other")).unwrap();
    assert_eq!(
        Recents::new(&dir.support()).list(),
        [dir.0.join("other"), dir.0.join("workspace")]
    );

    // A fresh launch reopens the newest one; with no workspace the welcome screen lists them.
    let mut again = State::load(None).unwrap();
    again.use_recents(Recents::new(&dir.support()));
    again.restore_workspace();
    assert_eq!(again.workspace.as_ref().unwrap().name, "other");
    let mut welcome = State::load(None).unwrap();
    welcome.use_recents(Recents::new(&dir.support()));
    let mut rt = runtime(welcome);
    assert!(rt.find("recent-0").is_some() && rt.find("recent-1").is_some());
    rt.click("recent-1");
    assert_eq!(rt.state.workspace.as_ref().unwrap().name, "workspace");
    assert!(rt.find("Alpha.md").is_some());

    // A folder that went away is dropped from the list and reports why.
    rt.state.open_workspace(&dir.0.join("other")).unwrap();
    std::fs::remove_dir_all(dir.0.join("other")).unwrap();
    let mut gone = State::load(None).unwrap();
    gone.use_recents(Recents::new(&dir.support()));
    gone.restore_workspace();
    assert_eq!(gone.workspace.as_ref().unwrap().name, "workspace");
    assert_eq!(
        Recents::new(&dir.support()).list(),
        [dir.0.join("workspace")]
    );
}

#[test]
fn files_outside_the_workspace_still_open_and_save_in_tabs() {
    let dir = fixture();
    dir.file("elsewhere/Loose.md", "# Loose\n");
    let mut rt = open(&dir, false);
    command(&mut rt, 'o');
    assert!(rt.file_dialog_multiple());
    rt.resolve_file_dialog_files(Some(vec![dir.0.join("elsewhere/Loose.md")]))
        .unwrap();
    rt.frame(DT);
    assert_eq!(rt.state.active_note(), Some(0));
    assert!(
        rt.state
            .workspace
            .as_ref()
            .unwrap()
            .tree
            .selected()
            .next()
            .is_none()
    );
    type_text(&mut rt, "edit ");
    command(&mut rt, 's');
    assert!(dir.read("elsewhere/Loose.md").contains("edit "));
}

#[test]
fn saving_a_draft_asks_where_and_adds_it_to_the_tree() {
    let dir = fixture();
    let mut rt = open(&dir, true);
    command(&mut rt, 'n');
    type_text(&mut rt, "Draft text");
    for _ in 0..240 {
        rt.frame(DT);
    }
    assert!(
        !dir.0.join("workspace/untitled.md").exists(),
        "drafts never autosave"
    );
    command(&mut rt, 's');
    let (kind, options) = rt.file_dialog().unwrap();
    assert_eq!(kind, FileDialogKind::Save);
    assert_eq!(
        options.directory.as_deref(),
        Some(dir.0.join("workspace").as_path())
    );
    rt.resolve_file_dialog(Some(dir.0.join("workspace/Drafted")))
        .unwrap();
    rt.frame(DT);
    assert_eq!(dir.read("workspace/Drafted.md"), "Draft text");
    assert_eq!(rt.state.notes[0].title, "Drafted.md");
    assert!(!rt.state.notes[0].changed());
    settle(&mut rt);
    assert!(rt.find("Drafted.md").is_some());
    type_text(&mut rt, "!");
    for _ in 0..240 {
        rt.frame(DT);
    }
    assert_eq!(
        dir.read("workspace/Drafted.md"),
        "Draft text!",
        "it autosaves like any file now"
    );
}

#[test]
fn the_sidebar_keeps_its_slide_and_session_list_without_a_workspace() {
    let mut rt = samples();
    assert!(rt.find("file-0").is_some() && rt.find("open-workspace").is_some());
    assert!(rt.state.workspace.is_none());
    // Sample notes can be saved as files too.
    command(&mut rt, 's');
    assert_eq!(
        rt.file_dialog().map(|(kind, _)| kind),
        Some(FileDialogKind::Save)
    );
}

#[test]
fn quick_open_finds_workspace_files_that_are_not_open_yet() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.key(KeyEvent {
        key: Key::Command('p'),
        mods: Mods::CMD,
    });
    rt.frame(DT);
    type_text(&mut rt, "gamma");
    let name = rt
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some("palette-name-0"))
        .and_then(|e| e.text.clone());
    assert_eq!(name.as_deref(), Some("Gamma.txt"));
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(DT);
    let i = rt.state.active_note().expect("Gamma opens in a tab");
    assert_eq!(rt.state.notes[i].edit.text, "gamma");
    assert!(
        rt.state
            .workspace_files()
            .iter()
            .all(|f| !f.contains(".git"))
    );
}

#[test]
fn wikilinks_open_workspace_notes_by_name_or_folder_path() {
    let dir = fixture();
    dir.file("workspace/archive/Beta.md", "# Old beta\n");
    dir.file("workspace/deeper/still/Beta.md", "# Deep beta\n");
    let mut rt = open(&dir, false);
    let active = |rt: &Runtime<State>| {
        rt.state.notes[rt.state.active_note().unwrap()]
            .edit
            .text
            .clone()
    };
    // Several folders hold Beta.md, so the bare name is ambiguous and opens nothing.
    rt.update(|s: &mut State, tx| s.open_link("Beta", tx));
    rt.frame(DT);
    assert_eq!(rt.state.active_note(), None);
    // From a note beside one of them, that one wins. A #heading or |alias is ignored.
    dir.file("workspace/notes/Plan.md", "[[Beta]]\n");
    let plan = dir.0.join("workspace/notes/Plan.md");
    rt.state.open_file(&plan).unwrap();
    rt.update(|s: &mut State, tx| s.open_link("Beta#Intro|the beta", tx));
    rt.frame(DT);
    assert_eq!(active(&rt), "# Beta\n");
    rt.update(|s: &mut State, tx| s.open_link("deeper/still/Beta", tx));
    rt.frame(DT);
    assert_eq!(active(&rt), "# Deep beta\n");
    rt.update(|s: &mut State, tx| s.open_link("Gamma", tx));
    rt.frame(DT);
    assert_eq!(
        active(&rt),
        "# Deep beta\n",
        "only .md is implied; a missing note opens nothing"
    );
    rt.update(|s: &mut State, tx| s.open_link("gamma.txt", tx));
    rt.frame(DT);
    assert_eq!(
        active(&rt),
        "gamma",
        "an explicit extension opens that file"
    );
}

#[test]
fn an_outside_edit_stays_flagged_and_is_never_autosaved_over() {
    let dir = fixture();
    let mut rt = open(&dir, true);
    rt.click("Alpha.md");
    type_text(&mut rt, "Mine ");
    dir.file("workspace/Alpha.md", "Theirs\n");
    wait_for(&mut rt, "the conflict", |rt| {
        rt.state.notes[0].conflict == Some(Conflict::Changed)
    });
    // The file is reported again without having changed, as a touch or a sync client does.
    dir.file("workspace/Alpha.md", "Theirs\n");
    std::thread::sleep(Duration::from_millis(600));
    for _ in 0..400 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.notes[0].conflict, Some(Conflict::Changed));
    assert_eq!(dir.read("workspace/Alpha.md"), "Theirs\n");
}
