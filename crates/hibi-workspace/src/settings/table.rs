//! One table of every setting: its JSON key, what it accepts, what it says it does, what it
//! travels with and who may set it. Reading, writing, checking `config.json` and
//! `nix/options.json` all come from here, so a new setting is one row and its field.

use std::path::PathBuf;

use hibi_theme::{Appearance, Mode, colorscheme_for};
use serde_json::{Map, Value};

use super::values::{Committer, Indent, Keybindings, Recovery, Values, View};
use super::{Autosave, Editor};

/// What a value may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    /// One of these strings.
    Choice(&'static [&'static str]),
    /// One of these integers.
    OneOf(&'static [u64]),
    /// An integer from the first through the second.
    Range(u64, u64),
    /// The id of a bundled colorscheme of this appearance.
    Scheme(Appearance),
    /// A string that isn't empty.
    Text,
    /// The path of a program.
    Path,
    /// `Name <email>`.
    Committer,
    /// Shortcuts by command id.
    Hotkeys,
}

impl Kind {
    pub fn accepts(self, value: &Value) -> bool {
        let text = value.as_str();
        match self {
            Self::Bool => value.is_boolean(),
            Self::Choice(choices) => text.is_some_and(|text| choices.contains(&text)),
            Self::OneOf(numbers) => value.as_u64().is_some_and(|n| numbers.contains(&n)),
            Self::Range(low, high) => value.as_u64().is_some_and(|n| (low..=high).contains(&n)),
            Self::Scheme(appearance) => {
                text.is_some_and(|id| colorscheme_for(appearance, id).is_some())
            }
            Self::Text | Self::Path => text.is_some_and(|text| !text.is_empty()),
            Self::Committer => text.is_some_and(|text| Committer::parse(text).is_some()),
            Self::Hotkeys => value.is_object(),
        }
    }
}

/// What a choice is about, and so where it can follow you.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Travel {
    /// Every Mac this person uses.
    Person,
    /// The folder, and everyone who clones it.
    Folder,
    /// This Mac only: a program's path, or something that acts from here.
    Mac,
}

/// How a setting is kept in JSON. `C` tells apart two ways of keeping one type.
pub trait Stored<C = ()>: Sized {
    fn read(value: &Value) -> Option<Self>;
    /// `Null` for a value that is only ever left out.
    fn write(&self) -> Value;
}

