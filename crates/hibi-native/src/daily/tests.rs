//! Daily notes driven through `Runtime`: the `@` menu, Open today's note and the settings.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use hibi_workspace::daily::{Layout, Zoned};
use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};

use crate::app;
use crate::session::State;
use crate::settings::Section;

const DT: f64 = 1.0 / 60.0;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "hibi-daily-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn file(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn note_of(when: &Zoned) -> String {
    Layout::default().path(when.date())
}

fn open(dir: &Dir, notes: bool, log: bool, autosave: bool) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.ui.prefs.autosave.enabled = autosave;
    state.open_workspace(&dir.0).unwrap();
    state.ui.prefs.edit_workspace(&dir.0, |w| {
        w.daily_notes = notes;
        w.daily_log = log;
    });
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

fn show(rt: &mut Runtime<State>, rel: &str) {
    rt.update(|s: &mut State, tx| s.open_workspace_file(rel, tx));
    rt.frame(DT);
    rt.frame(DT);
}

fn typed(rt: &mut Runtime<State>, text: &str) {
    rt.ime(Ime::Commit(text.into()));
    rt.frame(DT);
    rt.frame(DT);
}

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(DT);
    rt.frame(DT);
}

fn command(rt: &mut Runtime<State>, key: char) {
    press(rt, Key::Command(key), Mods::CMD);
}

fn text(rt: &Runtime<State>) -> &str {
    let i = rt.state.active_note().unwrap();
    &rt.state.notes[i].edit.text
}

fn vault() -> Dir {
    let dir = Dir::new();
    dir.file("Note.md", "");
    dir.file("2026/12/19.md", "Saturday\n");
    dir
}

/// A workspace with daily notes, showing an empty note on Sunday 2026-12-20.
fn writing(dir: &Dir) -> Runtime<State> {
    let mut rt = open(dir, true, false, false);
    rt.state.daily.clock = "2026-12-20T10:00[UTC]".parse().ok();
    show(&mut rt, "Note.md");
    rt
}

fn clear(rt: &mut Runtime<State>) {
    command(rt, 'a');
    press(rt, Key::Backspace, Mods::NONE);
    assert_eq!(text(rt), "");
}

#[test]
fn at_suggests_days_and_links_their_notes_as_one_undo_step() {
    let dir = vault();
    let mut rt = writing(&dir);
    typed(&mut rt, "Call @");
    assert!(rt.find("daily-menu").is_some());
    for row in ["daily-today", "daily-yesterday", "daily-tomorrow"] {
        assert!(rt.find(row).is_some(), "{row}");
    }
    let today = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("daily-today"))
        .unwrap();
    assert_eq!(today.label.as_deref(), Some("Today 26.12.20"));

    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(text(&rt), "Call [[2026/12/20|26.12.20]]");
    assert!(rt.find("daily-menu").is_none());
    command(&mut rt, 'z');
    assert_eq!(text(&rt), "Call @");
    command(&mut rt, 'z');
    assert_eq!(text(&rt), "");

    // The arrows choose, Tab accepts, and a pointer works too.
    typed(&mut rt, "@");
    press(&mut rt, Key::Down, Mods::NONE);
    press(&mut rt, Key::Down, Mods::NONE);
    press(&mut rt, Key::Up, Mods::NONE);
    press(&mut rt, Key::Tab, Mods::NONE);
    assert_eq!(text(&rt), "[[2026/12/19|26.12.19]]");
    typed(&mut rt, " (@fri");
    assert!(rt.find("daily-friday").is_some());
    rt.click("daily-friday");
    rt.frame(DT);
    assert!(text(&rt).ends_with(" ([[2026/12/18|26.12.18]]"));
    typed(&mut rt, " \"@12.24");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(text(&rt).ends_with(" \"[[2026/12/24|26.12.24]]"));
    typed(&mut rt, "\n@2025.1.2");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(text(&rt).ends_with("\n[[2025/01/02|25.01.02]]"));
}

