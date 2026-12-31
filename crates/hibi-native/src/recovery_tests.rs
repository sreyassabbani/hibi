//! Crash recovery, driven through `Runtime`. A crash is a run that ends without quitting.

use std::path::{Path, PathBuf};

use rune::{Env, Ime, Runtime};

use crate::app;
use crate::session::{Origin, State};

const DT: f64 = 1.0 / 60.0;

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        let dir = Self(tempfile::tempdir().unwrap());
        std::fs::create_dir_all(dir.path("notes")).unwrap();
        std::fs::write(dir.path("notes/Alpha.md"), "# Alpha\n").unwrap();
        dir
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().canonicalize().unwrap().join(rel)
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap()
    }

    fn copies(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.path("recovery")).map_or_else(
            |_| Vec::new(),
            |dir| {
                dir.map(|e| e.unwrap().path())
                    .filter(|p| p.extension().is_some_and(|x| x == "recovery"))
                    .collect()
            },
        )
    }
}

fn start(dir: &Dir, change: impl FnOnce(&mut State)) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    change(&mut state);
    state.use_recovery(dir.path("recovery"));
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

fn open(rt: &mut Runtime<State>, path: &Path) {
    let path = path.to_owned();
    rt.update(move |s, tx| {
        s.open_file(&path).unwrap();
        s.focus_active(tx);
    });
    settle(rt);
}

fn settle(rt: &mut Runtime<State>) {
    rt.settle_all();
    rt.frame(DT);
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    rt.ime(Ime::Commit(text.into()));
    rt.frame(DT);
}

/// Lets the next copies become due and reach the disk.
fn keep(rt: &mut Runtime<State>) {
    rt.frame(2.0);
    rt.frame(DT);
    rt.state.recovery.writer.flush();
}

fn click(rt: &mut Runtime<State>, key: &str) {
    rt.click(key);
    settle(rt);
}

/// Types into Alpha without saving, then ends the run as a crash does.
fn crash(dir: &Dir, typed: &str) -> String {
    let mut rt = start(dir, |s| s.ui.prefs.autosave.enabled = false);
    open(&mut rt, &dir.path("notes/Alpha.md"));
    type_text(&mut rt, typed);
    let text = rt.state.notes[0].edit.text.clone();
    keep(&mut rt);
    assert_eq!(dir.copies().len(), 1);
    assert_eq!(dir.read("notes/Alpha.md"), "# Alpha\n");
    text
}

#[test]
fn an_ended_run_lets_go_of_its_copies_while_a_program_it_started_still_holds_the_lock_file() {
    let dir = Dir::new();
    let mut rt = start(&dir, |s| s.ui.prefs.autosave.enabled = false);
    open(&mut rt, &dir.path("notes/Alpha.md"));
    type_text(&mut rt, "Unsaved. ");
    keep(&mut rt);
    // A program being started holds every open file for a moment, as this second handle does.
    let held = rt.state.recovery.lock.as_ref().unwrap().0.try_clone();
    drop(rt);

    let rt = start(&dir, |_| {});
    assert!(rt.state.recovery.offering());
    drop(held);
}

#[test]
fn unsaved_text_comes_back_over_an_unchanged_file_and_waits_for_an_edit_to_autosave() {
    let dir = Dir::new();
    let typed = crash(&dir, "Not yet saved. ");
    let mut rt = start(&dir, |s| s.ui.prefs.autosave.enabled = true);
    assert!(rt.state.recovery.offering() && rt.state.modal());
    let shown: String = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(shown.contains("Get back unsaved text?"), "{shown}");
    assert!(shown.contains("Opens the note with this text as unsaved changes."));
    click(&mut rt, "recovery-restore-0");
    assert!(!rt.state.recovery.offering());
    assert_eq!(rt.state.notes[0].edit.text, typed);
    assert!(rt.state.notes[0].changed());
    rt.frame(60.0);
    rt.frame(DT);
    assert_eq!(dir.read("notes/Alpha.md"), "# Alpha\n", "autosave waits");
    rt.state.recovery.writer.flush();
    assert_eq!(dir.copies().len(), 1, "the restored note has its own copy");
    type_text(&mut rt, "Now edited. ");
    rt.frame(60.0);
    rt.frame(DT);
    rt.frame(DT);
    assert!(dir.read("notes/Alpha.md").contains("Now edited."));
    rt.state.recovery.writer.flush();
    assert!(dir.copies().is_empty(), "a saved note keeps no copy");
}

#[test]
fn a_file_that_changed_since_is_never_overwritten() {
    let dir = Dir::new();
    let typed = crash(&dir, "Mine. ");
    std::fs::write(dir.path("notes/Alpha.md"), "Theirs.\n").unwrap();
    let mut rt = start(&dir, |s| s.ui.prefs.autosave.enabled = true);
    click(&mut rt, "recovery-restore-0");
    let note = rt.state.notes.last().unwrap();
    assert_eq!(note.title, "Alpha (recovered).md");
    assert!(matches!(note.origin, Origin::Draft));
    assert_eq!(note.edit.text, typed);
    rt.frame(60.0);
    rt.frame(DT);
    assert_eq!(dir.read("notes/Alpha.md"), "Theirs.\n");
}