macro_rules! stored {
    ($type:ty, $read:expr, $write:expr) => {
        impl Stored for $type {
            fn read(value: &Value) -> Option<Self> {
                let read: fn(&Value) -> Option<Self> = $read;
                read(value)
            }

            fn write(&self) -> Value {
                let write: fn(&Self) -> Value = $write;
                write(self)
            }
        }
    };
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

stored!(bool, |v| v.as_bool(), |it| (*it).into());
stored!(u64, |v| v.as_u64(), |it| (*it).into());
stored!(String, |v| text(v).map(Into::into), |it| it.clone().into());
stored!(Mode, |v| v.as_str().and_then(Mode::parse), |it| it
    .id()
    .into());
stored!(View, |v| v.as_str().and_then(View::from_id), |it| it
    .id()
    .into());
stored!(
    Keybindings,
    |v| v.as_str().and_then(Keybindings::from_id),
    |it| { it.id().into() }
);
stored!(
    Indent,
    |v| Indent::ALL
        .into_iter()
        .find(|i| v.as_str() == Some(i.text())),
    |it| it.text().into()
);
stored!(
    Option<u32>,
    |v| {
        let n = v.as_u64().and_then(|n| u32::try_from(n).ok());
        n.filter(|&n| n > 0).map(Some)
    },
    |it| it.map_or(Value::Null, Value::from)
);
stored!(Option<String>, |v| text(v).map(|s| Some(s.into())), |it| it
    .clone()
    .map_or(Value::Null, Value::from));
stored!(Option<PathBuf>, |v| text(v).map(|s| Some(s.into())), |it| {
    it.as_ref()
        .map_or(Value::Null, |path| path.to_string_lossy().into())
});
stored!(
    Option<Keybindings>,
    |v| v.as_str().and_then(Keybindings::from_id).map(Some),
    |it| it.map_or(Value::Null, |keys| keys.id().into())
);

/// `displayMath` names the engine, and only Typst is ever written.
pub struct TypstMath;

impl Stored<TypstMath> for bool {
    fn read(value: &Value) -> Option<Self> {
        Some(value.as_str()? == "typst")
    }

    fn write(&self) -> Value {
        if *self { "typst".into() } else { Value::Null }
    }
}

/// One setting.
#[derive(Debug)]
pub struct Setting {
    /// `group.name` for a general setting; the name alone for a workspace's.
    pub key: &'static str,
    pub kind: Kind,
    pub travel: Travel,
    /// A folder's own file may set it. Never for what can run a program, send notes somewhere
    /// or name who commits.
    pub folder: bool,
    /// Hibi remembers it by itself. It isn't a choice, so it lives in `state.json`.
    pub state: bool,
    pub description: &'static str,
}

/// A general setting with its field in [`Values`].
pub struct General {
    pub setting: Setting,
    read: fn(&mut Values, &Value),
    write: fn(&Values) -> Value,
    reset: fn(&mut Values),
}

impl General {
    /// Takes `value` if it is one the setting accepts.
    pub fn read(&self, values: &mut Values, value: &Value) {
        if self.setting.kind.accepts(value) {
            (self.read)(values, value);
        }
    }

    /// As [`Self::read`] for a value Settings kept, where `Null` is the default.
    pub fn restore(&self, values: &mut Values, value: &Value) {
        if value.is_null() {
            (self.reset)(values);
        } else {
            self.read(values, value);
        }
    }

    /// The JSON for the value in `values`, `Null` when it is left out.
    pub fn write(&self, values: &Values) -> Value {
        (self.write)(values)
    }

    /// The group and name within it.
    pub fn path(&self) -> (&'static str, &'static str) {
        let key = self.setting.key;
        key.split_once('.').unwrap_or(("", key))
    }
}

macro_rules! general {
    ($($key:literal => $($field:ident).+ : $kind:expr, $travel:ident $(, $state:ident)?, $about:literal;)*) => {
        &[$(General {
            setting: Setting {
                key: $key,
                kind: $kind,
                travel: Travel::$travel,
                folder: false,
                state: general!(@state $($state)?),
                description: $about,
            },
            read: |values, value| {
                if let Some(read) = Stored::<()>::read(value) {
                    values.$($field).+ = read;
                }
            },
            write: |values| Stored::<()>::write(&values.$($field).+),
            reset: |values| values.$($field).+ = Values::default().$($field).+,
        }),*]
    };
    (@state) => { false };
    (@state state) => { true };
}

const MODES: &[&str] = &["system", "light", "dark"];
const KEYS: &[&str] = &["standard", "vim", "helix"];
const VIEWS: &[&str] = &["normal", "side-by-side", "markdown"];
const INDENTS: &[&str] = &["\t", "  ", "    "];
const SIDEBAR: Kind = Kind::Range(152, 480);

/// Every general setting but the shortcuts, which merge command by command: [`HOTKEYS`].
pub static GENERAL: &[General] = general! {
    "colorscheme.mode" => mode: Kind::Choice(MODES), Person,
        "Light, dark, or the same as macOS.";
    "colorscheme.light" => light: Kind::Scheme(Appearance::Light), Person,
        "The colorscheme used when light.";
    "colorscheme.dark" => dark: Kind::Scheme(Appearance::Dark), Person,
        "The colorscheme used when dark.";
    "autosave.enabled" => autosave.enabled: Kind::Bool, Person,
        "Save notes as you write.";
    "autosave.delay" => autosave.delay: Kind::OneOf(&Autosave::DELAYS), Person,
        "Seconds after the last edit before a note is saved.";
    "recovery.keep" => recovery.keep: Kind::Bool, Person,
        "Keep a copy of unsaved text in case Hibi quits unexpectedly.";
    "recovery.days" => recovery.days: Kind::OneOf(&Recovery::DAYS), Person,
        "Days an unclaimed copy is kept. 0 keeps it until the space is needed.";
    "recovery.megabytes" => recovery.megabytes: Kind::OneOf(&Recovery::MEGABYTES), Person,
        "The most space recovery copies may take, in megabytes.";
    "recovery.openAtLaunch" => recovery.open_at_launch: Kind::Bool, Person,
        "Open recovered text at launch without asking.";
    "startup.reopenWorkspace" => reopen_workspace: Kind::Bool, Person,
        "Open the last workspace at launch.";
    "editor.spellCheck" => editor.spell_check: Kind::Bool, Person,
        "Underline misspelled words.";
    "editor.inlineTitle" => editor.inline_title: Kind::Bool, Person,
        "Show a note's title above it, where it can be renamed.";
    "editor.markdownMarkers" => editor.markers: Kind::Bool, Person,
        "Show Markdown syntax on the line being edited.";
    "editor.formattingToolbar" => editor.formatting_toolbar: Kind::Bool, Person,
        "Show formatting buttons over selected text.";
    "editor.slashCommands" => editor.slash_commands: Kind::Bool, Person,
        "Typing / offers things to insert.";
    "editor.keybindings" => editor.keys: Kind::Choice(KEYS), Person,
        "The keys that edit a note.";
    "editor.vimStartInInsert" => editor.start_in_insert: Kind::Bool, Person,
        "With Vim or Helix, open notes in insert mode.";
    "editor.vimStatus" => editor.mode_status: Kind::Bool, Person,
        "With Vim or Helix, show the mode in the status bar.";
    "editor.keepUndoHistory" => editor.keep_undo: Kind::Bool, Person,
        "Keep undo history after Hibi quits.";
    "editor.defaultView" => editor.view: Kind::Choice(VIEWS), Person,
        "How notes open.";
    "editor.syncPreviewScrolling" => editor.sync_scroll: Kind::Bool, Person,
        "Scroll both sides of Side-by-side view together.";
    "editor.smoothCursor" => editor.smooth_cursor: Kind::Bool, Person,
        "Fade the cursor instead of blinking it.";
    "editor.tabIndents" => editor.tab_indents: Kind::Bool, Person,
        "Tab indents. Off, it moves to the next control.";
    "editor.indent" => editor.indent: Kind::Choice(INDENTS), Person,
        "What Tab inserts in a note with no indentation yet.";
    "editor.padding" => editor.padding: Kind::Range(0, Editor::MAX_PADDING), Person,
        "Points of space beside the text.";
    "editor.tabLimit" => editor.tab_limit: Kind::OneOf(&Editor::TAB_LIMITS), Person,
        "The most tabs kept open. 0 is no limit.";
    "workspace.showAllFiles" => all_files: Kind::Bool, Person,
        "List every file in the sidebar, not only notes.";
    "tools.typst" => typst: Kind::Path, Mac,
        "The typst program to run.";
    "tools.tectonic" => tectonic: Kind::Path, Mac,
        "The tectonic program to run.";
    "tools.pandoc" => pandoc: Kind::Path, Mac,
        "The pandoc program to run.";
    "window.statusBar" => status_bar: Kind::Bool, Person,
        "Show the status bar.";
    "window.focusOutlines" => focus_outlines: Kind::Bool, Person,
        "Outline the control that has keyboard focus.";
    "window.lowercaseUi" => lowercase_ui: Kind::Bool, Person,
        "Write the interface in lowercase. Notes stay as written.";
    "window.hideMdExtensions" => hide_md_extensions: Kind::Bool, Person,
        "Leave .md off file names.";
    "window.hideMdIcons" => hide_md_icons: Kind::Bool, Person,
        "Leave the icon off Markdown files.";
    "backups.committer" => committer: Kind::Committer, Person,
        "The name and email backups commit with.";
    "window.sidebarWidth" => sidebar_width: SIDEBAR, Mac, state,
        "The width of the left sidebar.";
    "window.rightSidebarWidth" => right_sidebar_width: SIDEBAR, Mac, state,
        "The width of the right sidebar.";
    "importedElectronHotkeys" => imported_electron_hotkeys: Kind::Bool, Mac, state,
        "Electron Hibi's shortcuts have been looked for.";
    "history.hasCompared" => history_compared: Kind::Bool, Mac, state,
        "Two versions have been compared in History.";
};

/// The shortcuts, one entry per command.
pub static HOTKEYS: Setting = Setting {
    key: "hotkeys",
    kind: Kind::Hotkeys,
    travel: Travel::Person,
    folder: false,
    state: false,
    description: "Shortcuts by command. An empty string leaves a command without one.",
};

/// The general setting kept under `key`.
pub fn general(key: &str) -> Option<&'static General> {
    GENERAL.iter().find(|row| row.setting.key == key)
}

