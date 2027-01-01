//! `config.json`: the person's own file, or one Nix links. Hibi reads it and never writes it,
//! moves it or repairs it. Whoever spoke last wins: see [`super::over`].

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::table::{self, HOTKEYS, workspace};
use super::{expand_home, workspace_key};

const MAX_SIZE: u64 = 1024 * 1024;
/// Beside the preferences: the config file as it was when it last made sense.
const LAST_GOOD: &str = "config.last-good.json";

/// What `config.json` sets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    /// General settings by key, only values each accepts.
    pub(super) general: BTreeMap<&'static str, Value>,
    pub hotkeys: BTreeMap<String, String>,
    /// By canonical workspace path.
    pub(super) workspaces: BTreeMap<String, Map<String, Value>>,
    /// How the file names each folder, by canonical path.
    pub(super) spelled: BTreeMap<String, String>,
    /// Entries that were ignored, one by one, and why.
    pub problems: Vec<String>,
    /// Why the whole file couldn't be read. The values are then the last good ones.
    pub broken: Option<String>,
    /// The file is there with nothing in it, as while something is writing it.
    empty: bool,
}

impl Config {
    /// `HIBI_CONFIG`, or `~/.config/hibi/config.json`.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("HIBI_CONFIG") {
            return (!path.is_empty()).then(|| path.into());
        }
        std::env::var_os("HOME").map(|home| Path::new(&home).join(".config/hibi/config.json"))
    }

    /// The file at `path`. No file sets nothing. One that can't be read or parsed sets nothing
    /// and says why in [`Self::broken`].
    pub fn load(path: Option<&Path>) -> Self {
        let Some(path) = path else {
            return Self::default();
        };
        Self::read(path).unwrap_or_else(|why| Self {
            broken: Some(why),
            ..Self::default()
        })
    }

    /// As [`Self::load`], for the app and `hibi-backup`. A file that is broken when they start gives
    /// what it said when it last made sense, so that a slip neither stops what it turned on nor
    /// starts what it turned off. The copy is kept beside `preferences`, once that folder is there.
    pub fn load_kept(path: Option<&Path>, preferences: Option<&Path>) -> Self {
        let config = Self::load(path);
        let kept = preferences.map(|file| file.with_file_name(LAST_GOOD));
        let (Some(_), Some(kept)) = (&config.broken, &kept) else {
            config.keep(path, preferences);
            return config;
        };
        match Self::read(kept) {
            Ok(good) => Self {
                broken: config.broken,
                ..good
            },
            Err(_) => config,
        }
    }

    /// Remembers the file at `path`, which `self` was read from, for [`Self::load_kept`].
    pub fn keep(&self, path: Option<&Path>, preferences: Option<&Path>) {
        let (Some(path), Some(preferences)) = (path, preferences) else {
            return;
        };
        if self.empty || self.broken.is_some() || !preferences.parent().is_some_and(Path::is_dir) {
            return;
        }
        let kept = preferences.with_file_name(LAST_GOOD);
        // Read again, since it may have changed, and only what still makes sense is kept.
        let result = match fs::read_to_string(path) {
            Ok(text) if fs::read_to_string(&kept).is_ok_and(|before| before == text) => Ok(()),
            Ok(_) if Self::read(path).as_ref() != Ok(self) => Ok(()),
            Ok(text) => crate::write_atomic(&kept, &text),
            Err(err) if err.kind() == ErrorKind::NotFound && path.symlink_metadata().is_err() => {
                match fs::remove_file(&kept) {
                    Err(err) if err.kind() != ErrorKind::NotFound => Err(err),
                    _ => Ok(()),
                }
            }
            Err(err) => Err(err),
        };
        if let Err(err) = result {
            eprintln!("Hibi: Couldn’t remember the config file. {err}");
        }
    }

    /// As [`Self::load`], keeping `self`'s values when the file has stopped being readable.
    pub fn reload(&self, path: &Path) -> Self {
        Self::read(path).unwrap_or_else(|why| Self {
            broken: Some(why),
            ..self.clone()
        })
    }

    fn read(path: &Path) -> Result<Self, String> {
        let text = match fs::metadata(path) {
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if path.symlink_metadata().is_ok() {
                    return Err("It links to a file that isn’t there.".into());
                }
                return Ok(Self::default());
            }
            Err(err) => return Err(err.to_string()),
            Ok(info) if !info.is_file() => return Err("It isn’t a file.".into()),
            Ok(info) if info.len() > MAX_SIZE => return Err("It is too large.".into()),
            Ok(_) => fs::read_to_string(path).map_err(|err| err.to_string())?,
        };
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            return Ok(Self {
                empty: true,
                ..Self::default()
            });
        }
        match serde_json::from_str(text) {
            Ok(Value::Object(object)) => Ok(Self::parse(&object)),
            Ok(_) => Err("It isn’t a JSON object.".into()),
            // serde_json's message already ends with the line and column.
            Err(err) => Err(format!("Line {}: {err}", err.line())),
        }
    }

    pub(super) fn parse(object: &Map<String, Value>) -> Self {
        let mut config = Self::default();
        for (group, value) in object {
            match group.as_str() {
                "$schema" => {}
                key if key == HOTKEYS.key => config.parse_hotkeys(value),
                "workspaces" => config.parse_workspaces(value),
                group => config.parse_group(group, value),
            }
        }
        config
    }

    fn parse_group(&mut self, group: &str, value: &Value) {
        let prefix = format!("{group}.");
        let known = table::GENERAL
            .iter()
            .any(|row| !row.setting.state && row.setting.key.starts_with(&prefix));
        let Some(entries) = value.as_object().filter(|_| known) else {
            self.problems.push(if known {
                format!("{group} should be an object.")
            } else {
                format!("{group} isn’t a setting.")
            });
            return;
        };
        for (name, value) in entries {
            let key = format!("{prefix}{name}");
            match table::general(&key).filter(|row| !row.setting.state) {
                None => self.problems.push(format!("{key} isn’t a setting.")),
                // `null` states nothing.
                Some(_) if value.is_null() => {}
                Some(row) if !row.setting.kind.accepts(value) => {
                    self.problems
                        .push(format!("{key} can’t be {}.", brief(value)));
                }
                Some(row) => {
                    self.general.insert(row.setting.key, value.clone());
                }
            }
        }
    }

    fn parse_hotkeys(&mut self, value: &Value) {
        let Some(entries) = value.as_object() else {
            self.problems.push("hotkeys should be an object.".into());
            return;
        };
        for (id, value) in entries.iter().filter(|(_, value)| !value.is_null()) {
            match value.as_str().filter(|keys| keys.len() <= 60) {
                Some(keys) => {
                    self.hotkeys.insert(id.clone(), keys.into());
                }
                None => self
                    .problems
                    .push(format!("hotkeys.{id} can’t be {}.", brief(value))),
            }
        }
    }

    fn parse_workspaces(&mut self, value: &Value) {
        let Some(entries) = value.as_object() else {
            self.problems.push("workspaces should be an object.".into());
            return;
        };
        for (folder, value) in entries {
            let path = expand_home(folder);
            let Some(entries) = value.as_object().filter(|_| path.is_absolute()) else {
                self.problems.push(if path.is_absolute() {
                    format!("workspaces.{folder} should be an object.")
                } else {
                    format!("workspaces.{folder} isn’t a full path.")
                });
                continue;
            };
            let mut set = Map::new();
            for (name, value) in entries {
                match workspace(name) {
                    None => self
                        .problems
                        .push(format!("workspaces.{folder}.{name} isn’t a setting.")),
                    Some(_) if value.is_null() => {}
                    Some(setting) if !setting.kind.accepts(value) => self.problems.push(format!(
                        "workspaces.{folder}.{name} can’t be {}.",
                        brief(value)
                    )),
                    Some(_) => {
                        set.insert(name.clone(), value.clone());
                    }
                }
            }
            if !set.is_empty() {
                self.spelled.insert(workspace_key(&path), folder.clone());
                self.workspaces
                    .entry(workspace_key(&path))
                    .or_default()
                    .extend(set);
            }
        }
    }

    /// Drops the shortcuts `check` refuses, saying why.
    pub fn retain_hotkeys(&mut self, check: impl Fn(&str, &str) -> Result<(), String>) {
        let problems = &mut self.problems;
        self.hotkeys.retain(|id, keys| match check(id, keys) {
            Ok(()) => true,
            Err(why) => {
                problems.push(format!("hotkeys.{id}: {why}"));
                false
            }
        });
    }

    /// The value the file states for the general setting `key`.
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.general.get(key)
    }

    pub fn sets(&self, key: &str) -> bool {
        self.general.contains_key(key)
    }

    /// Something in the file wasn't understood, or isn't written yet, so a key that isn't here
    /// may still be meant.
    pub(super) fn doubtful(&self) -> bool {
        self.empty || self.broken.is_some() || !self.problems.is_empty()
    }
}

fn brief(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(40) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}
