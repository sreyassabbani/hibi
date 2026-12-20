use std::collections::BTreeMap;
use std::sync::LazyLock;

use rune::{Chord, FileDialogOptions, KeyEvent, MenuItem, Shortcut, ShortcutError, Tx};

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

// ---- The binding layer -------------------------------------------------------------------------
//
// `COMMANDS` holds each command's default key. Everything below is a lookup layer over that table,
// so rows other features add to it get configurable shortcuts without touching this code.

/// Electron's id, label and settings category for the commands it also has, in the order its
/// Hotkeys list shows them (`src/shared/hotkeys.ts`). Native ids that differ from Electron's are
/// mapped here, and preferences are saved under Electron's id.
const ELECTRON: &[(&str, &str, &str, &str)] = &[
    ("command-palette", "palette", "Command palette", "app"),
    ("new-note", "new", "New document", "file"),
    ("new-tab", "new-tab", "New tab", "file"),
    ("close-tab", "close-tab", "Close tab", "file"),
    ("quick-open", "quick-open", "Quick open…", "file"),
    ("open", "open", "Open document…", "file"),
    ("open-workspace", "open-workspace", "Open workspace…", "file"),
    ("save", "save", "Save document", "file"),
    ("import", "import", "Import into workspace…", "file"),
    ("save-as", "saveAs", "Save as…", "file"),
    ("export-pdf", "export-pdf", "Export as PDF…", "file"),
    ("history", "history", "History", "file"),
    ("find", "find", "Find in document", "edit"),
    ("workspace-search", "workspace-search", "Search in workspace", "edit"),
    ("settings", "settings", "Open settings", "preferences"),
    ("focus-notifications", "focus-notifications", "Focus notifications", "app"),
    ("previous-tab", "previous-tab", "Previous tab", "view"),
    ("next-tab", "next-tab", "Next tab", "view"),
    ("back", "back", "Go back", "view"),
    ("forward", "forward", "Go forward", "view"),
    ("toggle-sidebar", "toggle-sidebar", "Toggle sidebar", "view"),
    ("toggle-right-sidebar", "toggle-right-sidebar", "Toggle right sidebar", "view"),
    ("show-backlinks", "show-backlinks", "Toggle backlinks", "view"),
    ("toggle-zen", "toggle-zen", "Toggle zen mode", "view"),
    ("normal", "normal", "Normal view", "view"),
    ("side-by-side", "side-by-side", "Side-by-side view", "view"),
    ("markdown", "markdown", "Source view", "view"),
    ("toggle-titlebar", "toggle-titlebar", "Toggle top bar auto-hide", "appearance"),
];

/// What the Hotkeys list shows for a command.
pub struct Info {
    /// The key preferences use: Electron's id for the command.
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
}

pub fn info(c: &Command) -> Info {
    match ELECTRON.iter().find(|(native, ..)| *native == c.id) {
        Some(&(_, id, label, category)) => Info {
            id,
            label,
            category,
        },
        None => Info {
            id: c.id,
            label: c.label.trim_end_matches('…'),
            category: if c.menu.is_empty() {
                "app"
            } else {
                c.menu
            },
        },
    }
}

/// Command indexes in Electron's list order, with commands it doesn't know after them.
pub fn listed() -> Vec<usize> {
    let rank = |c: &Command| {
        ELECTRON
            .iter()
            .position(|(native, ..)| *native == c.id)
            .unwrap_or(ELECTRON.len())
    };
    let mut order: Vec<usize> = (0..COMMANDS.len()).collect();
    order.sort_by_key(|&i| rank(&COMMANDS[i]));
    order
}

/// Electron's `shortcutError` rules that the recorder doesn't already enforce. The modifier
/// requirement is the recorder's; a conflict is the keymap's.
pub fn refusal(command: usize, shortcut: &Shortcut) -> Option<ShortcutError> {
    let named = |keys: &str| keys.parse::<Shortcut>().ok();
    if named("mod+w").as_ref() == Some(shortcut) && COMMANDS[command].id != "close-tab" {
        return Some(ShortcutError::InvalidAccelerator("closes-tabs".into()));
    }
    const RESERVED: &[&str] = &[
        "mod+a",
        "mod+c",
        "mod+v",
        "mod+x",
        "mod+z",
        "mod+shift+z",
        "mod+shift+v",
        "mod+y",
        "mod+q",
        "mod+h",
        "mod+m",
        "mod+r",
        "mod+shift+r",
        "mod+shift+i",
        "mod+0",
        "mod+-",
        "mod+=",
        "mod+shift+=",
        "mod+alt+h",
    ];
    RESERVED
        .iter()
        .any(|keys| named(keys).as_ref() == Some(shortcut))
        .then(|| ShortcutError::InvalidAccelerator("reserved".into()))
}

