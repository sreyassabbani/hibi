//! Preferences saved in `~/Library/Application Support/Hibi Native/preferences.json`.
//!
//! The file is a JSON object. This module owns the `colorscheme` key and keeps every other key
//! exactly as it found it, so other features can add their own without losing each other's data.
//! Tests never touch the real file: [`Prefs::default_path`] is `None` under `cfg(test)`, and a
//! test passes its own temporary path to [`Prefs::load`].

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hibi_theme::{Appearance, Colorscheme, Mode, colorscheme, colorscheme_for};
use serde_json::{Map, Value};

use crate::DEFAULT_THEME;

const KEY: &str = "colorscheme";
const HOTKEYS: &str = "hotkeys";
const AUTOSAVE: &str = "autosave";
const STARTUP: &str = "startup";

/// Electron's autosave delays in milliseconds (`autosave-preferences.ts`).
pub const AUTOSAVE_DELAYS: [u32; 5] = [1000, 2000, 5000, 10000, 30000];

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
    pub autosave: bool,
    /// Milliseconds, one of [`AUTOSAVE_DELAYS`].
    pub autosave_delay: u32,
    /// Reopen the most recent workspace at launch.
    pub reopen_workspace: bool,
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
            autosave: true,
            autosave_delay: 2000,
            reopen_workspace: true,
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
        let home = std::env::var_os("HOME")?;
        Some(Path::new(&home).join("Library/Application Support/Hibi Native/preferences.json"))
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
        let Ok(text) = fs::read_to_string(path) else {
            return prefs;
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(root)) => prefs.root = root,
            _ => {
                let _ = fs::rename(path, path.with_extension("json.bad"));
                return prefs;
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
        if let Some(Value::Object(table)) = prefs.root.get(AUTOSAVE) {
            if let Some(on) = table.get("enabled").and_then(Value::as_bool) {
                prefs.autosave = on;
            }
            let delay = table.get("delay").and_then(Value::as_u64);
            if let Some(delay) = delay.filter(|d| AUTOSAVE_DELAYS.iter().any(|a| u64::from(*a) == *d)) {
                prefs.autosave_delay = delay as u32;
            }
        }
        if let Some(on) = prefs
            .root
            .get(STARTUP)
            .and_then(|t| t.get("reopenWorkspace"))
            .and_then(Value::as_bool)
        {
            prefs.reopen_workspace = on;
        }
        prefs
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut root = self.root.clone();
        let table = match root.entry(KEY).or_insert_with(|| Value::Object(Map::new())) {
            Value::Object(table) => table,
            other => {
                *other = Value::Object(Map::new());
                other.as_object_mut().expect("just replaced with an object")
            }
        };
        table.insert("mode".into(), self.mode.id().into());
        table.insert("light".into(), self.light.clone().into());
        table.insert("dark".into(), self.dark.clone().into());
        if self.hotkeys.is_empty() {
            root.remove(HOTKEYS);
        } else {
            let table = self.hotkeys.iter().map(|(k, v)| (k.clone(), v.clone().into()));
            root.insert(HOTKEYS.into(), Value::Object(table.collect()));
        }
        let object = |root: &mut Map<String, Value>, key: &str| -> &mut Map<String, Value> {
            let slot = root.entry(key).or_insert_with(|| Value::Object(Map::new()));
            if !slot.is_object() {
                *slot = Value::Object(Map::new());
            }
            slot.as_object_mut().expect("just made an object")
        };
        let table = object(&mut root, AUTOSAVE);
        table.insert("enabled".into(), self.autosave.into());
        table.insert("delay".into(), self.autosave_delay.into());
        object(&mut root, STARTUP).insert("reopenWorkspace".into(), self.reopen_workspace.into());
        let mut text = serde_json::to_string_pretty(&Value::Object(root))?;
        text.push('\n');
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, text)?;
        fs::rename(&temporary, path)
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
        assert!(path.with_extension("json.bad").exists());
        assert!(!path.exists());
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