#[test]
fn addresses_code_math_front_matter_and_old_text_open_no_menu() {
    let dir = vault();
    let mut rt = writing(&dir);
    for quiet in [
        "name@t",
        "é@",
        "`@",
        "```\n@",
        "$$\n@\n$$",
        "---\ntitle: @",
        "[[@",
        "@gmail",
        "@ ",
        "@today ",
    ] {
        clear(&mut rt);
        typed(&mut rt, quiet);
        // Code, math and front matter need their ends for the parser to know them.
        match quiet {
            "`@" => {
                clear(&mut rt);
                typed(&mut rt, "``");
                press(&mut rt, Key::Left, Mods::NONE);
                typed(&mut rt, "@");
            }
            "---\ntitle: @" => {
                clear(&mut rt);
                typed(&mut rt, "---\ntitle: x \n---\n");
                rt.state.notes[0].edit.set_caret("---\ntitle: x ".len());
                rt.frame(DT);
                typed(&mut rt, "@");
            }
            _ => {}
        }
        assert!(
            rt.find("daily-menu").is_none(),
            "{quiet:?}: {:?}",
            text(&rt)
        );
    }

    // Escape closes it until something changes.
    clear(&mut rt);
    typed(&mut rt, "@to");
    assert!(rt.find("daily-menu").is_some());
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.find("daily-menu").is_none());
    typed(&mut rt, "d");
    assert!(rt.find("daily-menu").is_some());

    // Passing an old `@` with the arrows leaves the arrows to the text.
    clear(&mut rt);
    typed(&mut rt, "one\nsee @today\nthree");
    rt.state.notes[0].edit.set_caret("one\nsee @toda".len());
    rt.frame(DT);
    press(&mut rt, Key::Right, Mods::NONE);
    assert!(rt.find("daily-menu").is_none());
    press(&mut rt, Key::Down, Mods::NONE);
    assert!(rt.state.notes[0].edit.focus > "one\nsee @today\n".len());
}

#[test]
fn the_menu_works_in_source_view_escapes_table_pipes_and_follows_the_layout() {
    let dir = Dir::new();
    dir.file("Note.md", "");
    dir.file("Journal/2026/12/19.md", "");
    let mut rt = writing(&dir);
    rt.click("source-toggle");
    rt.frame(DT);
    rt.click("note-editor");
    rt.frame(DT);
    typed(&mut rt, "@tom");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(text(&rt), "[[Journal/2026/12/21|26.12.21]]");
    clear(&mut rt);
    typed(&mut rt, "| a |\n| --- |\n| @yes");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(
        text(&rt).ends_with("| [[Journal/2026/12/19\\|26.12.19]]"),
        "{:?}",
        text(&rt)
    );
}

#[test]
fn without_daily_notes_there_is_no_menu_and_no_command() {
    let dir = vault();
    let mut rt = open(&dir, false, true, false);
    show(&mut rt, "Note.md");
    typed(&mut rt, "@");
    assert!(rt.find("daily-menu").is_none());
    command(&mut rt, 'k');
    typed(&mut rt, "today");
    assert!(
        !rt.state
            .palette
            .rows()
            .any(|(label, _)| label.contains("today"))
    );
    press(&mut rt, Key::Escape, Mods::NONE);
    rt.update(|s: &mut State, tx| crate::daily::open_today(s, tx));
    rt.frame(DT);
    assert!(!dir.0.join(note_of(&Zoned::now())).exists());
}

#[test]
fn open_todays_note_creates_it_empty_and_keeps_an_existing_one() {
    let dir = vault();
    let mut rt = open(&dir, true, false, false);
    let today = note_of(&Zoned::now());
    command(&mut rt, 'k');
    typed(&mut rt, "today");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(dir.read(&today), "");
    assert!(dir.0.join(&today).exists());
    assert_eq!(rt.state.active_relative().as_deref(), Some(today.as_str()));
    typed(&mut rt, "kept");
    command(&mut rt, 'w');
    rt.update(|s: &mut State, tx| crate::daily::open_today(s, tx));
    rt.frame(DT);
    assert_eq!(text(&rt), "kept");
    assert_eq!(rt.state.notes.len(), 1);
}

#[test]
fn the_switches_save_and_the_log_waits_for_daily_notes() {
    let dir = vault();
    let mut rt = open(&dir, false, false, false);
    let root = dir.0.clone();
    rt.update(|s: &mut State, tx| crate::settings::open_workspace(s, root.clone(), tx));
    rt.frame(DT);
    assert_eq!(rt.state.ui.section, Section::Workspace);
    let prefs = |rt: &Runtime<State>| rt.state.ui.prefs.workspace_prefs(&dir.0);
    rt.click("ws-daily-log");
    rt.frame(DT);
    assert!(!prefs(&rt).daily_log);
    rt.click("ws-daily-notes");
    rt.frame(DT);
    assert!(prefs(&rt).daily_notes);
    rt.click("ws-daily-log");
    rt.frame(DT);
    assert!(prefs(&rt).daily_log);
}