/// Why a refused shortcut was refused, in Electron's words.
pub fn refusal_message(error: &ShortcutError) -> Option<&'static str> {
    match error {
        ShortcutError::InvalidAccelerator(why) if why == "closes-tabs" => {
            Some("This shortcut closes tabs. Choose another combination.")
        }
        ShortcutError::InvalidAccelerator(why) if why == "reserved" => Some(
            "This shortcut is reserved for editing or window controls. Choose another combination.",
        ),
        _ => None,
    }
}

#[derive(Clone)]
struct Slot {
    shortcut: Option<Shortcut>,
    chord: Option<Chord>,
}

impl Slot {
    fn parse(key: &str) -> Self {
        match (key.parse(), key.parse()) {
            (Ok(shortcut), Ok(chord)) => Self {
                shortcut: Some(shortcut),
                chord: Some(chord),
            },
            _ => Self {
                shortcut: None,
                chord: None,
            },
        }
    }
}

/// The shortcut each command answers to now: its default unless preferences override it. The
/// native menu, the window key handler and the palette all read this one table.
#[derive(Clone)]
pub struct Keymap {
    slots: Vec<Slot>,
    /// Bumped whenever the table changes, so the native menu knows to follow.
    pub epoch: u64,
}

impl Keymap {
    pub fn new(overrides: &BTreeMap<String, String>) -> Self {
        let mut chosen: Vec<Option<Slot>> = vec![None; COMMANDS.len()];
        let mut claimed: Vec<Shortcut> = Vec::new();
        // Chosen shortcuts win over defaults, as in Electron's `restoreHotkeys`. Among chosen
        // ones the earlier command keeps a duplicate.
        for (i, c) in COMMANDS.iter().enumerate() {
            let Some(key) = overrides.get(info(c).id) else {
                continue;
            };
            let slot = Slot::parse(key);
            if let Some(shortcut) = &slot.shortcut {
                if claimed.contains(shortcut) {
                    chosen[i] = Some(Slot::parse(""));
                    continue;
                }
                claimed.push(shortcut.clone());
            }
            chosen[i] = Some(slot);
        }
        let slots = COMMANDS
            .iter()
            .zip(chosen)
            .map(|(c, slot)| {
                slot.unwrap_or_else(|| {
                    let default = Slot::parse(c.key);
                    match &default.shortcut {
                        Some(s) if claimed.contains(s) => Slot::parse(""),
                        _ => default,
                    }
                })
            })
            .collect();
        Self { slots, epoch: 0 }
    }

    pub fn shortcut(&self, command: usize) -> Option<&Shortcut> {
        self.slots.get(command)?.shortcut.as_ref()
    }

    /// The keycaps the palette and menus show, such as `⌘ ⌥ ←`. Empty when unassigned.
    pub fn keycaps(&self, command: usize) -> Vec<String> {
        self.shortcut(command)
            .map(Shortcut::keycaps)
            .unwrap_or_default()
    }

    /// The command that already has `shortcut`, other than `except`.
    pub fn owner(&self, shortcut: &Shortcut, except: usize) -> Option<usize> {
        (0..self.slots.len()).find(|&i| i != except && self.shortcut(i) == Some(shortcut))
    }

    pub fn default_shortcut(command: usize) -> Option<Shortcut> {
        Slot::parse(COMMANDS[command].key).shortcut
    }

    pub fn is_default(&self, command: usize) -> bool {
        self.shortcut(command) == Self::default_shortcut(command).as_ref()
    }

    fn find(&self, event: &KeyEvent, tx: &Tx) -> Option<usize> {
        self.slots.iter().position(|slot| {
            slot.chord
                .as_ref()
                .is_some_and(|chord| chord.matches_tx(event, tx))
        })
    }
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new(&BTreeMap::new())
    }
}

/// Puts `shortcut` (or nothing) on `command` in `overrides`, dropping the override when it is the
/// command's default.
pub fn rebind(
    overrides: &mut BTreeMap<String, String>,
    command: usize,
    shortcut: Option<&Shortcut>,
) {
    let id = info(&COMMANDS[command]).id;
    if shortcut == Keymap::default_shortcut(command).as_ref() {
        overrides.remove(id);
    } else {
        overrides.insert(
            id.into(),
            shortcut.map(Shortcut::to_string).unwrap_or_default(),
        );
    }
}

/// The native menu for `keymap`. `plain` leaves off the key equivalents, so AppKit doesn't
/// swallow a chord while a shortcut is being recorded.
pub fn menu(keymap: &Keymap, plain: bool) -> Vec<MenuItem<State>> {
    COMMANDS
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut item = MenuItem::new(c.label, c.run);
            if let (Some(shortcut), false) = (keymap.shortcut(i), plain) {
                item = item.key_equivalent(shortcut.clone());
            }
            if c.menu.is_empty() {
                item
            } else {
                item.menu(c.menu)
            }
        })
        .collect()
}

pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    // A recorder is waiting for a chord, which must not run the command it names.
    if s.ui.recording() {
        return false;
    }
    let Some(i) = s.ui.keymap.find(event, tx) else {
        return false;
    };
    (COMMANDS[i].run)(s, tx);
    true
}
