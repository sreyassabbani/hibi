//! Daily notes driven through `Runtime`: the `@` menu, Open today's note, the settings and the
//! daily log over temporary folders and Git repositories.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hibi_workspace::daily::{Layout, Span, Zoned, label};
use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};

use crate::app;
use crate::session::{Origin, State};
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

    fn git(&self, when: &Zoned, args: &[&str]) {
        let date = format!("@{} +0000", when.timestamp().as_second());
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
            .args(args)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn commit(&self, when: &Zoned) {
        self.git(when, &["add", "-A"]);
        self.git(when, &["commit", "-qm", "x", "--allow-empty"]);
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn days(offset: i64) -> Zoned {
    Zoned::now().checked_add(Span::new().days(offset)).unwrap()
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

/// Lets the app's clock and the folder's watcher run.
fn wait(rt: &mut Runtime<State>, what: &str, done: impl Fn(&Runtime<State>) -> bool) {
    for _ in 0..400 {
        if done(rt) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
        rt.frame(0.25);
    }
    panic!("timed out waiting for {what}");
}

/// Lets any run that a change would start finish.
fn rest(rt: &mut Runtime<State>) {
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(20));
        rt.frame(0.25);
    }
    wait(rt, "the log to finish", |rt| !rt.state.daily.busy());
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
    assert_eq!(today.label.as_deref(), Some("Today 2026.12.20"));

    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(text(&rt), "Call @2026.12.20");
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
    assert_eq!(text(&rt), "@2026.12.19");
    typed(&mut rt, " (@fri");
    assert!(rt.find("daily-friday").is_some());
    rt.click("daily-friday");
    rt.frame(DT);
    assert!(text(&rt).ends_with(" (@2026.12.18"));
    typed(&mut rt, " \"@12.24");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(text(&rt).ends_with(" \"@2026.12.24"));
    typed(&mut rt, "\n@2025.1.2");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(text(&rt).ends_with("\n@2025.01.02"));
    // A date typed in full is done, so Enter ends the line.
    clear(&mut rt);
    typed(&mut rt, "@2026.12.1");
    assert!(rt.find("daily-menu").is_some());
    typed(&mut rt, "9");
    assert!(rt.find("daily-menu").is_none());
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(text(&rt), "@2026.12.19\n");
}

/// Presses the text at byte `at` with ⌘ held.
fn follow(rt: &mut Runtime<State>, at: usize) {
    let line = rt.text_line("note-editor", at).unwrap().rect;
    let y = line[1] + line[3] / 2.0;
    let x = (line[0] as usize..(line[0] + line[2]) as usize)
        .map(|x| x as f32)
        .find(|&x| rt.text_offset_at("note-editor", x, y) == Some(at))
        .expect("the text is on its line");
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::CMD));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::NONE));
    rt.frame(DT);
    rt.frame(DT);
}

