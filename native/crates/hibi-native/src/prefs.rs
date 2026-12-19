//! Preferences saved in `~/Library/Application Support/Hibi Native/preferences.json`.
//!
//! The file is a JSON object. This module owns colorscheme and autosave settings and keeps other keys
//! exactly as it found it, so other features can add their own without losing each other's data.
//! Tests never touch the real file: [`Prefs::default_path`] is `None` under `cfg(test)`, and a
//! test passes its own temporary path to [`Prefs::load`].

use std::fs;
use std::io;
use std::path::PathBuf;

use hibi_theme::{Appearance, Colorscheme, Mode, colorscheme, colorscheme_for};
use serde_json::{Map, Value};

use crate::DEFAULT_THEME;

const KEY: &str = "colorscheme";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Autosave {
    pub enabled: bool,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    path: Option<PathBuf>,
    /// The whole file, so keys this module doesn't own survive a save.
    root: Map<String, Value>,
    pub mode: Mode,
    pub light: String,
    pub dark: String,
    pub autosave: Autosave,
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
            autosave: Autosave::default(),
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
        if let Some(autosave) = prefs.root.get("autosave") {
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
        let mut autosave = root
            .get("autosave")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        autosave.insert("enabled".into(), self.autosave.enabled.into());
        autosave.insert("delay".into(), self.autosave.delay.into());
        root.insert("autosave".into(), Value::Object(autosave));
        let mut text = serde_json::to_string_pretty(&Value::Object(root))?;
        text.push('\n');
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        hibi_workspace::write_atomic(path, &text)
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
