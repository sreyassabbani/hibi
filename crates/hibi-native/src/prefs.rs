//! Preferences saved in `~/Library/Application Support/Hibi Native/preferences.json`.
//!
//! The file is a JSON object. This module owns the keys named below and keeps every other key
//! exactly as it found it, so other features can add their own without losing each other's data.
//! Tests never touch the real file: [`Prefs::default_path`] is `None` under `cfg(test)`, and a
//! test passes its own temporary path to [`Prefs::load`].

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hibi_theme::{Appearance, Colorscheme, Mode, colorscheme, colorscheme_for};
use serde_json::{Map, Value};

use crate::{DEFAULT_THEME, panes::View};

const KEY: &str = "colorscheme";
const HOTKEYS: &str = "hotkeys";
const AUTOSAVE: &str = "autosave";
const STARTUP: &str = "startup";
const RECOVERY: &str = "recovery";
const EDITOR: &str = "editor";
const WINDOW: &str = "window";
const WORKSPACE: &str = "workspace";
const WORKSPACES: &str = "workspaces";
const TOOLS: &str = "tools";
const ELECTRON: &str = "importedElectronHotkeys";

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
}

impl Editor {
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
        }
    }
}

/// Per-workspace optional overrides, stored in `preferences.json` keyed by canonical path so
/// repositories stay free of dotfiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspacePrefs {
    pub keys: Option<Keybindings>,
    pub typst_display_math: bool,
    pub typst: Option<PathBuf>,
    pub tectonic: Option<PathBuf>,
    /// Auto-detect and offer `justfile` recipes for this workspace.
    pub justfile_enabled: bool,
    pub build_recipe: Option<String>,
    pub export_recipe: Option<String>,
    pub clean_recipe: Option<String>,
    /// `@` links to daily notes and Open today's note.
    pub daily_notes: bool,
    /// Today's note lists the notes changed today. Only with daily notes on.
    pub daily_log: bool,
}

impl Default for WorkspacePrefs {
    fn default() -> Self {
        Self {
            keys: None,
            typst_display_math: false,
            typst: None,
            tectonic: None,
            justfile_enabled: true,
            build_recipe: None,
            export_recipe: None,
            clean_recipe: None,
            daily_notes: false,
            daily_log: false,
        }
    }
}

impl WorkspacePrefs {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub fn workspace_key(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    path: Option<PathBuf>,
    /// The whole file, so keys this module doesn't own survive a save.
    root: Map<String, Value>,
    pub mode: Mode,
    pub light: String,
    pub dark: String,
    /// Shortcut overrides by Electron command id. An empty value means unassigned; a missing id
    /// uses the command's default. Values are Rune shortcut strings such as `super+slash`.
    pub hotkeys: BTreeMap<String, String>,
    pub autosave: Autosave,
    pub recovery: crate::recovery::Settings,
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
    /// Saved width of the left sidebar, or `None` for the default width.
    pub sidebar_width: Option<u32>,
    /// Saved width of the right sidebar, or `None` for the default width.
    pub right_sidebar_width: Option<u32>,
    /// Per-workspace overrides keyed by canonical workspace path.
    pub workspaces: BTreeMap<String, WorkspacePrefs>,
}

fn default_id(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::Light => hibi_theme::DEFAULT_LIGHT,
        Appearance::Dark => DEFAULT_THEME,
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            path: None,
            root: Map::new(),
            mode: Mode::System,
            light: default_id(Appearance::Light).into(),
            dark: default_id(Appearance::Dark).into(),
            hotkeys: BTreeMap::new(),
            autosave: Autosave::default(),
            recovery: Default::default(),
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
            sidebar_width: None,
            right_sidebar_width: None,
            workspaces: BTreeMap::new(),
        }
    }
}

impl Prefs {
    /// `HIBI_PREFS` names a file for captures and manual runs. Otherwise the file lives in the
    /// macOS Application Support folder. Unit tests get no path at all.
    pub fn default_path() -> Option<PathBuf> {
        if cfg!(test) {
            return None;
        }
        if let Some(path) = std::env::var_os("HIBI_PREFS") {
            return Some(path.into());
        }
        hibi_workspace::Recents::default_directory().map(|dir| dir.join("preferences.json"))
    }