#[test]
fn a_date_is_a_link_to_its_note() {
    let dir = vault();
    let note = "See @2026.12.19 and @2026.12.24, not `@2026.12.18`.";
    dir.file("Note.md", note);
    let shown = |rt: &Runtime<State>| {
        let i = rt.state.active_note().unwrap();
        rt.state.notes[i].title.clone()
    };
    let mut rt = writing(&dir);
    follow(&mut rt, note.find("12.18").unwrap());
    assert_eq!(shown(&rt), "Note.md", "code is only text");
    follow(&mut rt, note.find("12.19").unwrap());
    assert_eq!((shown(&rt).as_str(), text(&rt)), ("19.md", "Saturday\n"));

    // The note that mentions the day is its backlink.
    rt.click("view-backlinks");
    wait(&mut rt, "the backlink", |rt| {
        rt.find("backlink-Note.md").is_some()
    });
    rt.click("backlink-Note.md");
    rt.frame(DT);

    // ⇧↵ follows the link at the caret, and a day without a note gets one.
    let i = rt.state.active_note().unwrap();
    rt.state.notes[i]
        .edit
        .set_caret(note.find("12.24").unwrap());
    rt.frame(DT);
    press(&mut rt, Key::Enter, Mods::SHIFT);
    assert_eq!(shown(&rt), "24.md");
    assert!(dir.0.join("2026/12/24.md").is_file());
    assert_eq!(dir.read("Note.md"), note);

    // Without daily notes it is only text.
    let mut rt = open(&dir, false, false, false);
    show(&mut rt, "Note.md");
    follow(&mut rt, note.find("12.19").unwrap());
    assert_eq!(shown(&rt), "Note.md");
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
fn the_menu_works_in_source_view_and_tables_and_links_follow_the_layout() {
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
    assert_eq!(text(&rt), "@2026.12.21");
    clear(&mut rt);
    typed(&mut rt, "| a |\n| --- |\n| @yes");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(text(&rt).ends_with("| @2026.12.19"), "{:?}", text(&rt));
    let end = text(&rt).len();
    follow(&mut rt, end - 4);
    let opened = &rt.state.notes[rt.state.active_note().unwrap()].origin;
    assert!(matches!(opened, Origin::File(path) if path.ends_with("Journal/2026/12/19.md")));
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
    // The log needs daily notes too.
    rest(&mut rt);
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
fn cmd_d_and_new_tab_open_todays_note_when_daily_notes_are_on() {
    let today = note_of(&Zoned::now());
    let dir = vault();

    // Off: no new-tab option and ⌘D does nothing.
    let mut rt = open(&dir, false, false, false);
    assert!(rt.find("welcome").is_some());
    assert!(rt.find("welcome-daily").is_none());
    command(&mut rt, 'd');
    assert!(!dir.0.join(&today).exists());
    assert_eq!(rt.state.active_relative(), None);
    assert!(rt.find("welcome").is_some());

    // On: ⌘D is the default shortcut and the new tab offers it.
    let mut rt = open(&dir, true, false, false);
    let idx = crate::commands::all()
        .iter()
        .position(|c| c.id == "open-today")
        .unwrap();
    assert_eq!(rt.state.ui.keymap.keycaps(idx), ["⌘", "D"]);
    assert!(rt.find("welcome").is_some());
    let row = rt
        .elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some("welcome-daily"))
        .expect("welcome-daily button");
    assert_eq!(row.label.as_deref(), Some("Open today’s daily note"));

    rt.click("welcome-daily");
    rt.frame(DT);
    assert!(dir.0.join(&today).exists());
    assert_eq!(rt.state.active_relative().as_deref(), Some(today.as_str()));
    typed(&mut rt, "from click");

    // Closing back to the empty view and pressing ⌘D reopens it.
    command(&mut rt, 'w');
    assert!(rt.find("welcome-daily").is_some());
    command(&mut rt, 'd');
    assert_eq!(rt.state.active_relative().as_deref(), Some(today.as_str()));
    assert_eq!(text(&rt), "from click");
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
    let log = |rt: &Runtime<State>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("ws-daily-log"))
            .expect("the switch")
    };
    // Closed up under Daily notes, out of reach.
    assert!(log(&rt).inert);
    rt.click("ws-daily-notes");
    rt.frame(DT);
    assert!(prefs(&rt).daily_notes);
    rt.settle_all();
    rt.frame(DT);
    rt.click("ws-daily-log");
    rt.frame(DT);
    assert!(prefs(&rt).daily_log);
    // Turning it on reads the folder.
    let today = note_of(&Zoned::now());
    wait(&mut rt, "the log", |_| {
        dir.read(&today).contains("[[Note]]")
    });
}

#[test]
fn its_shortcut_can_be_recorded_only_where_daily_notes_are_on() {
    let dir = vault();
    let mut rt = open(&dir, false, false, false);
    let hotkeys = |rt: &mut Runtime<State>| {
        rt.click("settings-hotkeys");
        rt.frame(DT);
        rt.click("hotkey-filter");
        typed(rt, "daily");
    };
    command(&mut rt, ',');
    hotkeys(&mut rt);
    let disabled = |rt: &Runtime<State>| {
        let elements = rt.elements();
        let el = elements
            .iter()
            .find(|el| el.key.as_deref() == Some("hotkey-open-today"));
        el.expect("its row").disabled
    };
    assert!(disabled(&rt));
    rt.click("hotkey-open-today");
    rt.frame(DT);
    assert!(!rt.state.ui.recording());

    // Its row leads to the switch, which enables it.
    rt.click("hotkey-turn-on-daily");
    rt.frame(DT);
    rt.settle_all();
    assert_eq!(rt.state.ui.section, Section::Workspace);
    rt.click("ws-daily-notes");
    rt.frame(DT);
    assert!(crate::daily::enabled(&rt.state));
    rt.state.ui.hotkey_filter = Default::default();
    hotkeys(&mut rt);
    assert!(!disabled(&rt));
    assert!(rt.find("hotkey-turn-on-daily").is_none());
    rt.click("hotkey-open-today");
    rt.frame(DT);
    assert!(rt.state.ui.recording());
}

