//! The settings in effect, as the app uses them. `hibi_workspace::settings` declares each one,
//! reads the files and resolves which value wins; see `docs/features.md`.
//!
//! Tests never touch the real files: [`Prefs::default_path`] is `None` under `cfg(test)`, and a
//! test passes its own temporary path to [`Prefs::load`].

use std::fs;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

use hibi_theme::{Appearance, Colorscheme, colorscheme, colorscheme_for};
use hibi_workspace::settings::{self, Settings};
pub use hibi_workspace::settings::{
    Autosave, Config, Editor, Indent, Keybindings, Source, WorkspacePrefs, workspace_key,
};

use crate::DEFAULT_THEME;

const ELECTRON: &str = "importedElectronHotkeys";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prefs(Settings);

impl Deref for Prefs {
    type Target = Settings;

    fn deref(&self) -> &Settings {
        &self.0
    }
}

impl DerefMut for Prefs {
    fn deref_mut(&mut self) -> &mut Settings {
        &mut self.0
    }
}

fn default_id(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::Light => hibi_theme::DEFAULT_LIGHT,
        Appearance::Dark => DEFAULT_THEME,
    }
}

/// The preferences that the last good config file is kept beside. None for a capture, whose config
/// file is made up.
fn beside() -> Option<PathBuf> {
    let capture = rune::is_headless() || std::env::args_os().any(|arg| arg == "--scene");
    Prefs::default_path().filter(|_| !capture)
}

/// The config file at `path`, without the shortcuts no command can take.
pub fn read_config(path: Option<&Path>, last: Option<&Config>) -> Config {
    let mut config = match (path, last) {
        (Some(path), Some(last)) => {
            let next = last.reload(path);
            next.keep(Some(path), beside().as_deref());
            next
        }
        _ => Config::load_kept(path, beside().as_deref()),
    };
    // The last good values were checked when they were read.
    if config.broken.is_none() {
        config.retain_hotkeys(crate::commands::check_shortcut);
    }
    config
}

impl Prefs {
    /// `HIBI_PREFS` names a file for captures and manual runs. Otherwise the file lives in the
    /// macOS Application Support folder. Unit tests get no path at all.
    pub fn default_path() -> Option<PathBuf> {
        if cfg!(test) {
            return None;
        }
        settings::preferences_path()
    }

    /// Reads the files of choices at `path`, with no config file.
    #[cfg(test)]
    pub fn load(path: Option<PathBuf>) -> Self {
        Self::load_with(path, Config::default())
    }

    /// Reads the files of choices at `path`, under `config`.
    pub fn load_with(path: Option<PathBuf>, config: Config) -> Self {
        Self(Settings::load(path, config))
    }

    /// Takes over the shortcuts chosen in Electron Hibi, once, if none were chosen here yet.
    /// `support` is the Application Support folder. Of the stable and development apps, the
    /// one whose shortcuts changed last wins.
    pub fn import_electron_hotkeys(&mut self, support: &Path) {
        if self.path().is_none() || self.imported_electron_hotkeys {
            return;
        }
        let newest = ["hibi", "hibi-dev"]
            .iter()
            .map(|app| support.join(app).join("hotkeys.json"))
            .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
            .max();
        let Some((_, path)) = newest else { return };
        // Shortcuts from the config file are no reason to leave the old ones behind.
        let none_chosen = self
            .hotkeys
            .keys()
            .all(|id| self.source(&format!("hotkeys.{id}")) == Source::Config);
        if none_chosen && let Ok(json) = fs::read_to_string(&path) {
            let imported = crate::commands::from_electron(&json);
            for (id, keys) in imported {
                self.hotkeys.entry(id).or_insert(keys);
            }
        }
        self.imported_electron_hotkeys = true;
        debug_assert!(settings::general(ELECTRON).is_some());
        if let Err(err) = self.save() {
            eprintln!("Hibi: Couldn’t save imported shortcuts. {err}");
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
    use hibi_theme::Mode;
    use serde_json::Value;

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
        assert_eq!(**prefs, **Prefs::default());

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