/// The workspace setting named `key`.
pub fn workspace(key: &str) -> Option<&'static Setting> {
    WORKSPACE.iter().find(|row| row.key == key)
}

/// Declares a workspace's settings. A new one is one line: its field, default and JSON key, what
/// it accepts and what it does. `folder` settings are kept in the workspace, `mac` ones here.
macro_rules! settings {
    (
        folder { $($(#[$a:meta])* $shared:ident: $st:ty = $sd:expr, $sk:literal $(as $sc:ty)?, $sn:expr, $sh:literal;)* }
        mac { $($(#[$b:meta])* $local:ident: $lt:ty = $ld:expr, $lk:literal, $ln:expr, $lh:literal;)* }
    ) => {
        /// Per-workspace optional overrides.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct WorkspacePrefs {
            $($(#[$a])* pub $shared: $st,)*
            $($(#[$b])* pub $local: $lt,)*
        }

        impl Default for WorkspacePrefs {
            fn default() -> Self {
                Self { $($shared: $sd,)* $($local: $ld,)* }
            }
        }

        /// Every workspace setting.
        pub static WORKSPACE: &[Setting] = &[
            $(Setting {
                key: $sk, kind: $sn, travel: Travel::Folder, folder: true, state: false,
                description: $sh,
            },)*
            $(Setting {
                key: $lk, kind: $ln, travel: Travel::Mac, folder: false, state: false,
                description: $lh,
            },)*
        ];

        impl WorkspacePrefs {
            /// The settings in a map of JSON keys; what is missing or unreadable is default.
            pub(super) fn decode(map: &Map<String, Value>) -> Self {
                let default = Self::default();
                Self {
                    $($shared: map
                        .get($sk)
                        .and_then(<$st as Stored<$($sc)?>>::read)
                        .unwrap_or(default.$shared),)*
                    $($local: map
                        .get($lk)
                        .and_then(<$lt as Stored>::read)
                        .unwrap_or(default.$local),)*
                }
            }

            /// Each setting's key with its JSON, `Null` when it is left out.
            pub fn encode(&self) -> Vec<(&'static str, Value)> {
                vec![
                    $(($sk, <$st as Stored<$($sc)?>>::write(&self.$shared)),)*
                    $(($lk, <$lt as Stored>::write(&self.$local)),)*
                ]
            }
        }
    };
}

settings! {
    folder {
        keys: Option<Keybindings> = None, "keybindings", Kind::Choice(KEYS),
            "The keys that edit notes in this workspace.";
        typst_display_math: bool = false, "displayMath" as TypstMath, Kind::Choice(&["latex", "typst"]),
            "What `$$` math is written in.";
        /// Auto-detect and offer `justfile` recipes for this workspace.
        justfile_enabled: bool = true, "justfileEnabled", Kind::Bool,
            "Offer the recipes of the workspace's justfile.";
        build_recipe: Option<String> = None, "buildRecipe", Kind::Text,
            "The justfile recipe Build runs.";
        export_recipe: Option<String> = None, "exportRecipe", Kind::Text,
            "The justfile recipe Export runs.";
        clean_recipe: Option<String> = None, "cleanRecipe", Kind::Text,
            "The justfile recipe Clean runs.";
        /// `@` links to daily notes and Open today's daily note.
        daily_notes: bool = false, "dailyNotes", Kind::Bool,
            "A note for each day, and @ links to it.";
        /// Today's note lists the notes changed today. Only with daily notes on.
        daily_log: bool = false, "dailyLog", Kind::Bool,
            "Daily notes list the notes changed that day.";
    }
    mac {
        typst: Option<PathBuf> = None, "typst", Kind::Path,
            "The typst program this workspace runs.";
        tectonic: Option<PathBuf> = None, "tectonic", Kind::Path,
            "The tectonic program this workspace runs.";
        /// Git backups. All of them are about this Mac: a cloned folder must not start
        /// pushing.
        backups: bool = false, "backups", Kind::Bool,
            "Commit and push this workspace's changes with Git.";
        /// Minutes between runs, when it isn't 30.
        backup_minutes: Option<u32> = None, "backupMinutes", Kind::Range(1, 10080),
            "Minutes between backups. 30 when unset.";
        /// A launchd job backs it up while the app isn't running.
        backups_when_closed: bool = false, "backupsWhenClosed", Kind::Bool,
            "Keep backing this workspace up when Hibi is closed.";
    }
}

impl WorkspacePrefs {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
