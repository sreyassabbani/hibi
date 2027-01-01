use std::collections::BTreeMap;

use rune::{
    Chord, El, FileDialogOptions, Key, KeyEvent, MenuItem, Mods, Shortcut, ShortcutError, Tx,
};

use rune_kit::{Keybind, Kit};

use crate::formatting::{self, Format};
use crate::{State, palette, panes::View, sidebar};

pub fn open(_: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open notes".into(),
        ..Default::default()
    }
    .filter("Documents", &["md", "markdown", "txt", "typ", "tex"]);
    tx.open_files(options, |s: &mut State, result, tx| match result {
        Ok(Some(paths)) => {
            let mut error = None;
            // Bound peak memory during multi-select, before the first frame.
            let mut remaining = crate::snapshot::BUDGET;
            let mut paths = paths.into_iter().peekable();
            while let Some(path) = paths.next() {
                if let Err(e) = s.open_file(&path) {
                    error = Some(format!("Couldn’t open {}. {e}", path.display()));
                } else if paths.peek().is_some()
                    && let Some(i) = s.active_note()
                {
                    s.notes[i].park(&mut remaining);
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
        Ok(Some(path)) => s.switch_workspace(&path, tx),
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

/// Takes up a build that has replaced the running one.
pub const RESTART: &str = "restart-to-update";

pub struct Command {
    /// Electron's id for the command (`src/shared/hotkeys.ts`), which preferences use too.
    pub id: &'static str,
    /// The native menu that lists it. Empty for the app menu, where macOS keeps Settings.
    pub menu: &'static str,
    /// Its menu and palette title.
    pub label: &'static str,
    /// Its category and sentence-case name in the Hotkeys settings.
    pub category: &'static str,
    pub name: &'static str,
    /// The default shortcut, such as `mod+alt+left`. Preferences can override it.
    key: &'static str,
    /// Ignore key repeat so holding a toggle shortcut flips once per physical press.
    pub ignore_repeat: bool,
    pub run: fn(&mut State, &mut Tx),
}

impl Command {
    const fn once(mut self) -> Self {
        self.ignore_repeat = true;
        self
    }

    /// Whether it can be picked right now: [`Self::available`], with writing selected for what
    /// works on a selection. The menu greys it out and the palette leaves it out.
    pub fn enabled(&self, daily_notes: bool, selection: bool) -> bool {
        self.available(daily_notes) && (self.id != "history-selection" || selection)
    }

    /// Whether this workspace has it, which Hotkeys settings lists it by.
    pub fn available(&self, daily_notes: bool) -> bool {
        self.id != "open-today" || daily_notes
    }

    /// Runs the command as picked by its name. ⌘G also shows Backups, but "Version history"
    /// by name is always the history.
    pub fn run_named(&self, s: &mut State, tx: &mut Tx) {
        if self.id != "history" {
            (self.run)(s, tx);
        } else if !s.modal() {
            crate::history::show(s, tx);
        }
    }
}

// Menu items take plain function pointers, so each command checks for the quit prompt itself.
macro_rules! guarded {
    ($run:expr) => {
        |s: &mut State, tx: &mut Tx| {
            // A modal owns the window: nothing underneath it reacts to menu items or shortcuts.
            if !s.modal() {
                ($run)(s, tx);
            }
        }
    };
}

/// Every command in menu order. The native menu, the window's key handler, the command palette
/// and the Hotkeys settings all read this table, so adding a row here is all a command needs.
static COMMANDS: &[Command] = &{
    const fn command(
        id: &'static str,
        menu: &'static str,
        label: &'static str,
        category: &'static str,
        name: &'static str,
        key: &'static str,
        run: fn(&mut State, &mut Tx),
    ) -> Command {
        Command {
            id,
            menu,
            label,
            category,
            name,
            key,
            ignore_repeat: false,
            run,
        }
    }
    macro_rules! format {
        ($id:literal, $label:literal, $key:literal, $format:expr) => {
            command($id, "Format", $label, "edit", $label, $key, |s, tx| {
                formatting::run(s, $format, tx)
            })
        };
    }
    [
        command(
            "settings",
            "",
            "Settings…",
            "preferences",
            "Open settings",
            "mod+,",
            guarded!(crate::settings::toggle),
        )
        .once(),
        command(
            "new-tab",
            "File",
            "New Tab",
            "file",
            "New tab",
            "mod+t",
            guarded!(State::new_tab),
        ),
        command(
            "new",
            "File",
            "New Note",
            "file",
            "New document",
            "mod+n",
            guarded!(State::new_note),
        ),
        command(
            "open",
            "File",
            "Open…",
            "file",
            "Open document…",
            "mod+o",
            guarded!(open),
        ),
        command(
            "open-workspace",
            "File",
            "Open Workspace…",
            "file",
            "Open workspace…",
            "mod+shift+o",
            guarded!(open_workspace),
        ),
        command(
            "workspace-build",
            "File",
            "Build Workspace",
            "file",
            "Build workspace with justfile",
            "",
            guarded!(|s: &mut State, tx: &mut Tx| crate::justfile::run(
                s,
                crate::justfile::Action::Build,
                tx
            )),
        ),
        command(
            "workspace-export-just",
            "File",
            "Export with justfile",
            "file",
            "Export workspace with justfile",
            "",
            guarded!(|s: &mut State, tx: &mut Tx| crate::justfile::run(
                s,
                crate::justfile::Action::Export,
                tx
            )),
        ),
        command(
            "workspace-clean",
            "File",
            "Clean Workspace",
            "file",
            "Clean workspace with justfile",
            "",
            guarded!(|s: &mut State, tx: &mut Tx| crate::justfile::run(
                s,
                crate::justfile::Action::Clean,
                tx
            )),
        ),
        command(
            "export-pdf",
            "File",
            "Export as PDF…",
            "file",
            "Export as PDF",
            "",
            guarded!(crate::export::note_pdf),
        ),
        command(
            "export-notes-pdf",
            "File",
            "Export Tabs as One PDF…",
            "file",
            "Export tabs as one PDF",
            "",
            guarded!(|s: &mut State, tx: &mut Tx| {
                let chosen = s.chosen_tabs(&s.tabs_to_link());
                crate::export::notes_pdf(s, chosen, tx);
            }),
        ),
        command(
            "export-workspace",
            "File",
            "Export Workspace to HTML…",
            "file",
            "Export workspace to HTML",
            "",
            guarded!(crate::export::workspace),
        ),
        command(
            "export-static-site",
            "File",
            "Export Workspace to Static Folder…",
            "file",
            "Export workspace to static folder",
            "",
            guarded!(crate::export::static_workspace),
        ),
        command(
            "history",
            "File",
            "History",
            "file",
            "Version history",
            "mod+g",
            guarded!(crate::backups::history_or_backups),
        ),
        command(
            "history-selection",
            "File",
            "History of selection",
            "file",
            "History of selection",
            "",
            guarded!(crate::history::show_selection),
        ),
        command(
            "quick-open",
            "File",
            "Quick Open…",
            "file",
            "Quick open…",
            "mod+p",
            palette::quick_open,
        )
        .once(),
        command(
            "save",
            "File",
            "Save",
            "file",
            "Save document",
            "mod+s",
            guarded!(State::save_active),
        ),
        command(
            "saveAs",
            "File",
            "Save As…",
            "file",
            "Save as…",
            "mod+shift+s",
            guarded!(State::save_active_as),
        ),
        command(
            "open-today",
            "File",
            "Open Today’s Daily Note",
            "file",
            "Open today’s daily note",
            "mod+d",
            guarded!(crate::daily::open_today),
        ),
        command(
            "close-tab",
            "File",
            "Close Tab",
            "file",
            "Close tab",
            "mod+w",
            guarded!(State::close_active),
        ),
        command(
            "reopen-tab",
            "File",
            "Reopen Closed Tab",
            "file",
            "Reopen closed tab",
            "mod+shift+t",
            guarded!(State::reopen_closed),
        ),
        command(
            "toggle-pin",
            "File",
            "Pin or Unpin Tab",
            "file",
            "Pin or unpin tab",
            "",
            guarded!(State::toggle_pinned),
        )
        .once(),
        command(
            "group-tabs",
            "File",
            "Group Tabs",
            "file",
            "Group the selected tabs",
            "",
            guarded!(State::group_picked),
        ),
        command(
            "toggle-group",
            "File",
            "Collapse or Expand Tab Group",
            "file",
            "Collapse or expand the tab group",
            "",
            guarded!(State::toggle_active_group),
        )
        .once(),
        command(
            "save-tabs-note",
            "File",
            "Save Tabs as Note…",
            "file",
            "Save tabs as a note",
            "",
            guarded!(State::save_tabs_as_note),
        ),
        command(
            "open-linked",
            "File",
            "Open Linked Notes",
            "file",
            "Open linked notes in tabs",
            "",
            guarded!(|s: &mut State, tx: &mut Tx| {
                let Some(i) = s.active_note() else { return };
                s.open_linked(s.note_links(i), false, tx);
            }),
        ),
        command(
            "switch-linked",
            "File",
            "Switch to Linked Notes",
            "file",
            "Switch tabs to linked notes",
            "",
            guarded!(|s: &mut State, tx: &mut Tx| {
                let Some(i) = s.active_note() else { return };
                s.open_linked(s.note_links(i), true, tx);
            }),
        ),
        command(
            "copy-wikilinks",
            "Edit",
            "Copy Tabs as Wikilinks",
            "edit",
            "Copy tabs as wikilinks",
            "",
            guarded!(State::copy_wikilinks),
        ),
        command(
            "find",
            "View",
            "Find in Document…",
            "edit",
            "Find in document",
            "mod+f",
            guarded!(|s: &mut State, tx: &mut Tx| {
                if s.ui.open {
                    crate::settings::find(s, tx);
                } else {
                    crate::editor_find::open(s, tx);
                }
            }),
        ),
        command(
            "replace",
            "View",
            "Find and Replace…",
            "edit",
            "Find and replace",
            "mod+alt+f",
            guarded!(crate::editor_find::open_replace),
        ),
        command(
            "normal",
            "View",
            "Normal View",
            "view",
            "Normal view",
            "mod+shift+[",
            guarded!(|s: &mut State, tx: &mut Tx| s.show_view(View::Normal, tx)),
        ),
        command(
            "side-by-side",
            "View",
            "Side-by-Side View",
            "view",
            "Side-by-side view",
            "mod+shift+\\",
            guarded!(|s: &mut State, tx: &mut Tx| s.show_view(View::Beside, tx)),
        ),
        command(
            "markdown",
            "View",
            "Source View",
            "view",
            "Source view",
            "mod+shift+]",
            guarded!(|s: &mut State, tx: &mut Tx| s.show_view(View::Source, tx)),
        ),
        command(
            "split-right",
            "View",
            "Split Right",
            "view",
            "Split right",
            "",
            guarded!(|s: &mut State, tx: &mut Tx| {
                if let Some(tab) = s.active {
                    s.split_right(tab, tx);
                }
            }),
        ),
        command(
            "focus-split-left",
            "View",
            "Focus Left Split",
            "view",
            "Focus left split",
            "mod+ctrl+left",
            guarded!(|s: &mut State, tx: &mut Tx| s.focus_split_side(crate::panes::Side::Left, tx)),
        ),
        command(
            "focus-split-right",
            "View",
            "Focus Right Split",
            "view",
            "Focus right split",
            "mod+ctrl+right",
            guarded!(|s: &mut State, tx: &mut Tx| s.focus_split_side(crate::panes::Side::Right, tx)),
        ),
        command(
            "close-split",
            "View",
            "Close Split",
            "view",
            "Close split",
            "",
            guarded!(State::close_split),
        ),
        command(
            "frontmatter.add",
            "Format",
            "Add Frontmatter",
            "edit",
            "Add frontmatter",
            "",
            guarded!(crate::frontmatter::add),
        ),
        format!(
            "format.bold",
            "Bold",
            "mod+b",
            Format::Inline("**", "StrongEmphasis")
        ),
        format!(
            "format.italic",
            "Italic",
            "mod+i",
            Format::Inline("*", "Emphasis")
        ),
        format!(
            "format.inline-code",
            "Inline Code",
            "mod+e",
            Format::Inline("`", "InlineCode")
        ),
        format!(
            "format.strikethrough",
            "Strikethrough",
            "mod+shift+x",
            Format::Inline("~~", "Strikethrough")
        ),
        format!(
            "format.bullet-list",
            "Bullet List",
            "mod+shift+8",
            Format::Bullets
        ),
        format!(
            "format.numbered-list",
            "Numbered List",
            "mod+shift+7",
            Format::Numbers
        ),
        format!(
            "format.checklist",
            "Checklist",
            "mod+shift+9",
            Format::Tasks
        ),
        format!(
            "format.cycle-task",
            "Cycle Task",
            "mod+l",
            Format::CycleTask
        ),
        format!("format.quote", "Quote", "mod+shift+b", Format::Quote),
        format!(
            "format.code-block",
            "Code Block",
            "mod+alt+c",
            Format::Fence
        ),
        format!(
            "format.paragraph",
            "Paragraph",
            "mod+alt+0",
            Format::Paragraph
        ),
        format!(
            "format.heading-1",
            "Heading 1",
            "mod+alt+1",
            Format::Heading(1)
        ),
        format!(
            "format.heading-2",
            "Heading 2",
            "mod+alt+2",
            Format::Heading(2)
        ),
        format!(
            "format.heading-3",
            "Heading 3",
            "mod+alt+3",
            Format::Heading(3)
        ),
        format!(
            "format.heading-4",
            "Heading 4",
            "mod+alt+4",
            Format::Heading(4)
        ),
        format!(
            "format.heading-5",
            "Heading 5",
            "mod+alt+5",
            Format::Heading(5)
        ),
        format!(
            "format.heading-6",
            "Heading 6",
            "mod+alt+6",
            Format::Heading(6)
        ),
        command(
            "show-tags",
            "View",
            "Tags",
            "view",
            "Show tags",
            "",
            guarded!(sidebar::show_tags),
        ),
        command(
            "show-files",
            "View",
            "File Explorer",
            "view",
            "Show file explorer",
            "mod+shift+e",
            guarded!(sidebar::show_workspace),
        ),
        command(
            "show-backups",
            "View",
            "Backups",
            "view",
            "Show backups",
            "",
            guarded!(crate::backups::show),
        ),
        command(
            "workspace-search",
            "View",
            "Search in Workspace…",
            "edit",
            "Search in workspace",
            "mod+shift+f",
            sidebar::show_search,
        )
        .once(),
        command(
            "show-backlinks",
            "View",
            "Toggle Backlinks",
            "view",
            "Toggle backlinks",
            "mod+;",
            crate::peek::toggle,
        )
        .once(),
        command(
            "toggle-sidebar",
            "View",
            "Toggle Sidebar",
            "view",
            "Toggle sidebar",
            "mod+/",
            guarded!(toggle_sidebar),
        )
        .once(),
        command(
            "toggle-right-sidebar",
            "View",
            "Toggle Right Sidebar",
            "view",
            "Toggle right sidebar",
            "",
            guarded!(sidebar::toggle_right),
        )
        .once(),
        command(
            "previous-tab",
            "View",
            "Previous Tab",
            "view",
            "Previous tab",
            "mod+alt+left",
            guarded!(|s: &mut State, tx: &mut Tx| s.cycle(-1, tx)),
        ),
        command(
            "next-tab",
            "View",
            "Next Tab",
            "view",
            "Next tab",
            "mod+alt+right",
            guarded!(|s: &mut State, tx: &mut Tx| s.cycle(1, tx)),
        ),
        command(
            "extend-tabs-left",
            "View",
            "Extend Tab Selection Left",
            "view",
            "Extend tab selection left",
            "mod+alt+shift+left",
            guarded!(|s: &mut State, tx: &mut Tx| s.extend_tabs(-1, tx)),
        ),
        command(
            "extend-tabs-right",
            "View",
            "Extend Tab Selection Right",
            "view",
            "Extend tab selection right",
            "mod+alt+shift+right",
            guarded!(|s: &mut State, tx: &mut Tx| s.extend_tabs(1, tx)),
        ),
        command(
            "toggle-word-count",
            "View",
            "Word Count",
            "view",
            "Word count",
            "mod+shift+c",
            guarded!(crate::status::toggle),
        )
        .once(),
        command(
            "toggle-zen",
            "View",
            "Toggle Zen Mode",
            "view",
            "Toggle zen mode",
            "",
            guarded!(State::toggle_zen),
        )
        .once(),
        command(
            "back",
            "View",
            "Go Back",
            "view",
            "Go back",
            "mod+[",
            guarded!(|s: &mut State, tx: &mut Tx| s.travel(-1, tx)),
        ),
        command(
            "forward",
            "View",
            "Go Forward",
            "view",
            "Go forward",
            "mod+]",
            guarded!(|s: &mut State, tx: &mut Tx| s.travel(1, tx)),
        ),
        command(
            "palette",
            "View",
            "Command Palette…",
            "app",
            "Command palette",
            "mod+k",
            palette::command_palette,
        )
        .once(),
        // In the menu and the palette only while an update is waiting. It is last, so leaving
        // it out of the menu moves no other command's place there.
        command(
            RESTART,
            "",
            "Restart to Update",
            "app",
            "Restart to update",
            "",
            guarded!(crate::update::restart),
        )
        .once(),
    ]
};

/// Every command, in menu order.
pub fn all() -> &'static [Command] {
    COMMANDS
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

/// The name of command `id`.
pub fn name(id: &str) -> Option<&'static str> {
    position(id).map(|i| COMMANDS[i].name)
}

/// Whether the config file may give command `id` these keys.
pub fn check_shortcut(id: &str, keys: &str) -> Result<(), String> {
    let Some(command) = position(id) else {
        return Err("There is no such command.".into());
    };
    if keys.is_empty() {
        return Ok(());
    }
    let Ok(shortcut) = keys.parse::<Shortcut>() else {
        return Err(format!("“{keys}” isn’t a shortcut."));
    };
    // As the recorder asks: a bare key would take it away from typing.
    let mut parts = keys.split('+');
    let key = parts.next_back().unwrap_or_default();
    let function = key.len() > 1 && key.starts_with(['f', 'F']);
    if !function && !parts.any(|part| !part.eq_ignore_ascii_case("shift")) {
        return Err(format!("“{keys}” needs ⌘, ⌃ or ⌥."));
    }
    match refusal(command, &shortcut)
        .as_ref()
        .and_then(refusal_message)
    {
        Some(why) => Err(why.into()),
        None => Ok(()),
    }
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
        Self::layered(overrides, &BTreeMap::new())
    }

    /// As [`Self::new`], where the shortcuts `config` sets keep theirs against any other.
    pub fn layered(
        overrides: &BTreeMap<String, String>,
        config: &BTreeMap<String, String>,
    ) -> Self {
        let mut chosen: Vec<Option<Slot>> = vec![None; COMMANDS.len()];
        let mut claimed: Vec<Shortcut> = Vec::new();
        // Chosen shortcuts win over defaults, as in Electron's `restoreHotkeys`. Among chosen
        // ones the earlier command keeps a duplicate, after those of the config file.
        for from_config in [true, false] {
            for (i, c) in COMMANDS.iter().enumerate() {
                if config.contains_key(c.id) != from_config {
                    continue;
                }
                let Some(key) = overrides.get(c.id) else {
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

    /// Whether a command has the chord `event` pressed.
    pub fn bound(&self, event: &KeyEvent, tx: &Tx) -> bool {
        self.find(event, tx).is_some()
    }

    fn find(&self, event: &KeyEvent, tx: &Tx) -> Option<usize> {
        self.slots.iter().position(|slot| {
            slot.chord
                .as_ref()
                .is_some_and(|chord| chord.matches_tx(event, tx))
        })
    }
}

fn position(id: &str) -> Option<usize> {
    COMMANDS.iter().position(|c| c.id == id)
}

/// The shortcut the command `id` answers to now, as keycaps run together.
pub fn keys(s: &State, id: &str) -> Option<String> {
    Some(s.ui.keymap.keycaps(position(id)?).concat()).filter(|keys| !keys.is_empty())
}

/// `label` with the shortcut command `id` has now, for a tooltip: `Quick open (⌘P)`.
pub fn with_shortcut(s: &State, label: &str, id: &str) -> String {
    let caps = position(id).map_or_else(Vec::new, |i| s.ui.keymap.keycaps(i));
    if caps.is_empty() {
        label.to_owned()
    } else {
        format!("{label} ({})", caps.concat())
    }
}

/// The keycaps of the shortcut command `id` has now, if it has one.
pub fn keybind(s: &State, id: &str, k: &Kit) -> Option<El> {
    let caps = s.ui.keymap.keycaps(position(id)?);
    let keys: Vec<&str> = caps.iter().map(String::as_str).collect();
    (!keys.is_empty()).then(|| Keybind::new(&keys).build(k))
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
    let id = COMMANDS[command].id;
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
pub fn menu(keymap: &Keymap, plain: bool, daily_notes: bool) -> Vec<MenuItem<State>> {
    menu_with(keymap, plain, daily_notes, false, false)
}

/// [`menu`], with what works on a selection enabled when there is one.
pub fn menu_with(
    keymap: &Keymap,
    plain: bool,
    daily_notes: bool,
    selection: bool,
    update: bool,
) -> Vec<MenuItem<State>> {
    COMMANDS
        .iter()
        .enumerate()
        .filter(|(_, c)| update || c.id != RESTART)
        .map(|(i, c)| {
            let mut item = MenuItem::new(c.label, c.run).enabled(c.enabled(daily_notes, selection));
            if let (Some(shortcut), false) = (keymap.shortcut(i), plain) {
                item = item.key_equivalent(shortcut.clone());
                // A menu action alone loses the original key event's repeat flag.
                // Note: Rune's macOS pre-menu monitor defers navigation keys on repeat; printable
                // equivalents still pass through AppKit before `menu_target_perform` defers them.
                if c.ignore_repeat {
                    item = item.keys_first();
                }
            }
            if c.menu.is_empty() {
                item
            } else {
                item.menu(c.menu)
            }
        })
        .collect()
}

/// Ctrl+Tab and Ctrl+Shift+Tab always cycle tabs beside the configurable shortcuts, unless
/// another command was given them (`commandForShortcut`).
fn fallback(event: &KeyEvent) -> Option<usize> {
    let ctrl = Mods {
        shift: event.mods.shift,
        ..Mods::CTRL
    };
    if event.key != Key::Tab || event.mods != ctrl {
        return None;
    }
    position(if event.mods.shift {
        "previous-tab"
    } else {
        "next-tab"
    })
}

/// Shift+Enter with the caret in a link follows it, in both views.
fn follow_link(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let shift_enter = event.key == Key::Enter && event.mods == Mods::SHIFT;
    if !shift_enter || s.modal() || s.ui.open || !tx.focus_within(s.editor()) {
        return false;
    }
    s.active_note()
        .is_some_and(|i| crate::preview::follow(s, i, tx))
}

/// The shortcuts chosen in Electron Hibi, from its `hotkeys.json`, as overrides of these
/// defaults. Shortcuts for commands native doesn't have, or that it can't use, are left out.
pub fn from_electron(json: &str) -> BTreeMap<String, String> {
    let mut overrides = BTreeMap::new();
    let Ok(serde_json::Value::Object(saved)) = serde_json::from_str(json) else {
        return overrides;
    };
    for (i, c) in COMMANDS.iter().enumerate() {
        let Some(keys) = saved.get(c.id).and_then(serde_json::Value::as_str) else {
            continue;
        };
        if keys.is_empty() {
            rebind(&mut overrides, i, None);
            continue;
        }
        let keys: Vec<&str> = keys
            .split('+')
            .map(|key| match key {
                "meta" => "mod",
                key => key.strip_prefix("arrow").unwrap_or(key),
            })
            .collect();
        if let Ok(shortcut) = keys.join("+").parse::<Shortcut>()
            && refusal(i, &shortcut).is_none()
        {
            rebind(&mut overrides, i, Some(&shortcut));
        }
    }
    overrides
}

pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    // A recorder is waiting for a chord, which must not run the command it names.
    if s.ui.recording() {
        return false;
    }
    if s.history.open() {
        return crate::history::on_key(s, event, tx);
    }
    if event.key == Key::Escape
        && event.mods == Mods::NONE
        && !s.modal()
        && !s.ui.open
        && s.escape_picked()
    {
        return true;
    }
    if crate::settings::on_key(s, event, tx)
        || crate::editor_find::on_key(s, event, tx)
        || crate::modes::key(s, event, tx)
        || crate::slash::on_key(s, event, tx)
        || crate::wiki_menu::on_key(s, event, tx)
        || crate::daily::menu::on_key(s, event, tx)
        || crate::explorer::on_key(s, event, tx)
    {
        return true;
    }
    let found = s.ui.keymap.find(event, tx).or_else(|| fallback(event));
    let Some(i) = found else {
        return follow_link(s, event, tx) || crate::editing::on_key(s, event, tx);
    };
    if tx.key_repeat() && COMMANDS[i].ignore_repeat {
        return true;
    }
    // Over the palette, ⌘W closes the tab of the row that is selected.
    if COMMANDS[i].id == "close-tab" && s.palette.is_open() {
        crate::palette::close_selected(s, tx);
        return true;
    }
    if COMMANDS[i].menu == "Format" && !tx.focus_within(s.editor()) {
        return false;
    }
    (COMMANDS[i].run)(s, tx);
    true
}