const EMPTY: &str = "%% LIST CREATED %%\n%% END %%\n%% LIST MODIFIED %%\n%% END %%\n%% LIST DELETED %%\n%% END %%\n";

fn lists(created: &[&str], modified: &[&str], deleted: &[&str]) -> String {
    let block = |name: &str, entries: &[&str]| {
        let rows: String = entries.iter().map(|e| format!("- [[{e}]]\n")).collect();
        format!("%% LIST {name} %%\n{rows}%% END %%\n")
    };
    block("CREATED", created) + &block("MODIFIED", modified) + &block("DELETED", deleted)
}

fn repository() -> Dir {
    let dir = Dir::new();
    dir.git(&days(-3), &["init", "-q"]);
    for (path, text) in [
        ("Plan.md", "plan\n"),
        ("Old name.md", "old\n"),
        ("Gone.md", "gone\n"),
        ("School/Array.md", "a\n"),
        ("Array.md", "a\n"),
    ] {
        dir.file(path, text);
    }
    dir.commit(&days(-2));
    dir
}

#[test]
fn the_log_follows_git_and_the_folder_while_hibi_runs() {
    let dir = repository();
    let today = note_of(&Zoned::now());
    // Before Hibi opened: one change committed today, one not committed.
    dir.file("Café notes.md", "x\n");
    dir.commit(&Zoned::now());
    dir.file("School/Array.md", "b\n");
    let mut rt = open(&dir, true, true, true);
    wait(&mut rt, "the first log", |_| !dir.read(&today).is_empty());
    assert_eq!(
        dir.read(&today),
        lists(&["Café notes"], &["School/Array"], &[])
    );
    assert!(
        rt.state.listed_files().contains(&today),
        "the tree shows the new note"
    );
    assert!(rt.state.notes.is_empty(), "nothing was opened");

    // Another app renames, deletes and writes.
    std::fs::rename(dir.0.join("Old name.md"), dir.0.join("new name.md")).unwrap();
    std::fs::remove_file(dir.0.join("Gone.md")).unwrap();
    dir.file("Plan.md", "changed\n");
    let expected = lists(
        &["Café notes", "new name"],
        &["Plan", "School/Array"],
        &["Gone", "Old name"],
    );
    wait(&mut rt, "the changes", |_| dir.read(&today) == expected);
    rest(&mut rt);
    let written = std::fs::metadata(dir.0.join(&today))
        .unwrap()
        .modified()
        .unwrap();
    rest(&mut rt);
    assert_eq!(dir.read(&today), expected);
    assert_eq!(
        std::fs::metadata(dir.0.join(&today))
            .unwrap()
            .modified()
            .unwrap(),
        written,
        "writing the log doesn't set it off again"
    );
}

#[test]
fn an_open_note_takes_the_log_into_its_buffer_without_disturbing_typing() {
    let dir = repository();
    let today = note_of(&Zoned::now());
    dir.file(&today, "# Sunday\n\n");
    let mut rt = open(&dir, true, true, false);
    show(&mut rt, &today);
    let end = text(&rt).len();
    rt.state.notes[0].edit.set_caret(end);
    rt.frame(DT);
    typed(&mut rt, "unsaved words");
    let caret = rt.state.notes[0].edit.focus;
    let on_disk = dir.read(&today);

    dir.file("Plan.md", "changed\n");
    let expected = format!(
        "# Sunday\n\nunsaved words\n\n{}",
        lists(&[], &["Plan"], &[])
    );
    wait(&mut rt, "the log in the buffer", |rt| text(rt) == expected);
    assert_eq!(rt.state.notes[0].edit.focus, caret);
    assert_eq!(rt.state.notes[0].edit.anchor, caret);
    assert_eq!(
        dir.read(&today),
        on_disk,
        "autosave is off, the buffer waits"
    );
    // One undo takes back the typing, and the log with it isn't put back over the undo.
    command(&mut rt, 'z');
    assert_eq!(text(&rt), "# Sunday\n\n");
    rest(&mut rt);
    assert_eq!(text(&rt), "# Sunday\n\n");
    press(&mut rt, Key::Command('z'), Mods::CMD | Mods::SHIFT);
    assert_eq!(text(&rt), expected);
}

