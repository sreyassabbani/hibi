//! `hibi-native open` against a window that is already running, over its real socket.

use super::tabs::{plain, shown, strip};
use super::*;

/// The app over a workspace of four notes, showing `Alpha`, and listening in a short folder.
struct Listening {
    dir: Dir,
    socket: Dir,
    rt: Runtime<State>,
}

fn listening() -> Listening {
    let dir = fixture();
    for name in ["Bravo", "Charlie"] {
        dir.file(&format!("workspace/{name}.md"), name);
    }
    let mut rt = open(&dir, false);
    rt.window_focus(true);
    rt.click("Alpha.md");
    settle(&mut rt);
    let socket = Dir::new();
    rt.state.remote.folder = Some(socket.0.clone());
    rt.state.listen_for_commands(|| {});
    Listening { dir, socket, rt }
}

impl Listening {
    fn frame(&mut self, step: f64) {
        self.rt.frame(step);
    }

    /// Runs the command as a shell would, drawing frames until it has its answer.
    fn send(&mut self, line: &[&str]) -> (bool, String) {
        let folder = self.socket.0.clone();
        let cwd = self.dir.0.clone();
        let args: Vec<String> = line.iter().map(|&a| a.to_owned()).collect();
        let command = std::thread::spawn(move || {
            crate::remote::deliver(&folder, &args, &cwd, || Ok(()), Duration::ZERO)
        });
        for _ in 0..600 {
            if command.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            self.frame(DT);
        }
        let answer = command.join().unwrap().unwrap();
        settle(&mut self.rt);
        answer
    }

    fn bar(&self) -> Option<&str> {
        crate::remote::bar_label(&self.rt.state)
    }
}

#[test]
fn sent_tabs_appear_with_a_bar_that_puts_the_old_ones_back() {
    let mut app = listening();
    let (ok, said) = app.send(&["open", "Bravo", "Charlie", "--show", "Charlie"]);
    assert!(ok && said.starts_with("opened 2 tabs in "), "{said}");
    assert_eq!(strip(&app.rt), ["Bravo", "Charlie"]);
    assert_eq!(shown(&app.rt), "Charlie");
    assert_eq!(app.bar(), Some("Opened 2 tabs"));
    // It takes no keyboard: typing goes on into the note.
    type_text(&mut app.rt, "typed ");
    let note = app.rt.state.active_note().unwrap();
    assert!(app.rt.state.notes[note].edit.text.contains("typed "));

    app.rt.click("remote-undo");
    settle(&mut app.rt);
    assert_eq!(strip(&app.rt), ["Alpha"]);
    assert_eq!(shown(&app.rt), "Alpha");
    assert!(app.bar().is_none() && app.rt.find("remote-undo").is_none());
    assert_eq!(app.rt.state.closes(), 0, "undone tabs aren't closed tabs");
    assert!(app.rt.state.notes[note].edit.text.contains("typed "));
}

#[test]
fn a_request_that_cannot_be_done_leaves_the_screen_alone() {
    let mut app = listening();
    let (ok, said) = app.send(&["open", "Bravo", "Nothing"]);
    assert!(!ok && said.contains("Nothing: no such note"), "{said}");
    let (ok, said) = app.send(&["open", "-w", "nowhere", "Bravo"]);
    assert!(!ok && said.contains("no such folder"), "{said}");
    app.dir.file("other/One.md", "one");
    let (ok, said) = app.send(&["open", "-w", "other", "Two"]);
    assert!(!ok && said.contains("Two: no such note"), "{said}");
    assert_eq!(strip(&app.rt), ["Alpha"]);
    assert!(
        app.rt
            .state
            .workspace
            .as_ref()
            .unwrap()
            .root
            .ends_with("workspace")
    );
    assert!(app.bar().is_none());
    // Asking for what is already there is not news.
    let (ok, said) = app.send(&["open", "Alpha"]);
    assert!(ok && said.starts_with("already showing 1 tab"), "{said}");
    assert!(app.bar().is_none());
}

