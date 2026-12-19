use std::sync::LazyLock;

use rune::{Chord, FileDialogOptions, KeyEvent, MenuItem, Shortcut, Tx};

use crate::State;

pub fn open(_: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open notes".into(),
        ..Default::default()
    }
    .filter("Markdown and text", &["md", "markdown", "txt"]);
    tx.open_files(options, |s: &mut State, result, tx| match result {
        Ok(Some(paths)) => {
            let mut error = None;
            for path in paths {
                if let Err(e) = s.open_file(&path) {
                    error = Some(format!("Couldn’t open {}. {e}", path.display()));
                }
            }
            s.focus_active(tx);
            s.error = error;
        }
        Ok(None) => {}
        Err(e) => s.error = Some(format!("Couldn’t open the file picker. {e}")),
    });
}

pub fn open_workspace(_: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open workspace".into(),
        ..Default::default()
    };
    tx.open_folder(options, |s: &mut State, result, tx| match result {
        Ok(Some(path)) => match s.open_workspace(&path) {
            Ok(()) => s.focus_active(tx),
            Err(e) => s.error = Some(format!("Couldn’t open {}. {e}", path.display())),
        },
        Ok(None) => {}
        Err(e) => s.error = Some(format!("Couldn’t open the folder picker. {e}")),
    });
}

pub fn toggle_sidebar(s: &mut State, tx: &mut Tx) {
    s.sidebar = !s.sidebar;
    if !s.sidebar && tx.focus_within("files") {
        s.focus_active(tx);
    }
}

struct Command {
    menu: &'static str,
    label: &'static str,
    shortcut: Shortcut,
    chord: Chord,
    run: fn(&mut State, &mut Tx),
}

// Menu items take plain function pointers, so each command checks for the quit prompt itself.
macro_rules! guarded {
    ($run:expr) => {
        |s: &mut State, tx: &mut Tx| {
            if !s.confirm_quit {
                ($run)(s, tx);
            }
        }
    };
}

// The native menu and Rune's window key handler must dispatch exactly the same commands.
static COMMANDS: LazyLock<Vec<Command>> = LazyLock::new(|| {
    let command = |menu, label, key: &str, run| Command {
        menu,
        label,
        shortcut: key.parse().unwrap(),
        chord: key.parse().unwrap(),
        run,
    };
    vec![
        // An empty menu name puts the item in the app menu, where macOS keeps Settings.
        command("", "Settings…", "mod+,", guarded!(crate::settings::toggle)),
        command("File", "New Tab", "mod+t", guarded!(State::new_tab)),
        command("File", "New Note", "mod+n", guarded!(State::new_note)),
        command("File", "Open…", "mod+o", guarded!(open)),
        command(
            "File",
            "Open Workspace…",
            "mod+shift+o",
            guarded!(open_workspace),
        ),
        command("File", "Save", "mod+s", guarded!(State::save_active)),
        command(
            "File",
            "Close Tab",
            "mod+w",
            guarded!(|s: &mut State, tx: &mut Tx| {
                if let Some(tab) = s.active {
                    s.close_tab(&tab.key(), tx);
                }
            }),
        ),
        command("View", "Toggle Sidebar", "mod+/", guarded!(toggle_sidebar)),
        command(
            "View",
            "Previous Tab",
            "mod+alt+left",
            guarded!(|s: &mut State, tx: &mut Tx| s.cycle(-1, tx)),
        ),
        command(
            "View",
            "Next Tab",
            "mod+alt+right",
            guarded!(|s: &mut State, tx: &mut Tx| s.cycle(1, tx)),
        ),
    ]
});

pub fn menu() -> impl Iterator<Item = MenuItem<State>> {
    COMMANDS.iter().map(|c| {
        let item = MenuItem::new(c.label, c.run).key_equivalent(c.shortcut.clone());
        if c.menu.is_empty() {
            item
        } else {
            item.menu(c.menu)
        }
    })
}

pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(c) = COMMANDS.iter().find(|c| c.chord.matches_tx(event, tx)) else {
        return false;
    };
    (c.run)(s, tx);
    true
}