#[test]
fn the_log_arriving_leaves_an_open_at_menu_open() {
    let dir = repository();
    let today = note_of(&Zoned::now());
    dir.file(&today, "");
    let mut rt = open(&dir, true, true, false);
    show(&mut rt, &today);
    typed(&mut rt, "see @");
    assert!(rt.find("daily-menu").is_some());
    dir.file("Plan.md", "changed\n");
    wait(&mut rt, "the log", |rt| text(rt).contains("[[Plan]]"));
    rt.frame(DT);
    assert!(rt.find("daily-menu").is_some());
}

#[test]
fn with_autosave_off_an_untouched_open_note_is_not_left_unsaved() {
    let dir = repository();
    let today = note_of(&Zoned::now());
    dir.file(&today, "start\n");
    let mut rt = open(&dir, true, true, false);
    show(&mut rt, &today);
    dir.file("Plan.md", "changed\n");
    let expected = format!("start\n\n{}", lists(&[], &["Plan"], &[]));
    wait(&mut rt, "the log", |_| dir.read(&today) == expected);
    assert_eq!(text(&rt), expected);
    assert!(!rt.state.notes[0].changed());
}

#[test]
fn a_long_open_note_keeps_its_scroll_when_the_log_arrives() {
    let dir = repository();
    let today = note_of(&Zoned::now());
    let long: String = (0..150).map(|i| format!("line {i}\n\n")).collect();
    dir.file(&today, &long);
    let mut rt = open(&dir, true, true, false);
    show(&mut rt, &today);
    rt.click("note-editor");
    rt.state.notes[0].edit.set_caret(long.len());
    rt.frame(DT);
    rt.settle_all();
    for at in [0.0, 600.0] {
        rt.update(|s: &mut State, tx| tx.scroll_to_instant(s.pane().scroller(), 0.0, at));
        rt.frame(DT);
        rt.settle_all();
        let before = rt.state.scrolled_to();
        assert!((before - at).abs() < 1.0, "{before}");
        dir.file("Plan.md", &format!("changed {at}\n"));
        dir.file(&format!("New at {at}.md"), "x\n");
        wait(&mut rt, "the log in the buffer", |rt| {
            text(rt).contains(&format!("New at {at}"))
        });
        rt.frame(DT);
        rt.frame(DT);
        assert!(
            (rt.state.scrolled_to() - before).abs() < 1.0,
            "{before} became {}",
            rt.state.scrolled_to()
        );
        assert_eq!(rt.state.notes[0].edit.focus, long.len());
    }
}

#[test]
fn autosave_writes_the_buffered_log_and_it_waits_for_typing_and_composition() {
    let dir = repository();
    let today = note_of(&Zoned::now());
    dir.file(&today, "start\n");
    let mut rt = open(&dir, true, true, true);
    show(&mut rt, &today);
    rt.state.notes[0].edit.set_caret(0);
    rest(&mut rt);
    assert_eq!(dir.read(&today), "start\n", "nothing changed today");

    // Composing text holds it back.
    rt.ime(Ime::Preedit("ni".into(), Some((2, 2)), Vec::new()));
    rt.frame(DT);
    dir.file("Plan.md", "changed\n");
    rest_while_composing(&mut rt);
    assert!(!text(&rt).contains("LIST"));
    rt.ime(Ime::Preedit(String::new(), None, Vec::new()));
    typed(&mut rt, "你");
    assert!(!text(&rt).contains("LIST"), "typed a moment ago");
    let expected = format!("你start\n\n{}", lists(&[], &["Plan"], &[]));
    wait(&mut rt, "autosave", |_| dir.read(&today) == expected);
    assert_eq!(text(&rt), expected);
    assert_eq!(rt.state.notes[0].edit.focus, "你".len());
}

fn rest_while_composing(rt: &mut Runtime<State>) {
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(20));
        rt.frame(0.25);
    }
}

