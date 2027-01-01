//! Settings copied out, to be kept in a dotfiles repository: as `config.json` spells them, or
//! as the `programs.hibi` of the Home Manager module. Only what a person chose: never what Hibi
//! remembers by itself, and nothing a folder says for itself.

use std::fmt::Write;
use std::path::Path;

use serde_json::{Map, Value};

use super::over::Place;
use super::store::{Settings, Source};
use super::table::{self, GENERAL, HOTKEYS, Kind, WorkspacePrefs};
use super::values::Values;

/// What to copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// Where Settings differs from the config file. `null` says to leave a setting unstated.
    Differences,
    /// Everything that isn't a default.
    Changed,
}

const WORKSPACES: &str = "workspaces";

/// Sets `value` at `path`, making the objects on the way.
fn put(tree: &mut Map<String, Value>, path: &[&str], value: Value) {
    let Some((name, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        tree.insert((*name).into(), value);
        return;
    }
    let inner = tree
        .entry(*name)
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(inner) = inner.as_object_mut() {
        put(inner, rest, value);
    }
}

/// `path` as `~/…` when it is inside `home`.
fn from_home(path: &str, home: Option<&Path>) -> Option<String> {
    let home = home?;
    let real = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let rest = [home, &real]
        .into_iter()
        .find_map(|home| Path::new(path).strip_prefix(home).ok())?;
    let rest = rest.to_str().filter(|rest| !rest.is_empty())?;
    Some(format!("~/{rest}"))
}

impl Settings {
    /// `wanted` in the shape of `config.json`. Folders are written as the config file writes
    /// them, else from `home`.
    pub fn export(&self, wanted: Wanted, home: Option<&Path>) -> Map<String, Value> {
        let mut tree = Map::new();
        let folder = |key: &str| {
            let spelled = self.config().spelled.get(key).cloned();
            spelled
                .or_else(|| from_home(key, home))
                .unwrap_or_else(|| key.to_owned())
        };
        match wanted {
            Wanted::Differences => {
                for difference in self.differences() {
                    let value = difference.yours;
                    match difference.place {
                        Place::General(key) => {
                            let path: Vec<&str> = key.split('.').collect();
                            put(&mut tree, &path, value);
                        }
                        Place::Hotkey(id) => put(&mut tree, &[HOTKEYS.key, &id], value),
                        Place::Workspace(key, name) => {
                            put(&mut tree, &[WORKSPACES, &folder(&key), name], value);
                        }
                    }
                }
            }
            Wanted::Changed => {
                let defaults = Values::default();
                for row in GENERAL.iter().filter(|row| !row.setting.state) {
                    let value = row.write(self);
                    // A default chosen over a config file is no longer a default there.
                    if !value.is_null()
                        && value != row.write(&defaults)
                        && self.source(row.setting.key) != Source::Default
                    {
                        let (group, name) = row.path();
                        put(&mut tree, &[group, name], value);
                    }
                }
                for (id, keys) in &self.hotkeys {
                    put(&mut tree, &[HOTKEYS.key, id], keys.as_str().into());
                }
                let unset = WorkspacePrefs::default().encode();
                for key in self.workspace_keys() {
                    // A folder that is gone isn't worth keeping unless the file names it.
                    if !Path::new(&key).is_dir() && !self.config().spelled.contains_key(&key) {
                        continue;
                    }
                    let prefs = self.workspaces.get(&key).cloned().unwrap_or_default();
                    for ((name, value), (_, default)) in prefs.encode().into_iter().zip(&unset) {
                        let here = matches!(
                            self.workspaces.source(&key, name),
                            Source::Settings | Source::Config | Source::Changed
                        );
                        if here && !value.is_null() && value != *default {
                            put(&mut tree, &[WORKSPACES, &folder(&key), name], value);
                        }
                    }
                }
            }
        }
        tree
    }
}

/// `tree` as the text of a config file.
pub fn json(tree: &Map<String, Value>) -> String {
    let mut text = serde_json::to_string_pretty(&sorted(tree)).unwrap_or_default();
    text.push('\n');
    text
}

fn sorted(tree: &Map<String, Value>) -> Map<String, Value> {
    let mut entries: Vec<(&String, &Value)> = tree.iter().collect();
    entries.sort_by_key(|(name, _)| *name);
    entries
        .into_iter()
        .map(|(name, value)| {
            let value = match value {
                Value::Object(inner) => Value::Object(sorted(inner)),
                other => other.clone(),
            };
            (name.clone(), value)
        })
        .collect()
}

/// `tree` as `programs.hibi`, to paste inside a Home Manager module.
pub fn nix(tree: &Map<String, Value>, home: Option<&Path>) -> String {
    let mut settings = tree.clone();
    let workspaces = settings.remove(WORKSPACES);
    // The module expands `~/`, which the app doesn't for a program's path.
    for row in GENERAL {
        if row.setting.kind != Kind::Path {
            continue;
        }
        let (group, name) = row.path();
        if let Some(value) = settings.get_mut(group).and_then(|g| g.get_mut(name))
            && let Some(short) = value.as_str().and_then(|path| from_home(path, home))
        {
            *value = short.into();
        }
    }
    let mut hibi = Map::new();
    if !settings.is_empty() {
        hibi.insert("settings".into(), Value::Object(settings));
    }
    if let Some(Value::Object(mut workspaces)) = workspaces {
        for entry in workspaces.values_mut().filter_map(Value::as_object_mut) {
            for (name, value) in entry {
                if table::workspace(name).is_some_and(|setting| setting.kind == Kind::Path)
                    && let Some(short) = value.as_str().and_then(|path| from_home(path, home))
                {
                    *value = short.into();
                }
            }
        }
        hibi.insert(WORKSPACES.into(), Value::Object(workspaces));
    }
    let mut out = String::from("programs.hibi = {\n");
    attributes(&mut out, &hibi, 1);
    out.push_str("};\n");
    out
}

fn attributes(out: &mut String, set: &Map<String, Value>, depth: usize) {
    for (name, mut value) in &sorted(set) {
        let indent = "  ".repeat(depth);
        let mut path = attribute(name);
        // A set of one is written as part of the path to it.
        while let Value::Object(inner) = value
            && inner.len() == 1
            && let Some((name, only)) = inner.iter().next()
        {
            path.push('.');
            path.push_str(&attribute(name));
            value = only;
        }
        match value {
            Value::Object(inner) => {
                let _ = writeln!(out, "{indent}{path} = {{");
                attributes(out, inner, depth + 1);
                let _ = writeln!(out, "{indent}}};");
            }
            Value::String(text) => {
                let _ = writeln!(out, "{indent}{path} = {};", string(text));
            }
            other => {
                let _ = writeln!(out, "{indent}{path} = {other};");
            }
        }
    }
}

/// `name` as the name of an attribute, quoted unless Nix reads it bare.
fn attribute(name: &str) -> String {
    const WORDS: [&str; 9] = [
        "assert", "else", "if", "in", "inherit", "let", "rec", "then", "with",
    ];
    let mut chars = name.chars();
    let bare = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || "_-'".contains(c))
        && !WORDS.contains(&name)
        && name != "or";
    if bare { name.into() } else { string(name) }
}

/// `text` as a Nix string.
fn string(text: &str) -> String {
    let mut out = String::from("\"");
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Only `${` starts an interpolation.
            '$' if chars.peek() == Some(&'{') => out.push_str("\\$"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