#[test]
fn tabs_from_another_workspace_switch_to_it_and_undo_switches_back() {
    let mut app = listening();
    app.rt.state.use_open_tabs(app.dir.support().join("tabs"));
    app.dir.file("other/One.md", "one");
    app.dir.file("other/Two.md", "two");
    let (ok, said) = app.send(&["open", "-w", "other", "One", "Two"]);
    assert!(ok, "{said}");
    assert_eq!(strip(&app.rt), ["One", "Two"]);
    assert_eq!(app.bar(), Some("Opened 2 tabs in other"));
    app.rt.click("remote-undo");
    settle(&mut app.rt);
    assert!(
        app.rt
            .state
            .workspace
            .as_ref()
            .unwrap()
            .root
            .ends_with("workspace")
    );
    assert_eq!(strip(&app.rt), ["Alpha"]);
}

#[test]
fn tabs_wait_for_a_pause_in_typing() {
    let mut app = listening();
    app.frame(DT);
    type_text(&mut app.rt, "mid sentence");
    let folder = app.socket.0.clone();
    let cwd = app.dir.0.clone();
    let command = std::thread::spawn(move || {
        let args = ["open".to_owned(), "Bravo".to_owned()];
        crate::remote::deliver(&folder, &args, &cwd, || Ok(()), Duration::ZERO)
    });
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        app.frame(0.01);
    }
    assert_eq!(strip(&app.rt), ["Alpha"], "not while the keys are busy");
    for _ in 0..600 {
        if command.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
        app.frame(0.1);
    }
    assert!(command.join().unwrap().unwrap().0);
    // The unsaved note stays beside what arrived, rather than being lost.
    assert_eq!(strip(&app.rt), ["Alpha", "Bravo"]);
}

#[test]
fn the_bar_leaves_on_its_own_and_as_soon_as_the_tabs_move_on() {
    let mut app = listening();
    // Its time only runs while someone could be reading it.
    app.rt.window_focus(false);
    app.send(&["open", "--add", "Bravo"]);
    assert_eq!(app.bar(), Some("Added 1 tab"));
    for _ in 0..30 {
        app.frame(0.5);
    }
    assert!(app.bar().is_some(), "nobody was looking");
    app.rt.window_focus(true);
    for _ in 0..30 {
        app.frame(0.5);
    }
    assert!(app.bar().is_none(), "its time ran out");

    app.send(&["open", "Charlie"]);
    assert!(app.bar().is_some());
    plain(&mut app.rt, "note-2");
    app.frame(DT);
    assert!(app.bar().is_some(), "looking at a tab isn't moving on");
    command(&mut app.rt, 'w');
    app.frame(DT);
    assert!(app.bar().is_none());
}

#[test]
fn a_command_starts_hibi_when_none_is_listening_and_says_when_it_cannot() {
    let socket = Dir::new();
    let mut started = false;
    let args = ["open".to_owned(), "Bravo".to_owned()];
    let said = crate::remote::deliver(
        &socket.0,
        &args,
        &socket.0,
        || {
            started = true;
            Ok(())
        },
        Duration::from_millis(100),
    )
    .unwrap_err();
    assert!(started && said.contains("quit it"), "{said}");
}

#[test]
fn the_bar_fits_its_words_and_stays_while_pointed_at() {
    let mut app = listening();
    app.send(&["open", "Bravo"]);
    let find = |rt: &Runtime<State>, key: &str| {
        let elements = rt.elements();
        let found = elements.iter().find(|e| e.key.as_deref() == Some(key));
        found.unwrap_or_else(|| panic!("no element {key}")).rect
    };
    let [x, y, w, h] = find(&app.rt, "remote-arrival");
    let [dx, dy, dw, dh] = find(&app.rt, "remote-dismiss");
    // As far from the top and the bottom as from the end.
    let (top, end, bottom) = (dy - y, x + w - (dx + dw), y + h - (dy + dh));
    assert!(
        (top - end).abs() < 0.5 && (bottom - end).abs() < 0.5,
        "{top} {end} {bottom}"
    );
    assert!(w < 300.0, "no wider than it needs: {w}");

    let (px, py) = app.rt.find("remote-undo").unwrap();
    app.rt.pointer_move(px, py);
    for _ in 0..30 {
        app.frame(0.5);
    }
    assert!(app.bar().is_some(), "held by the pointer");
    app.rt.click("remote-dismiss");
    settle(&mut app.rt);
    assert!(app.bar().is_none());
    assert_eq!(strip(&app.rt), ["Bravo"], "dismissing keeps the tabs");
}