#[test]
fn present_blocks_are_replaced_in_place_and_other_bytes_stay() {
    let dir = repository();
    let today = note_of(&Zoned::now());
    let crlf = |text: &str| text.replace('\n', "\r\n");
    let before = crlf(&format!("top [x]\n{EMPTY}\nafter the lists, no newline"));
    dir.file(&today, &before);
    dir.file("Plan.md", "changed\n");
    let mut rt = open(&dir, true, true, true);
    let expected = crlf(&format!(
        "top [x]\n{}\nafter the lists, no newline",
        lists(&[], &["Plan"], &[])
    ));
    wait(&mut rt, "the log", |_| dir.read(&today) == expected);
}

#[test]
fn the_latest_earlier_day_only_gains_what_its_history_shows() {
    let dir = repository();
    let then = days(-1);
    let yesterday = note_of(&then);
    let older = note_of(&days(-2));
    dir.file(&older, EMPTY);
    // Yesterday's note, as older tools wrote it, with one entry history doesn't have.
    dir.file(
        &yesterday,
        "%% LIST CREATED %%\n- [Kept by hand]\n%% END %%\n%% LIST MODIFIED %%\n- [Plan]\n%% END %%\n%% LIST DELETED %%\n%% END %%\n",
    );
    dir.file("Plan.md", "yesterday\n");
    dir.file("Array.md", "yesterday\n");
    std::fs::remove_file(dir.0.join("Gone.md")).unwrap();
    dir.commit(&then);
    let mut rt = open(&dir, true, true, true);
    let expected = "%% LIST CREATED %%\n- [Kept by hand]\n%% END %%\n%% LIST MODIFIED %%\n- [Plan]\n- [[Array]]\n%% END %%\n%% LIST DELETED %%\n- [[Gone]]\n%% END %%\n";
    wait(&mut rt, "yesterday", |_| dir.read(&yesterday) == expected);
    rest(&mut rt);
    assert_eq!(dir.read(&yesterday), expected);
    assert_eq!(dir.read(&older), EMPTY);
}

#[test]
fn days_hibi_was_closed_get_their_lists_at_launch() {
    let dir = repository();
    let listed = note_of(&days(-4));
    dir.file(&listed, EMPTY);
    dir.file("Plan.md", "three days ago\n");
    dir.commit(&days(-3));
    // Nothing happened two days ago. Yesterday has a note of its own already.
    let yesterday = note_of(&days(-1));
    dir.file(&yesterday, "diary\n");
    dir.file("Array.md", "yesterday\n");
    dir.commit(&days(-1));
    let mut rt = open(&dir, true, true, true);
    let expected = format!("diary\n\n{}", lists(&[], &["Array"], &[]));
    wait(&mut rt, "the days", |_| dir.read(&yesterday) == expected);
    rest(&mut rt);
    assert_eq!(dir.read(&note_of(&days(-3))), lists(&[], &["Plan"], &[]));
    assert!(!dir.0.join(note_of(&days(-2))).exists());
    assert_eq!(dir.read(&listed), EMPTY);
}

#[test]
fn midnight_starts_a_new_day_and_finishes_the_last_one() {
    let dir = repository();
    let today = note_of(&Zoned::now());
    let tomorrow = days(1);
    dir.file("Plan.md", "changed\n");
    let mut rt = open(&dir, true, true, true);
    wait(&mut rt, "today", |_| !dir.read(&today).is_empty());
    // Committed before midnight, and not yet listed.
    dir.file("Array.md", "late\n");
    dir.commit(&Zoned::now());
    rt.state.daily.clock = Some(tomorrow.clone());
    dir.file("Tomorrow.md", "x\n");
    // Added below what was there, which stays.
    let expected = lists(&[], &["Plan", "Array"], &[]);
    wait(&mut rt, "yesterday", |_| dir.read(&today) == expected);
    wait(&mut rt, "the new day", |_| {
        dir.read(&note_of(&tomorrow)) == lists(&["Tomorrow"], &[], &[])
    });
}