#[test]
fn a_missing_file_and_a_draft_open_as_new_notes_and_discard_removes_a_copy() {
    let dir = Dir::new();
    crash(&dir, "Gone. ");
    std::fs::remove_file(dir.path("notes/Alpha.md")).unwrap();
    let mut rt = start(&dir, |_| {});
    rt.update(|s, tx| s.new_note(tx));
    // The prompt is modal, so the draft is made behind it.
    type_text(&mut rt, "A draft.");
    rt.update(|s, tx| {
        s.recovery.changed(tx);
        s.notes[0].edit.insert("A draft.");
        s.edited(0, tx);
    });
    keep(&mut rt);
    drop(rt);
    assert_eq!(dir.copies().len(), 2);

    let mut rt = start(&dir, |_| {});
    let standing: Vec<_> = rt
        .state
        .recovery
        .waiting
        .iter()
        .map(|w| (w.name.clone(), w.standing))
        .collect();
    use super::Standing::{Missing, Untitled};
    assert_eq!(
        standing,
        [
            ("untitled.md".to_owned(), Untitled),
            ("Alpha.md".to_owned(), Missing)
        ]
    );
    click(&mut rt, "recovery-discard-0");
    assert!(rt.state.recovery.offering());
    click(&mut rt, "recovery-restore-0");
    assert_eq!(rt.state.notes[0].title, "Alpha (recovered).md");
    assert!(!dir.path("notes/Alpha.md").exists());
    rt.state.recovery.writer.flush();
    assert_eq!(dir.copies().len(), 1);
}

#[test]
fn decide_later_asks_again_and_a_running_window_keeps_its_own_copies() {
    let dir = Dir::new();
    let mut first = start(&dir, |s| s.ui.prefs.autosave.enabled = false);
    open(&mut first, &dir.path("notes/Alpha.md"));
    type_text(&mut first, "Still open. ");
    keep(&mut first);
    assert_eq!(dir.copies().len(), 1);
    let second = start(&dir, |_| {});
    assert!(!second.state.recovery.offering(), "the first run holds it");
    drop(second);
    drop(first);
    let mut rt = start(&dir, |_| {});
    click(&mut rt, "recovery-later");
    assert!(!rt.state.recovery.offering());
    drop(rt);
    assert!(start(&dir, |_| {}).state.recovery.offering());
}

#[test]
fn saving_quitting_and_turning_recovery_off_leave_no_copies() {
    let dir = Dir::new();
    let mut rt = start(&dir, |s| s.ui.prefs.autosave.enabled = false);
    open(&mut rt, &dir.path("notes/Alpha.md"));
    type_text(&mut rt, "Saved. ");
    keep(&mut rt);
    rt.update(|s, tx| s.save_active(tx));
    rt.frame(DT);
    rt.state.recovery.writer.flush();
    assert!(dir.copies().is_empty());

    type_text(&mut rt, "Thrown away. ");
    keep(&mut rt);
    assert_eq!(dir.copies().len(), 1);
    rt.request_close();
    settle(&mut rt);
    click(&mut rt, "discard-quit");
    assert!(dir.copies().is_empty());
    drop(rt);

    let mut rt = start(&dir, |s| s.ui.prefs.recovery.keep = false);
    open(&mut rt, &dir.path("notes/Alpha.md"));
    type_text(&mut rt, "Unkept. ");
    keep(&mut rt);
    assert!(dir.copies().is_empty());
}

#[test]
fn a_damaged_copy_is_left_alone_and_nothing_else_is_blocked() {
    let dir = Dir::new();
    crash(&dir, "Cut off. ");
    let copy = dir.copies().remove(0);
    let bytes = std::fs::read(&copy).unwrap();
    std::fs::write(&copy, &bytes[..bytes.len() - 3]).unwrap();
    let junk = dir.path("recovery/1-1-1.0.recovery");
    std::fs::write(&junk, [0xff; 40]).unwrap();
    std::fs::write(dir.path("recovery/.x.recovery.1-1.tmp"), "left over").unwrap();
    let mut rt = start(&dir, |_| {});
    assert!(!rt.state.recovery.offering());
    assert!(copy.exists() && junk.exists());
    assert!(!dir.path("recovery/.x.recovery.1-1.tmp").exists());
    open(&mut rt, &dir.path("notes/Alpha.md"));
    assert_eq!(rt.state.notes[0].edit.text, "# Alpha\n");
}

#[test]
fn a_copy_whose_text_reached_the_note_is_not_offered() {
    let dir = Dir::new();
    let typed = crash(&dir, "Reached the disk. ");
    std::fs::write(dir.path("notes/Alpha.md"), typed).unwrap();
    let rt = start(&dir, |_| {});
    assert!(!rt.state.recovery.offering());
    assert!(dir.copies().is_empty());
}

