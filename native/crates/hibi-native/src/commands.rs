use std::sync::LazyLock;

use rune::{Chord, FileDialogOptions, KeyEvent, MenuItem, Shortcut, Tx};

use crate::{State, palette};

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

pub struct Command {
    /// A stable name for the palette and tests.
    pub id: &'static str,
    pub menu: &'static str,
    pub label: &'static str,
    /// The key string the shortcut came from, such as `mod+alt+left`.
    pub key: &'static str,
    shortcut: Shortcut,
    chord: Chord,
    pub run: fn(&mut State, &mut Tx),
}

// Menu items take plain function pointers, so each command checks for the quit prompt itself.
macro_rules! guarded {
    ($run:expr) => {
        |s: &mut State, tx: &mut Tx| {
            // The palette is modal: nothing underneath it reacts to menu items or shortcuts.
            if !s.confirm_quit && !s.palette.is_open() {
                ($run)(s, tx);
            }
        }
    };
}

// The native menu and Rune's window key handler must dispatch exactly the same commands.
static COMMANDS: LazyLock<Vec<Command>> = LazyLock::new(|| {
    let command = |id, menu, label, key: &'static str, run| Command {
        id,
        menu,
        label,
        key,
        shortcut: key.parse().unwrap(),
        chord: key.parse().unwrap(),
        run,
    };
    vec![
        // An empty menu name puts the item in the app menu, where macOS keeps Settings.
        command(
            "settings",
            "",
            "Settings…",
            "mod+,",
            guarded!(crate::settings::toggle),
        ),
        command(
            "new-tab",
            "File",
            "New Tab",
            "mod+t",
            guarded!(State::new_tab),
        ),
        command(
            "new-note",
            "File",
            "New Note",
            "mod+n",
            guarded!(State::new_note),
        ),
        command("open", "File", "Open…", "mod+o", guarded!(open)),
        command(
            "open-workspace",
            "File",
            "Open Workspace…",
            "mod+shift+o",
            guarded!(open_workspace),
        ),
        command(
            "quick-open",
            "File",
            "Quick Open…",
            "mod+p",
            palette::quick_open,
        ),
        command(
            "save",
            "File",
            "Save",
            "mod+s",
            guarded!(State::save_active),
        ),
        command(
            "close-tab",
            "File",
            "Close Tab",
            "mod+w",
            guarded!(|s: &mut State, tx: &mut Tx| {
                if let Some(tab) = s.active {
                    s.close_tab(&tab.key(), tx);
                }
            }),
        ),
        command(
            "toggle-sidebar",
            "View",
            "Toggle Sidebar",
            "mod+/",
            guarded!(toggle_sidebar),
        ),
        command(
            "previous-tab",
            "View",
            "Previous Tab",
            "mod+alt+left",
            guarded!(|s: &mut State, tx: &mut Tx| s.cycle(-1, tx)),
        ),
        command(
            "next-tab",
            "View",
            "Next Tab",
            "mod+alt+right",
            guarded!(|s: &mut State, tx: &mut Tx| s.cycle(1, tx)),
        ),
        command(
            "find-in-document",
            "View",
            "Find in Document…",
            "mod+f",
            guarded!(crate::editor_find::open),
        ),
        command(
            "find-and-replace",
            "View",
            "Find and Replace…",
            "mod+alt+f",
            guarded!(crate::editor_find::open_replace),
        ),
        command(
            "command-palette",
            "View",
            "Command Palette…",
            "mod+k",
            palette::command_palette,
        ),
    ]
});

/// Every command, in menu order.
pub fn all() -> &'static [Command] {
    &COMMANDS
}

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
    if crate::editor_find::on_key(s, event, tx) {
        return true;
    }
    let Some(c) = COMMANDS.iter().find(|c| c.chord.matches_tx(event, tx)) else {
        return false;
    };
    (c.run)(s, tx);
    true
}