#[test]
fn outside_git_the_log_lists_new_changed_and_deleted_notes() {
    let dir = Dir::new();
    dir.file("Old.md", "x\n");
    dir.file("Doomed.md", "x\n");
    let then = std::time::SystemTime::from(days(-2).timestamp());
    for name in ["Old.md", "Doomed.md"] {
        let file = std::fs::File::options()
            .write(true)
            .open(dir.0.join(name))
            .unwrap();
        let times = std::fs::FileTimes::new().set_modified(then);
        #[cfg(target_os = "macos")]
        let times = {
            use std::os::macos::fs::FileTimesExt;
            times.set_created(then)
        };
        file.set_times(times).unwrap();
    }
    let today = note_of(&Zoned::now());
    let mut rt = open(&dir, true, true, true);
    rest(&mut rt);
    assert!(!dir.0.join(&today).exists(), "nothing changed today");

    // A save in Hibi replaces the file, which must not make it look new.
    show(&mut rt, "Old.md");
    typed(&mut rt, "more ");
    std::fs::remove_file(dir.0.join("Doomed.md")).unwrap();
    dir.file("Fresh.md", "x\n");
    let expected = lists(&["Fresh"], &["Old"], &["Doomed"]);
    wait(&mut rt, "the log", |_| dir.read(&today) == expected);
    assert!(
        rt.state
            .notes
            .iter()
            .all(|n| !matches!(&n.origin, Origin::File(p) if p.ends_with(&today)))
    );
}

#[test]
fn the_lists_show_quietly_and_reveal_without_moving_text() {
    let dir = Dir::new();
    let note = format!("Words\n\n{}\nlast", lists(&["Note"], &[], &[]));
    dir.file("2026/12/20.md", &note);
    dir.file("Note.md", "");
    // The drawing needs no setting.
    let mut rt = open(&dir, false, false, false);
    show(&mut rt, "2026/12/20.md");
    rt.state.notes[0].edit.set_caret(note.len());
    rt.frame(DT);
    rt.settle_all();
    let entry = note.find("[[Note]]").unwrap() + 2;
    let last = note.find("last").unwrap();
    let marker = note.find("%% LIST CREATED").unwrap();
    let lines = |rt: &Runtime<State>| {
        [marker, entry, last].map(|at| rt.text_line("note-editor", at).unwrap().rect)
    };
    let quiet = lines(&rt);
    assert_eq!(quiet[0][0], quiet[2][0], "the label sits at the margin");
    let (x, y) = (quiet[0][0], quiet[0][1] + quiet[0][3] / 2.0);
    // The empty lists take no room: `last` follows the one shown, past its blank lines.
    assert!(quiet[2][1] - quiet[1][1] <= 3.0 * quiet[1][3], "{quiet:?}");
    assert!(rt.text_offset_at("note-editor", x, y).is_some());

    // A caret in the shown list brings back its source, and nothing moves.
    rt.state.notes[0].edit.set_caret(entry);
    rt.frame(DT);
    rt.settle_all();
    let shown = lines(&rt);
    for (a, b) in quiet.iter().zip(shown) {
        assert!((a[1] - b[1]).abs() < 0.5, "{quiet:?} {shown:?}");
    }
    assert_eq!(text(&rt), note);
    assert_eq!(label("2026-12-20".parse().unwrap()), "2026.12.20");
}

#[test]
fn at_takes_phrases_and_lets_prose_be() {
    let dir = vault();
    let mut rt = writing(&dir);
    for (phrase, written) in [
        ("@day be", "@2026.12.18"),
        ("@two weeks ago", "@2026.12.06"),
        ("@last f", "@2026.12.18"),
        ("@in 3 days", "@2026.12.23"),
    ] {
        clear(&mut rt);
        typed(&mut rt, phrase);
        assert!(rt.find("daily-menu").is_some(), "{phrase}");
        press(&mut rt, Key::Enter, Mods::NONE);
        assert_eq!(text(&rt), written);
    }
    for prose in [
        "@today we",
        "@2026.12.20 and",
        "@friday then",
        "@sam said two",
    ] {
        clear(&mut rt);
        typed(&mut rt, prose);
        assert!(rt.find("daily-menu").is_none(), "{prose}");
    }
}

#[test]
fn the_at_sign_hides_away_from_the_caret() {
    let dir = vault();
    dir.file("Note.md", "See @2026.12.19.\n\nEnd");
    let mut rt = writing(&dir);
    rt.click("note-editor");
    rt.frame(DT);
    let shown = |rt: &Runtime<State>| {
        rt.elements()
            .into_iter()
            .filter_map(|el| el.text)
            .find(|text| text.contains("See "))
            .unwrap()
    };
    rt.state.notes[0]
        .edit
        .set_caret("See @2026.12.19.\n\nEnd".len());
    rt.frame(DT);
    assert!(
        shown(&rt).starts_with("See 2026.12.19."),
        "{:?}",
        shown(&rt)
    );
    rt.update(|s: &mut State, _| s.notes[0].edit.set_caret(6));
    rt.frame(DT);
    assert!(
        shown(&rt).starts_with("See @2026.12.19."),
        "{:?}",
        shown(&rt)
    );
}