    /// Reads the file at `path`. A missing, unreadable or malformed file gives the defaults, and a
    /// malformed one is moved aside so the next save doesn't silently destroy it.
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut prefs = Self {
            path,
            ..Self::default()
        };
        let Some(path) = &prefs.path else {
            return prefs;
        };
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => {
                prefs.autosave.enabled = err.kind() == io::ErrorKind::NotFound
                    && !path.with_extension("json.bad").exists();
                return prefs;
            }
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(root)) => prefs.root = root,
            _ => {
                let _ = fs::rename(path, path.with_extension("json.bad"));
                prefs.autosave.enabled = false;
                return prefs;
            }
        }
        if let Some(autosave) = prefs.root.get(AUTOSAVE) {
            prefs.autosave.enabled = autosave.get("enabled").and_then(Value::as_bool) == Some(true);
            if let Some(delay) = autosave
                .get("delay")
                .and_then(Value::as_u64)
                .filter(|delay| Autosave::DELAYS.contains(delay))
            {
                prefs.autosave.delay = delay;
            }
        }
        if let Some(Value::Object(table)) = prefs.root.get(KEY) {
            let text = |name: &str| table.get(name).and_then(Value::as_str);
            if let Some(mode) = text("mode").and_then(Mode::parse) {
                prefs.mode = mode;
            }
            for (appearance, field) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
                if let Some(id) = text(field).filter(|id| colorscheme_for(appearance, id).is_some())
                {
                    match appearance {
                        Appearance::Light => prefs.light = id.into(),
                        Appearance::Dark => prefs.dark = id.into(),
                    }
                }
            }
        }
        if let Some(Value::Object(table)) = prefs.root.get(HOTKEYS) {
            prefs.hotkeys = table
                .iter()
                .filter_map(|(id, v)| Some((id.clone(), v.as_str()?.to_owned())))
                .filter(|(_, v)| v.len() <= 60)
                .collect();
        }
        if let Some(on) = prefs
            .root
            .get(STARTUP)
            .and_then(|t| t.get("reopenWorkspace"))
            .and_then(Value::as_bool)
        {
            prefs.reopen_workspace = on;
        }
        let flag = |table: &str, key: &str, default: bool| {
            let value = prefs.root.get(table).and_then(|t| t.get(key));
            value.and_then(Value::as_bool).unwrap_or(default)
        };
        let defaults = Editor::default();
        let editor = Editor {
            spell_check: flag(EDITOR, "spellCheck", defaults.spell_check),
            inline_title: flag(EDITOR, "inlineTitle", defaults.inline_title),
            markers: flag(EDITOR, "markdownMarkers", defaults.markers),
            formatting_toolbar: flag(EDITOR, "formattingToolbar", defaults.formatting_toolbar),
            slash_commands: flag(EDITOR, "slashCommands", defaults.slash_commands),
            keys: prefs
                .root
                .get(EDITOR)
                .and_then(|t| t.get("keybindings"))
                .and_then(Value::as_str)
                .and_then(Keybindings::from_id)
                // How it was kept when Vim was the only choice.
                .or(flag(EDITOR, "vim", false).then_some(Keybindings::Vim))
                .unwrap_or_default(),
            start_in_insert: flag(EDITOR, "vimStartInInsert", defaults.start_in_insert),
            mode_status: flag(EDITOR, "vimStatus", defaults.mode_status),
            keep_undo: flag(EDITOR, "keepUndoHistory", defaults.keep_undo),
            view: prefs
                .root
                .get(EDITOR)
                .and_then(|t| t.get("defaultView"))
                .and_then(Value::as_str)
                .and_then(View::from_id)
                // How it was kept before Side-by-side view.
                .or(flag(EDITOR, "sourceView", false).then_some(View::Source))
                .unwrap_or_default(),
            sync_scroll: flag(EDITOR, "syncPreviewScrolling", defaults.sync_scroll),
            smooth_cursor: flag(EDITOR, "smoothCursor", defaults.smooth_cursor),
            tab_indents: flag(EDITOR, "tabIndents", defaults.tab_indents),
            indent: prefs
                .root
                .get(EDITOR)
                .and_then(|t| t.get("indent"))
                .and_then(Value::as_str)
                .and_then(|text| Indent::ALL.into_iter().find(|i| i.text() == text))
                .unwrap_or_default(),
            padding: prefs
                .root
                .get(EDITOR)
                .and_then(|t| t.get("padding"))
                .and_then(Value::as_u64)
                .filter(|p| *p <= Editor::MAX_PADDING)
                .unwrap_or(defaults.padding),
        };
        let all_files = flag(WORKSPACE, "showAllFiles", true);
        let tool = |name| {
            prefs
                .root
                .get(TOOLS)
                .and_then(|t| t.get(name))
                .and_then(Value::as_str)
                .map(PathBuf::from)
        };
        let (status_bar, focus_outlines, lowercase_ui, hide_md_extensions, hide_md_icons) = (
            flag(WINDOW, "statusBar", true),
            flag(WINDOW, "focusOutlines", true),
            flag(WINDOW, "lowercaseUi", false),
            flag(WINDOW, "hideMdExtensions", true),
            flag(WINDOW, "hideMdIcons", true),
        );
        let sidebar_width = |key: &str| {
            prefs
                .root
                .get(WINDOW)
                .and_then(|t| t.get(key))
                .and_then(Value::as_u64)
                .filter(|w| (152..=480).contains(w))
                .map(|w| w as u32)
        };
        prefs.sidebar_width = sidebar_width("sidebarWidth");
        prefs.right_sidebar_width = sidebar_width("rightSidebarWidth");
        prefs.typst = tool("typst");
        prefs.tectonic = tool("tectonic");
        prefs.pandoc = tool("pandoc");
        prefs.editor = editor;
        prefs.recovery = crate::recovery::Settings::from_json(prefs.root.get(RECOVERY));
        prefs.all_files = all_files;
        prefs.status_bar = status_bar;
        prefs.focus_outlines = focus_outlines;
        prefs.lowercase_ui = lowercase_ui;
        prefs.hide_md_extensions = hide_md_extensions;
        prefs.hide_md_icons = hide_md_icons;
        if let Some(map) = prefs.root.get(WORKSPACES).and_then(Value::as_object) {
            for (key, value) in map {
                let Some(obj) = value.as_object() else {
                    continue;
                };
                let str_opt = |k: &str| {
                    obj.get(k)
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                };
                let entry = WorkspacePrefs {
                    keys: obj
                        .get("keybindings")
                        .and_then(Value::as_str)
                        .and_then(Keybindings::from_id),
                    typst_display_math: obj.get("displayMath").and_then(Value::as_str)
                        == Some("typst"),
                    typst: str_opt("typst").map(PathBuf::from),
                    tectonic: str_opt("tectonic").map(PathBuf::from),
                    justfile_enabled: obj
                        .get("justfileEnabled")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    build_recipe: str_opt("buildRecipe"),
                    export_recipe: str_opt("exportRecipe"),
                    clean_recipe: str_opt("cleanRecipe"),
                    daily_notes: obj.get("dailyNotes").and_then(Value::as_bool) == Some(true),
                    daily_log: obj.get("dailyLog").and_then(Value::as_bool) == Some(true),
                };
                if !entry.is_default() {
                    prefs.workspaces.insert(key.clone(), entry);
                }
            }
        }
        prefs
    }

    /// Takes over the shortcuts chosen in Electron Hibi, once, if none were chosen here yet.
    /// `support` is the Application Support folder. Of the stable and development apps, the
    /// one whose shortcuts changed last wins.
    pub fn import_electron_hotkeys(&mut self, support: &Path) {
        if self.path.is_none() || self.root.contains_key(ELECTRON) {
            return;
        }
        let newest = ["hibi", "hibi-dev"]
            .iter()
            .map(|app| support.join(app).join("hotkeys.json"))
            .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
            .max();
        let Some((_, path)) = newest else { return };
        if self.hotkeys.is_empty()
            && let Ok(json) = fs::read_to_string(&path)
        {
            self.hotkeys = crate::commands::from_electron(&json);
        }
        self.root.insert(ELECTRON.into(), true.into());
        if let Err(err) = self.save() {
            eprintln!("Hibi: Couldn’t save imported shortcuts. {err}");
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut root = self.root.clone();
        fn object<'a>(root: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
            let slot = root.entry(key).or_insert_with(|| Value::Object(Map::new()));
            if !slot.is_object() {
                *slot = Value::Object(Map::new());
            }
            slot.as_object_mut().expect("just made an object")
        }
        let table = object(&mut root, KEY);
        table.insert("mode".into(), self.mode.id().into());
        table.insert("light".into(), self.light.clone().into());
        table.insert("dark".into(), self.dark.clone().into());
        if self.hotkeys.is_empty() {
            root.remove(HOTKEYS);
        } else {
            let table = self
                .hotkeys
                .iter()
                .map(|(k, v)| (k.clone(), v.clone().into()));
            root.insert(HOTKEYS.into(), Value::Object(table.collect()));
        }
        let table = object(&mut root, AUTOSAVE);
        table.insert("enabled".into(), self.autosave.enabled.into());
        table.insert("delay".into(), self.autosave.delay.into());
        root.insert(RECOVERY.into(), self.recovery.to_json());
        object(&mut root, STARTUP).insert("reopenWorkspace".into(), self.reopen_workspace.into());
        let table = object(&mut root, EDITOR);
        table.insert("spellCheck".into(), self.editor.spell_check.into());
        table.insert("inlineTitle".into(), self.editor.inline_title.into());
        table.insert("markdownMarkers".into(), self.editor.markers.into());
        table.insert(
            "formattingToolbar".into(),
            self.editor.formatting_toolbar.into(),
        );
        table.insert("slashCommands".into(), self.editor.slash_commands.into());
        table.remove("vim");
        table.insert("keybindings".into(), self.editor.keys.id().into());
        table.insert(
            "vimStartInInsert".into(),
            self.editor.start_in_insert.into(),
        );
        table.insert("vimStatus".into(), self.editor.mode_status.into());
        table.insert("keepUndoHistory".into(), self.editor.keep_undo.into());
        table.remove("sourceView");
        table.insert("defaultView".into(), self.editor.view.id().into());
        table.insert(
            "syncPreviewScrolling".into(),
            self.editor.sync_scroll.into(),
        );
        table.insert("smoothCursor".into(), self.editor.smooth_cursor.into());
        table.insert("tabIndents".into(), self.editor.tab_indents.into());
        table.insert("indent".into(), self.editor.indent.text().into());
        table.insert("padding".into(), self.editor.padding.into());
        object(&mut root, WORKSPACE).insert("showAllFiles".into(), self.all_files.into());
        let table = object(&mut root, TOOLS);
        for (name, path) in [
            ("typst", &self.typst),
            ("tectonic", &self.tectonic),
            ("pandoc", &self.pandoc),
        ] {
            match path {
                Some(path) => table.insert(name.into(), path.to_string_lossy().into()),
                None => table.remove(name),
            };
        }
        let table = object(&mut root, WINDOW);
        table.insert("statusBar".into(), self.status_bar.into());
        table.insert("focusOutlines".into(), self.focus_outlines.into());
        table.insert("lowercaseUi".into(), self.lowercase_ui.into());
        table.insert("hideMdExtensions".into(), self.hide_md_extensions.into());
        table.insert("hideMdIcons".into(), self.hide_md_icons.into());
        for (key, value) in [
            ("sidebarWidth", self.sidebar_width),
            ("rightSidebarWidth", self.right_sidebar_width),
        ] {
            match value {
                Some(width) => {
                    table.insert(key.into(), width.into());
                }
                None => {
                    table.remove(key);
                }
            }
        }
        let mut ws_map = Map::new();
        for (key, ws) in &self.workspaces {
            if ws.is_default() {
                continue;
            }
            let mut obj = Map::new();
            if let Some(keys) = ws.keys {
                obj.insert("keybindings".into(), keys.id().into());
            }
            if ws.typst_display_math {
                obj.insert("displayMath".into(), "typst".into());
            }
            if let Some(p) = &ws.typst {
                obj.insert("typst".into(), p.to_string_lossy().into());
            }
            if let Some(p) = &ws.tectonic {
                obj.insert("tectonic".into(), p.to_string_lossy().into());
            }
            if !ws.justfile_enabled {
                obj.insert("justfileEnabled".into(), false.into());
            }
            if let Some(r) = &ws.build_recipe {
                obj.insert("buildRecipe".into(), r.clone().into());
            }
            if let Some(r) = &ws.export_recipe {
                obj.insert("exportRecipe".into(), r.clone().into());
            }
            if let Some(r) = &ws.clean_recipe {
                obj.insert("cleanRecipe".into(), r.clone().into());
            }
            if ws.daily_notes {
                obj.insert("dailyNotes".into(), true.into());
            }
            if ws.daily_log {
                obj.insert("dailyLog".into(), true.into());
            }
            ws_map.insert(key.clone(), Value::Object(obj));
        }
        if ws_map.is_empty() {
            root.remove(WORKSPACES);
        } else {
            root.insert(WORKSPACES.into(), Value::Object(ws_map));
        }
        let mut text = serde_json::to_string_pretty(&Value::Object(root))?;
        text.push('\n');
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        hibi_workspace::write_atomic(path, &text)
    }

    /// Returns the per-workspace override for `path`, or defaults if none are saved.
    pub fn workspace_prefs(&self, path: &Path) -> WorkspacePrefs {
        self.workspaces
            .get(&workspace_key(path))
            .cloned()
            .unwrap_or_default()
    }

    pub fn canonical_workspace_prefs(&self, path: &Path) -> Option<&WorkspacePrefs> {
        self.workspaces.get(path.to_string_lossy().as_ref())
    }

    /// Updates the per-workspace override for `path`, removing the entry when back to defaults.
    pub fn edit_workspace(&mut self, path: &Path, f: impl FnOnce(&mut WorkspacePrefs)) {
        let key = workspace_key(path);
        let mut entry = self.workspaces.get(&key).cloned().unwrap_or_default();
        f(&mut entry);
        if entry.is_default() {
            self.workspaces.remove(&key);
        } else {
            self.workspaces.insert(key, entry);
        }
    }

    /// The colorscheme chosen for `appearance`, or the default when the saved id is unknown.
    pub fn scheme_for(&self, appearance: Appearance) -> &'static Colorscheme {
        let id = match appearance {
            Appearance::Light => &self.light,
            Appearance::Dark => &self.dark,
        };
        colorscheme_for(appearance, id)
            .or_else(|| colorscheme(default_id(appearance)))
            .expect("bundled default colorscheme")
    }

    /// The colorscheme in effect when the system is (not) dark.
    pub fn scheme(&self, system_dark: bool) -> &'static Colorscheme {
        self.scheme_for(self.mode.appearance(system_dark))
    }

    /// Chooses `id` for `appearance`. Ids that aren't bundled for that appearance are ignored.
    pub fn set_scheme(&mut self, appearance: Appearance, id: &str) -> bool {
        let Some(scheme) = colorscheme_for(appearance, id) else {
            return false;
        };
        match appearance {
            Appearance::Light => self.light = scheme.id.into(),
            Appearance::Dark => self.dark = scheme.id.into(),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hibi-prefs-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("Hibi Native/preferences.json")
    }

    #[test]
    fn defaults_keep_frappe_dark_and_hibi_light() {
        let prefs = Prefs::default();
        assert_eq!(prefs.mode, Mode::System);
        assert_eq!(prefs.scheme(true).id, "catppuccin-frappe");
        assert_eq!(prefs.scheme(false).id, "hibi-light");
    }

    #[test]
    fn round_trips_and_keeps_other_keys() {
        let path = temp("round-trip");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"workspace":{"root":"/notes"},"colorscheme":{"extra":1}}"#,
        )
        .unwrap();
        let mut prefs = Prefs::load(Some(path.clone()));
        prefs.mode = Mode::Light;
        assert!(prefs.set_scheme(Appearance::Light, "catppuccin-latte"));
        assert!(!prefs.set_scheme(Appearance::Light, "catppuccin-mocha"));
        prefs.save().unwrap();

        let loaded = Prefs::load(Some(path.clone()));
        assert_eq!(loaded.mode, Mode::Light);
        assert_eq!(loaded.scheme(true).id, "catppuccin-latte");
        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["workspace"]["root"], "/notes");
        assert_eq!(saved["colorscheme"]["extra"], 1);
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn unknown_values_fall_back_and_a_corrupt_file_is_kept_aside() {
        let path = temp("unknown");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"colorscheme":{"mode":"sepia","light":"catppuccin-mocha","dark":"nope"}}"#,
        )
        .unwrap();
        let prefs = Prefs::load(Some(path.clone()));
        assert_eq!(
            prefs,
            Prefs {
                path: Some(path.clone()),
                root: prefs.root.clone(),
                ..Prefs::default()
            }
        );

        fs::write(&path, "{ not json").unwrap();
        let prefs = Prefs::load(Some(path.clone()));
        assert_eq!(prefs.mode, Mode::System);
        assert!(!prefs.autosave.enabled);
        assert!(path.with_extension("json.bad").exists());
        assert!(!path.exists());
        assert!(!Prefs::load(Some(path.clone())).autosave.enabled);
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
