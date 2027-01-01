//! The values settings take, and the general ones in effect.

use std::collections::BTreeMap;
use std::path::PathBuf;

use hibi_theme::Mode;

/// The dark colorscheme Hibi starts with.
pub const DEFAULT_DARK: &str = "catppuccin-frappe";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Autosave {
    pub enabled: bool,
    /// Seconds after the last edit, one of [`Self::DELAYS`].
    pub delay: u64,
}

impl Autosave {
    pub const DELAYS: [u64; 5] = [1, 2, 5, 10, 30];
}

impl Default for Autosave {
    fn default() -> Self {
        Self {
            enabled: true,
            delay: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Indent {
    #[default]
    Tab,
    Two,
    Four,
}

impl Indent {
    pub const ALL: [Self; 3] = [Self::Tab, Self::Two, Self::Four];

    pub fn text(self) -> &'static str {
        match self {
            Self::Tab => "\t",
            Self::Two => "  ",
            Self::Four => "    ",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tab => "Tabs",
            Self::Two => "2 spaces",
            Self::Four => "4 spaces",
        }
    }
}

/// Which keys edit a note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keybindings {
    #[default]
    Standard,
    Vim,
    Helix,
}

impl Keybindings {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Vim, Self::Helix];

    /// The name kept in preferences.
    pub fn id(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Vim => "vim",
            Self::Helix => "helix",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|keys| keys.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Vim => "Vim",
            Self::Helix => "Helix",
        }
    }
}

/// How a note shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Normal,
    /// The source and the formatted text next to each other.
    Beside,
    Source,
}

impl View {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Beside, Self::Source];

    /// Electron's name for the view, kept in `settings.json` and used as its command's id.
    pub fn id(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Beside => "side-by-side",
            Self::Source => "markdown",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|view| view.id() == id)
    }
}

/// How notes look and behave while editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Editor {
    pub spell_check: bool,
    /// Show the inline editable page title above Markdown notes.
    pub inline_title: bool,
    /// Show Markdown syntax on the line being edited in the formatted view.
    pub markers: bool,
    pub formatting_toolbar: bool,
    pub slash_commands: bool,
    pub keys: Keybindings,
    /// Vim and Helix: start new buffers in insert mode.
    pub start_in_insert: bool,
    /// Vim and Helix: show the mode in the status bar.
    pub mode_status: bool,
    pub keep_undo: bool,
    /// How notes open.
    pub view: View,
    /// The panes of Side-by-side view scroll together.
    pub sync_scroll: bool,
    /// The cursor fades instead of blinking.
    pub smooth_cursor: bool,
    /// Tab indents. Off, it moves the keyboard to the next control.
    pub tab_indents: bool,
    /// What Tab inserts in a note with no indented lines yet.
    pub indent: Indent,
    /// Points of space beside the text, a multiple of 4 up to [`Self::MAX_PADDING`].
    pub padding: u64,
    /// The most tabs kept open before the ones used longest ago close. 0 is no limit.
    pub tab_limit: u64,
}

impl Editor {
    pub const TAB_LIMITS: [u64; 4] = [0, 5, 10, 20];
    pub const MAX_PADDING: u64 = 96;
    pub const DEFAULT_PADDING: u64 = hibi_theme::metrics::EDITOR_PADDING as u64;
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            spell_check: true,
            inline_title: true,
            markers: true,
            formatting_toolbar: true,
            slash_commands: true,
            keys: Keybindings::Standard,
            start_in_insert: false,
            mode_status: true,
            keep_undo: true,
            view: View::Normal,
            sync_scroll: true,
            smooth_cursor: false,
            tab_indents: true,
            indent: Indent::default(),
            padding: Self::DEFAULT_PADDING,
            tab_limit: 0,
        }
    }
}

/// The recovery copies of unsaved text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recovery {
    pub keep: bool,
    /// Days a copy nobody claimed stays after it was first offered; 0 keeps it until the size
    /// limit needs the room.
    pub days: u64,
    pub megabytes: u64,
    pub open_at_launch: bool,
}

impl Recovery {
    pub const DAYS: [u64; 6] = [7, 14, 30, 90, 365, 0];
    pub const MEGABYTES: [u64; 5] = [128, 256, 512, 1024, 4096];
}

impl Default for Recovery {
    fn default() -> Self {
        Self {
            keep: true,
            days: 30,
            megabytes: 512,
            open_at_launch: false,
        }
    }
}

/// A name and address for the commits a backup makes, written `Name <email>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Committer {
    pub name: String,
    pub email: String,
}

impl Committer {
    pub fn parse(text: &str) -> Option<Self> {
        let (name, rest) = text.trim().split_once('<')?;
        let (name, email) = (name.trim(), rest.strip_suffix('>')?.trim());
        let fine = |part: &str| !part.is_empty() && !part.contains(['<', '>', '\n', '\r', '\0']);
        (fine(name) && fine(email)).then(|| Self {
            name: name.into(),
            email: email.into(),
        })
    }
}

/// The general settings in effect. Each is a field, and a row of [`super::table`].
#[derive(Clone, Debug, PartialEq)]
pub struct Values {
    pub mode: Mode,
    pub light: String,
    pub dark: String,
    /// Shortcut overrides by Electron command id. An empty value means unassigned; a missing id
    /// uses the command's default. Values are Rune shortcut strings such as `super+slash`.
    pub hotkeys: BTreeMap<String, String>,
    pub autosave: Autosave,
    pub recovery: Recovery,
    pub editor: Editor,
    /// List files of every type in the sidebar, not only notes.
    pub all_files: bool,
    /// The `typst` command to run. Without a choice, Hibi looks for it.
    pub typst: Option<PathBuf>,
    pub tectonic: Option<PathBuf>,
    pub pandoc: Option<PathBuf>,
    /// Show the status bar under the note.
    pub status_bar: bool,
    /// Outline the control that has keyboard focus.
    pub focus_outlines: bool,
    /// Show interface chrome in lowercase while keeping note content verbatim.
    pub lowercase_ui: bool,
    /// Hide the `.md` extension on Markdown files in tabs and sidebars.
    pub hide_md_extensions: bool,
    /// Hide the file icon on Markdown files in tabs and sidebars.
    pub hide_md_icons: bool,
    /// Reopen the most recent workspace at launch.
    pub reopen_workspace: bool,
    /// Who backups commit as, as `Name <email>`. Without one, each repository's own.
    pub committer: Option<String>,
    /// Saved width of the left sidebar, or `None` for the default width.
    pub sidebar_width: Option<u32>,
    /// Saved width of the right sidebar, or `None` for the default width.
    pub right_sidebar_width: Option<u32>,
    /// Electron Hibi's shortcuts have been looked for.
    pub imported_electron_hotkeys: bool,
    /// Two versions have been compared in History, so it needn't say how.
    pub history_compared: bool,
}

impl Default for Values {
    fn default() -> Self {
        Self {
            mode: Mode::System,
            light: hibi_theme::DEFAULT_LIGHT.into(),
            dark: DEFAULT_DARK.into(),
            hotkeys: BTreeMap::new(),
            autosave: Autosave::default(),
            recovery: Recovery::default(),
            editor: Editor::default(),
            all_files: true,
            typst: None,
            tectonic: None,
            pandoc: None,
            status_bar: true,
            focus_outlines: true,
            lowercase_ui: false,
            hide_md_extensions: true,
            hide_md_icons: true,
            reopen_workspace: true,
            committer: None,
            sidebar_width: None,
            right_sidebar_width: None,
            imported_electron_hotkeys: false,
            history_compared: false,
        }
    }
}