#[test]
fn quick_open_finds_days_by_name() {
    let dir = vault();
    dir.file("Monads.md", "");
    dir.file("Today.md", "");
    let mut rt = writing(&dir);
    let ask = |rt: &mut Runtime<State>, query: &str| -> Vec<String> {
        if rt.state.palette.is_open() {
            press(rt, Key::Escape, Mods::NONE);
        }
        command(rt, 'p');
        if !query.is_empty() {
            typed(rt, query);
        }
        rt.state
            .palette
            .rows()
            .map(|(path, _)| path.to_owned())
            .collect()
    };
    assert_eq!(ask(&mut rt, "yesterday")[0], "2026.12.19");
    assert_eq!(ask(&mut rt, "day before yesterday")[0], "2026.12.18");
    assert_eq!(ask(&mut rt, "two weeks ago")[0], "2026.12.06");
    assert_eq!(ask(&mut rt, "today")[..2], ["2026.12.20", "Today.md"]);
    assert_eq!(ask(&mut rt, "mon")[..2], ["Monads.md", "2026.12.14"]);
    assert_eq!(ask(&mut rt, "monads"), ["Monads.md"]);
    assert!(ask(&mut rt, "").iter().all(|row| row.ends_with(".md")));

    let title = |rt: &Runtime<State>| {
        let i = rt.state.active_note().unwrap();
        rt.state.notes[i].title.clone()
    };
    assert_eq!(ask(&mut rt, "12.19")[0], "2026.12.19");
    assert!(rt.find("palette-create-0").is_none());
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!((title(&rt).as_str(), text(&rt)), ("19.md", "Saturday\n"));
    // A day without a note gets one.
    ask(&mut rt, "two weeks ago");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(title(&rt), "06.md");
    assert!(dir.0.join("2026/12/06.md").is_file());

    let mut rt = open(&dir, false, false, false);
    assert!(
        !ask(&mut rt, "yesterday")
            .iter()
            .any(|row| row == "2026.12.19")
    );
}

#[test]
fn quick_open_completes_date_phrases_without_guessing_the_direction() {
    let dir = vault();
    let mut rt = writing(&dir);
    command(&mut rt, 'p');
    typed(&mut rt, "two days");
    let rows = |rt: &Runtime<State>| {
        rt.state
            .palette
            .rows()
            .map(|(label, _)| label.to_owned())
            .collect::<Vec<_>>()
    };
    let shows = |rt: &Runtime<State>, text: &str| {
        rt.elements()
            .iter()
            .any(|el| el.text.as_deref() == Some(text))
    };
    assert_eq!(rows(&rt), ["2026.12.18", "2026.12.22"]);
    assert!(shows(&rt, "Two days ago"));
    assert!(shows(&rt, "Two days from now"));
    assert!(rt.find("palette-selection").is_none());
    press(&mut rt, Key::Enter, Mods::NONE);
    press(&mut rt, Key::Enter, Mods::CMD);
    assert!(rt.state.palette.is_open());
    assert!(!dir.0.join("2026/12/18.md").exists());
    assert!(!dir.0.join("2026/12/22.md").exists());

    typed(&mut rt, " f");
    assert_eq!(rows(&rt), ["2026.12.22"]);
    assert!(shows(&rt, "Two days from now"));
    typed(&mut rt, "rom now");
    assert_eq!(rows(&rt), ["2026.12.22"]);
    assert!(rt.find("palette-selection").is_some());
    assert!(!shows(&rt, "Two days from now"));
    assert!(rt.find("palette-create-0").is_some());
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(rt.state.active_relative().as_deref(), Some("2026/12/22.md"));
    assert!(dir.0.join("2026/12/22.md").is_file());

    command(&mut rt, 'p');
    typed(&mut rt, "two days");
    assert!(rt.find("palette-create-0").is_some());
    assert!(rt.find("palette-create-1").is_none());
    press(&mut rt, Key::Down, Mods::NONE);
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(rt.state.active_relative().as_deref(), Some("2026/12/18.md"));
    assert!(dir.0.join("2026/12/18.md").is_file());
}