#[test]
fn unclaimed_copies_expire_and_settings_ask_before_deleting_them() {
    let dir = Dir::new();
    crash(&dir, "Waiting. ");
    let mut rt = start(&dir, |_| {});
    click(&mut rt, "recovery-later");
    rt.update(|s, tx| {
        s.ui.open = true;
        s.ui.section = crate::settings::Section::Editor;
        s.focus_active(tx);
        s.ui.open = true;
    });
    settle(&mut rt);
    let next = super::Settings {
        keep: false,
        ..Default::default()
    };
    assert_eq!(rt.state.recovery.going_with(next, 0), [0]);
    rt.update(|s, _| s.recovery.confirm = Some(next));
    settle(&mut rt);
    click(&mut rt, "cancel-delete-copies");
    assert_eq!(dir.copies().len(), 1);
    rt.update(|s, _| s.recovery.confirm = Some(next));
    settle(&mut rt);
    click(&mut rt, "confirm-delete-copies");
    assert!(dir.copies().is_empty());
    assert!(!rt.state.ui.prefs.recovery.keep);
    drop(rt);

    // Thirty days after the first offer, a copy goes.
    crash(&dir, "Forgotten. ");
    drop(start(&dir, |_| {}));
    assert_eq!(dir.copies().len(), 1);
    let rt = start(&dir, |s| s.history.skew = 31 * 24 * 60 * 60 * 1000);
    assert!(!rt.state.recovery.offering());
    assert!(dir.copies().is_empty());
}

#[test]
fn the_size_limit_drops_the_oldest_unclaimed_copies_first() {
    let mut journal = super::Journal::default();
    let copy = |time, bytes| super::Waiting {
        file: PathBuf::new(),
        path: None,
        name: String::new(),
        saved_hash: String::new(),
        text_hash: String::new(),
        standing: super::Standing::Untitled,
        time,
        bytes,
        preview: String::new(),
        offered: None,
    };
    // Newest first, as they are listed.
    journal.waiting = vec![copy(3, 60 << 20), copy(2, 60 << 20), copy(1, 60 << 20)];
    let limit = |megabytes| super::Settings {
        megabytes,
        ..Default::default()
    };
    assert_eq!(journal.going_with(limit(128), 0), [2]);
    assert!(journal.going_with(limit(256), 0).is_empty());
}

#[test]
fn unsaved_text_opens_at_launch_without_asking_when_chosen() {
    let dir = Dir::new();
    let typed = crash(&dir, "At launch. ");
    let rt = start(&dir, |s| s.ui.prefs.recovery.open_at_launch = true);
    assert!(!rt.state.recovery.offering());
    assert_eq!(rt.state.notes[0].edit.text, typed);
    assert!(rt.state.notes[0].changed() && rt.state.notes[0].save_failed);
    assert_eq!(dir.read("notes/Alpha.md"), "# Alpha\n");
}

#[test]
fn typing_on_after_an_outside_change_still_never_overwrites_it() {
    let dir = Dir::new();
    let mut rt = start(&dir, |s| s.ui.prefs.autosave.enabled = true);
    open(&mut rt, &dir.path("notes/Alpha.md"));
    type_text(&mut rt, "Mine. ");
    std::fs::write(dir.path("notes/Alpha.md"), "Theirs.\n").unwrap();
    // The save finds the file changed and keeps the buffer, then typing goes on.
    rt.update(|s, tx| s.save_active(tx));
    rt.update(|s, tx| {
        assert!(s.notes[0].conflict.is_some() || s.notes[0].changed());
        s.notes[0].edit.insert("More. ");
        s.edited(0, tx);
    });
    keep(&mut rt);
    drop(rt);

    let mut rt = start(&dir, |s| s.ui.prefs.autosave.enabled = true);
    click(&mut rt, "recovery-restore-0");
    assert_eq!(rt.state.notes.last().unwrap().title, "Alpha (recovered).md");
    type_text(&mut rt, "x");
    rt.frame(60.0);
    rt.frame(DT);
    assert_eq!(dir.read("notes/Alpha.md"), "Theirs.\n");
}

/// Frames come only when the app asked to be woken, as in a window nobody is touching. Every
/// part of the app polls in each frame, so one dropping another's wake shows here.
#[test]
fn a_copy_is_written_while_the_window_is_left_alone() {
    let dir = Dir::new();
    let mut rt = start(&dir, |s| s.ui.prefs.autosave.enabled = false);
    open(&mut rt, &dir.path("notes/Alpha.md"));
    type_text(&mut rt, "typed and left ");
    let mut left = 60.0;
    while let Some(wait) = rt.wake_deadline().map(|at| (at - rt.clock()).max(DT))
        && wait <= left
    {
        rt.frame(wait);
        left -= wait;
    }
    rt.state.recovery.writer.flush();
    assert_eq!(dir.copies().len(), 1, "no copy of what was typed");
}
