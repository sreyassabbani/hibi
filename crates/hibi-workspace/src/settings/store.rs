//! [`Settings`]: what is in effect, and the two files Hibi writes for this Mac.
//!
//! `preferences.json` holds choices made in Settings, only where they aren't the default.
//! `state.json` holds what Hibi remembers by itself. Only values that changed are written, over
//! what the file says at that moment, so two running apps keep each other's changes. Keys this
//! module doesn't know stay as they are.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value};

use super::config::Config;
use super::over::{self, Difference, Fate, OVER, Place};
use super::table::{GENERAL, HOTKEYS, WorkspacePrefs};
use super::values::Values;
use super::workspace_key;
use super::workspaces::Store;

/// The copy of `preferences.json` as it was before it was first split up.
pub const BEFORE_SPLIT: &str = "preferences.before-split.json";
const STATE: &str = "state.json";
const LOCK: &str = "preferences.lock";

/// Where a value in effect came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    /// Chosen in Settings on this Mac.
    Settings,
    /// Set by the workspace's own file.
    Folder,
    /// Set by `config.json`.
    Config,
    /// Changed in Settings since `config.json` said what it says.
    Changed,
}

type Doc = Map<String, Value>;

/// One value to set, or to remove with `None`, at a path of keys.
#[derive(Clone, Debug)]
struct Change {
    path: Vec<String>,
    value: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    values: Values,
    /// `values` as last read or written, so [`Self::save`] writes only what changed.
    written: Values,
    pub workspaces: Store,
    path: Option<PathBuf>,
    /// `preferences.json` without its workspaces, which [`Store`] holds.
    user: Doc,
    state: Doc,
    config: Arc<Config>,
    /// The preferences file couldn't be read, so autosave waits to be asked for.
    cautious: bool,
    /// The config file couldn't be read at launch, and it might have turned autosave off.
    unsure: bool,
}

impl Deref for Settings {
    type Target = Values;

    fn deref(&self) -> &Values {
        &self.values
    }
}

impl DerefMut for Settings {
    fn deref_mut(&mut self) -> &mut Values {
        &mut self.values
    }
}

enum Read {
    Missing,
    Unreadable,
    Malformed,
    Doc(Doc, Vec<u8>),
}

fn read_doc(path: &Path) -> Read {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Read::Missing,
        Err(_) => return Read::Unreadable,
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(doc)) => Read::Doc(doc, bytes),
        _ => Read::Malformed,
    }
}

fn write_doc(path: &Path, doc: &Doc) -> io::Result<()> {
    let mut text = serde_json::to_string_pretty(doc)?;
    text.push('\n');
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    crate::write_atomic(path, &text)
}

/// Holds other running copies of Hibi off while a file is read and written back. Going without
/// is no worse than not having it, so a lock that can't be taken is let pass.
fn lock(path: &Path) -> Option<File> {
    let dir = path.parent()?;
    fs::create_dir_all(dir).ok()?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK))
        .ok()?;
    file.lock().ok()?;
    Some(file)
}

/// Sets or removes a value, making the objects on the way and removing those left empty.
fn put(doc: &mut Doc, path: &[String], value: Option<&Value>) {
    let Some((name, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        match value {
            Some(value) => doc.insert(name.clone(), value.clone()),
            None => doc.remove(name),
        };
        return;
    }
    if value.is_none() && !doc.get(name).is_some_and(Value::is_object) {
        return;
    }
    let slot = doc
        .entry(name.clone())
        .or_insert_with(|| Value::Object(Map::new()));
    if !slot.is_object() {
        *slot = Value::Object(Map::new());
    }
    let inner = slot.as_object_mut().expect("just made an object");
    put(inner, rest, value);
    if inner.is_empty() {
        doc.remove(name);
    }
}

fn get<'a>(doc: &'a Doc, (group, name): (&str, &str)) -> Option<&'a Value> {
    if group.is_empty() {
        doc.get(name)
    } else {
        doc.get(group)?.get(name)
    }
}

fn path_of((group, name): (&str, &str)) -> Vec<String> {
    [group, name]
        .into_iter()
        .filter(|part| !part.is_empty())
        .map(Into::into)
        .collect()
}

fn over_change(path: &[&str], value: Option<Value>) -> Change {
    let path = [OVER]
        .iter()
        .chain(path)
        .map(|&part| part.to_owned())
        .collect();
    Change { path, value }
}

/// Autosave is off unless a written `autosave` says it is on, which older versions read the
/// same way. So while anything is there, `enabled` stays.
fn keep_autosave(doc: &mut Doc) {
    if let Some(Value::Object(autosave)) = doc.get_mut("autosave")
        && !autosave.contains_key("enabled")
    {
        autosave.insert("enabled".into(), true.into());
    }
}

/// Brings a preferences file from any version to what is written now, without changing what any
/// of it means. Returns what belongs in `state.json`.
fn split(user: &mut Doc) -> Vec<Change> {
    let text = |doc: &Doc, path| get(doc, path).and_then(Value::as_str).map(str::to_owned);
    let on = |doc: &Doc, path| get(doc, path).and_then(Value::as_bool) == Some(true);
    // How Vim and Side-by-side's source were kept when each was the only choice.
    for (old, new, meaning) in [
        ("vim", "keybindings", "vim"),
        ("sourceView", "defaultView", "markdown"),
    ] {
        let row = super::table::general(&format!("editor.{new}")).expect("in the table");
        let set = text(user, ("editor", new))
            .is_some_and(|value| row.setting.kind.accepts(&value.into()));
        if !set && on(user, ("editor", old)) {
            put(user, &path_of(("editor", new)), Some(&meaning.into()));
        }
        if set || get(user, ("editor", new)).is_some() {
            put(user, &path_of(("editor", old)), None);
        }
    }
    if let Some(autosave) = user.get_mut("autosave") {
        if !autosave.is_object() {
            *autosave = Value::Object(Map::new());
        }
        let enabled = autosave.get("enabled").and_then(Value::as_bool) == Some(true);
        autosave["enabled"] = enabled.into();
    }

    let defaults = Values::default();
    let mut state = Vec::new();
    for row in GENERAL {
        let path = row.path();
        let Some(value) = get(user, path).cloned() else {
            continue;
        };
        if row.setting.state {
            if row.setting.kind.accepts(&value) {
                state.push(Change {
                    path: path_of(path),
                    value: Some(value),
                });
                // Older versions import Electron's shortcuts again without their marker.
                if path.1 != "importedElectronHotkeys" {
                    put(user, &path_of(path), None);
                }
            }
        } else if value == row.write(&defaults) && row.setting.key != "autosave.enabled" {
            put(user, &path_of(path), None);
        }
    }
    let only_on = |v: &Value| v.as_object().is_some_and(|o| o.len() == 1 && on_value(v));
    fn on_value(value: &Value) -> bool {
        value.get("enabled") == Some(&Value::Bool(true))
    }
    if user.get("autosave").is_some_and(only_on) {
        user.remove("autosave");
    }
    for group in GENERAL.iter().map(|row| row.path().0).chain([HOTKEYS.key]) {
        if user
            .get(group)
            .is_some_and(|v| v.as_object().is_some_and(Map::is_empty))
        {
            user.remove(group);
        }
    }
    if let Some(Value::Object(workspaces)) = user.get_mut("workspaces") {
        let unsaid = WorkspacePrefs::default().encode();
        for entry in workspaces.values_mut().filter_map(Value::as_object_mut) {
            entry.retain(|name, value| {
                // Turning backups off is kept, so that `hibi-backup` stops too.
                name == "backups"
                    || !unsaid
                        .iter()
                        .any(|(key, default)| key == name && !default.is_null() && default == value)
            });
        }
        workspaces.retain(|_, entry| !entry.as_object().is_some_and(Map::is_empty));
        if workspaces.is_empty() {
            user.remove("workspaces");
        }
    }
    state
}

fn record<'a>(user: &'a Doc, key: &str) -> Option<&'a Value> {
    user.get(OVER)?.get(key)
}

fn hotkey_record<'a>(user: &'a Doc, id: &str) -> Option<&'a Value> {
    user.get(OVER)?.get(HOTKEYS.key)?.get(id)
}

/// The value of every general setting: the defaults, under what Settings chose and Hibi
/// remembered, under what the config file sets, under what was changed since it said that.
fn resolve(user: &Doc, state: &Doc, config: &Config) -> Values {
    let mut values = Values::default();
    for row in GENERAL {
        let path = row.path();
        let remembered = row.setting.state.then(|| get(state, path)).flatten();
        // An older Hibi writes state into preferences, so what is there is newer.
        for value in [remembered, get(user, path)].into_iter().flatten() {
            row.read(&mut values, value);
        }
        let stated = config.general.get(row.setting.key);
        if let Some(value) = stated {
            row.read(&mut values, value);
        }
        if let Some(yours) = over::applies(record(user, row.setting.key), stated) {
            row.restore(&mut values, yours);
        }
    }
    let chosen = user.get(HOTKEYS.key).and_then(Value::as_object);
    values.hotkeys = (chosen.into_iter().flatten())
        .filter_map(|(id, keys)| Some((id.clone(), keys.as_str()?.to_owned())))
        .filter(|(_, keys)| keys.len() <= 60)
        .collect();
    values.hotkeys.extend(config.hotkeys.clone());
    let records = user.get(OVER).and_then(|t| t.get(HOTKEYS.key));
    for (id, record) in records.and_then(Value::as_object).into_iter().flatten() {
        let stated = config
            .hotkeys
            .get(id)
            .map(|keys| Value::from(keys.as_str()));
        match over::applies(Some(record), stated.as_ref()) {
            Some(Value::String(keys)) => {
                values.hotkeys.insert(id.clone(), keys.clone());
            }
            Some(Value::Null) => {
                values.hotkeys.remove(id);
            }
            _ => {}
        }
    }
    values
}

impl Settings {
    /// Reads `preferences.json` at `path` and what goes with it. A missing, unreadable or
    /// malformed file gives the defaults, and a malformed one is moved aside so the next save
    /// doesn't silently destroy it. A file from before the split is split up.
    pub fn load(path: Option<PathBuf>, config: Config) -> Self {
        Self::open(path, config, false)
    }

    /// As [`Self::load`], writing nothing: for `hibi-backup`, which runs beside the app.
    pub fn peek(path: Option<PathBuf>, config: Config) -> Self {
        Self::open(path, config, true)
    }

    fn open(path: Option<PathBuf>, config: Config, read_only: bool) -> Self {
        let mut settings = Self {
            path,
            unsure: config.broken.is_some(),
            config: Arc::new(config),
            ..Self::default()
        };
        let mut moved = Vec::new();
        let mut original = None;
        // Nothing is made for a Mac that has no preferences yet.
        let held = (settings.path.as_deref())
            .filter(|path| !read_only && path.exists())
            .and_then(lock);
        if let Some(path) = settings.path.clone() {
            match read_doc(&path) {
                Read::Doc(doc, bytes) => {
                    settings.user = doc;
                    original = Some((settings.user.clone(), bytes));
                    moved = split(&mut settings.user);
                }
                Read::Missing => settings.cautious = path.with_extension("json.bad").exists(),
                Read::Unreadable => settings.cautious = true,
                Read::Malformed => {
                    if !read_only {
                        let _ = fs::rename(&path, path.with_extension("json.bad"));
                    }
                    settings.cautious = true;
                }
            }
            if let Read::Doc(doc, _) = read_doc(&path.with_file_name(STATE)) {
                settings.state = doc;
            }
        }
        for change in &moved {
            put(&mut settings.state, &change.path, change.value.as_ref());
        }
        if !read_only
            && let (Some(path), Some((before, bytes))) = (settings.path.as_deref(), original)
            && before != settings.user
            && let Err(err) = keep_split(path, &bytes, &settings.user, &settings.state)
        {
            eprintln!("Hibi: Couldn’t tidy preferences.json. {err}");
        }
        let workspaces = settings.user.remove("workspaces");
        let over = (settings.user.get_mut(OVER))
            .and_then(Value::as_object_mut)
            .and_then(|over| over.remove("workspaces"));
        settings.workspaces =
            Store::new(workspaces.as_ref(), over.as_ref(), settings.config.clone());
        settings.workspaces.read_only = read_only;
        settings.resolve();
        // Saving takes the lock again.
        drop(held);
        if !read_only {
            settings.reconcile();
        }
        settings
    }

    /// Settles changes made over the config file with what it says now: see [`over`].
    fn reconcile(&mut self) {
        let mut choices = Vec::new();
        let records = self.user.get(OVER).and_then(Value::as_object);
        for (key, value) in records.into_iter().flatten() {
            if key == HOTKEYS.key {
                for (id, record) in value.as_object().into_iter().flatten() {
                    let stated = self.config.hotkeys.get(id);
                    let stated = stated.map(|keys| Value::from(keys.as_str()));
                    let fate = over::fate(record, stated.as_ref(), self.config.doubtful());
                    if let Fate::Chosen(value) = &fate {
                        choices.push(Change {
                            path: vec![HOTKEYS.key.into(), id.clone()],
                            value: (!value.is_null()).then(|| value.clone()),
                        });
                    }
                    if fate != Fate::Stays {
                        choices.push(over_change(&[HOTKEYS.key, id], None));
                    }
                }
            } else if let Some(row) = super::table::general(key) {
                let stated = self.config.general.get(row.setting.key);
                let fate = over::fate(value, stated, self.config.doubtful());
                if let Fate::Chosen(value) = &fate {
                    let unsaid = *value == row.write(&Values::default());
                    choices.push(Change {
                        path: path_of(row.path()),
                        value: (!value.is_null() && !unsaid).then(|| value.clone()),
                    });
                }
                if fate != Fate::Stays {
                    choices.push(over_change(&[key], None));
                }
            }
        }
        let spaces = self.workspaces.reconcile();
        if (!choices.is_empty() || spaces)
            && let Err(err) = self.commit(&choices, &[])
        {
            eprintln!("Hibi: Couldn’t save preferences. {err}");
        }
    }

    fn resolve(&mut self) {
        self.values = resolve(&self.user, &self.state, &self.config);
        self.written = self.values.clone();
        if (self.cautious || self.unsure) && !self.config.sets("autosave.enabled") {
            self.values.autosave.enabled = false;
            // A corrupt file's caution is written with the next save, as the file is gone.
            // Waiting on the config file is only for now.
            if self.unsure {
                self.written.autosave.enabled = false;
            }
        }
    }

    /// Every folder that this Mac's settings or the config file say something about.
    pub fn workspace_keys(&self) -> Vec<String> {
        self.workspaces.keys()
    }

    /// Where the file of choices is, if there is one.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Takes a config file that changed.
    pub fn set_config(&mut self, config: Config) {
        if config.broken.is_none() {
            self.unsure = false;
        }
        self.config = Arc::new(config);
        self.workspaces.set_config(self.config.clone());
        self.resolve();
        if !self.workspaces.read_only {
            self.reconcile();
        }
    }

    /// Where the value of the general setting `key` comes from, or of `hotkeys.<command>`.
    pub fn source(&self, key: &str) -> Source {
        if let Some(id) = key.strip_prefix("hotkeys.") {
            let stated = self.config.hotkeys.get(id);
            let stated = stated.map(|keys| Value::from(keys.as_str()));
            let changed = over::applies(hotkey_record(&self.user, id), stated.as_ref());
            let chosen = || self.user.get(HOTKEYS.key).and_then(|t| t.get(id));
            return match (stated, changed) {
                (Some(_), Some(_)) => Source::Changed,
                (Some(_), None) => Source::Config,
                (None, changed) if changed.is_some() || chosen().is_some() => Source::Settings,
                _ => Source::Default,
            };
        }
        let Some(row) = super::table::general(key) else {
            return Source::Default;
        };
        let path = row.path();
        let accepted = |doc| get(doc, path).is_some_and(|v| row.setting.kind.accepts(v));
        let stated = self.config.general.get(row.setting.key);
        match (stated, over::applies(record(&self.user, key), stated)) {
            (Some(_), Some(_)) => Source::Changed,
            (Some(_), None) => Source::Config,
            (None, Some(_)) => Source::Settings,
            _ if accepted(&self.user) || (row.setting.state && accepted(&self.state)) => {
                Source::Settings
            }
            _ => Source::Default,
        }
    }

    /// Every setting where Settings and the config file differ.
    pub fn differences(&self) -> Vec<Difference> {
        let mut found = Vec::new();
        for row in GENERAL {
            let Some(stated) = self.config.general.get(row.setting.key) else {
                continue;
            };
            if let Some(yours) = over::applies(record(&self.user, row.setting.key), Some(stated)) {
                found.push(Difference {
                    place: Place::General(row.setting.key),
                    yours: yours.clone(),
                    config: stated.clone(),
                });
            }
        }
        for (id, keys) in &self.config.hotkeys {
            let stated = Value::from(keys.as_str());
            if let Some(yours) = over::applies(hotkey_record(&self.user, id), Some(&stated)) {
                found.push(Difference {
                    place: Place::Hotkey(id.clone()),
                    yours: yours.clone(),
                    config: stated,
                });
            }
        }
        found.extend(self.workspaces.differences());
        found
    }

    /// Takes the config file's value at `place` again. [`Self::save`] keeps it.
    pub fn go_back(&mut self, place: &Place) {
        match place {
            Place::General(key) => {
                if let Some(row) = super::table::general(key)
                    && let Some(stated) = self.config.general.get(key)
                {
                    row.read(&mut self.values, &stated.clone());
                }
            }
            Place::Hotkey(id) => {
                if let Some(keys) = self.config.hotkeys.get(id) {
                    let keys = keys.clone();
                    self.values.hotkeys.insert(id.clone(), keys);
                }
            }
            Place::Workspace(key, name) => self.workspaces.go_back(key, name),
        }
    }

    /// Writes what changed since the files were read or last written.
    pub fn save(&mut self) -> io::Result<()> {
        if let Some(err) = self.workspaces.failure() {
            return Err(io::Error::other(err.to_owned()));
        }
        let defaults = Values::default();
        let (mut choices, mut remembered) = (Vec::new(), Vec::new());
        for row in GENERAL {
            let new = row.write(&self.values);
            if new == row.write(&self.written) {
                continue;
            }
            let path = path_of(row.path());
            let value = (!new.is_null() && new != row.write(&defaults)).then(|| new.clone());
            if row.setting.state {
                if row.setting.key == "importedElectronHotkeys" {
                    choices.push(Change {
                        path: path.clone(),
                        value: value.clone(),
                    });
                } else {
                    // Or an older Hibi's leftover would go on winning.
                    choices.push(Change {
                        path: path.clone(),
                        value: None,
                    });
                }
                remembered.push(Change { path, value });
                continue;
            }
            let key = row.setting.key;
            let kept = record(&self.user, key).and_then(|r| r.get("config"));
            match self.config.general.get(key) {
                Some(stated) => {
                    let mut said = defaults.clone();
                    row.read(&mut said, stated);
                    let back = row.write(&said) == new;
                    let record = (!back).then(|| over::record(stated, &new));
                    choices.push(over_change(&[key], record));
                }
                // The config file wasn't read, so this is still a change over it.
                None if kept.is_some() && self.config.doubtful() => {
                    let record = kept.map(|stated| over::record(stated, &new));
                    choices.push(over_change(&[key], record));
                }
                None => {
                    choices.push(over_change(&[key], None));
                    choices.push(Change { path, value });
                }
            }
        }
        let ids: BTreeSet<&String> = (self.values.hotkeys.keys())
            .chain(self.written.hotkeys.keys())
            .collect();
        for id in ids {
            let new = self.values.hotkeys.get(id);
            if new == self.written.hotkeys.get(id) {
                continue;
            }
            let value = new.map(|keys| Value::from(keys.as_str()));
            let yours = value.clone().unwrap_or(Value::Null);
            let kept = hotkey_record(&self.user, id).and_then(|r| r.get("config"));
            let path = vec![HOTKEYS.key.into(), id.clone()];
            match self.config.hotkeys.get(id) {
                Some(stated) => {
                    let record = (new != Some(stated))
                        .then(|| over::record(&stated.as_str().into(), &yours));
                    choices.push(over_change(&[HOTKEYS.key, id], record));
                }
                None if kept.is_some() && self.config.doubtful() => {
                    let record = kept.map(|stated| over::record(stated, &yours));
                    choices.push(over_change(&[HOTKEYS.key, id], record));
                }
                None => {
                    choices.push(over_change(&[HOTKEYS.key, id], None));
                    choices.push(Change { path, value });
                }
            }
        }
        // Saying whether to autosave settles the doubt.
        if self.values.autosave.enabled != self.written.autosave.enabled {
            (self.cautious, self.unsure) = (false, false);
        }
        if self.cautious && !self.values.autosave.enabled && !choices.is_empty() {
            choices.push(Change {
                path: path_of(("autosave", "enabled")),
                value: Some(false.into()),
            });
        }
        self.commit(&choices, &remembered)
    }

    /// Makes the changes over what the files say now, and takes them up here.
    fn commit(&mut self, choices: &[Change], remembered: &[Change]) -> io::Result<()> {
        let spaces = self.workspace_changes();
        let apply = |doc: &mut Doc, changes: &[Change]| {
            for change in changes {
                put(doc, &change.path, change.value.as_ref());
            }
            keep_autosave(doc);
        };
        if let Some(path) = self.path.clone() {
            let _lock = lock(&path);
            let (mut doc, there) = match read_doc(&path) {
                Read::Doc(doc, _) => (doc, true),
                Read::Missing => (self.held(), false),
                Read::Malformed => {
                    let _ = fs::rename(&path, path.with_extension("json.bad"));
                    (self.held(), false)
                }
                Read::Unreadable => {
                    return Err(io::Error::other("preferences.json can’t be read."));
                }
            };
            let state = path.with_file_name(STATE);
            if !remembered.is_empty() {
                let mut next = match read_doc(&state) {
                    Read::Doc(doc, _) => doc,
                    _ => self.state.clone(),
                };
                for change in remembered {
                    put(&mut next, &change.path, change.value.as_ref());
                }
                write_doc(&state, &next)?;
            }
            let before = doc.clone();
            apply(&mut doc, choices);
            apply(&mut doc, &spaces);
            if !there || doc != before {
                write_doc(&path, &doc)?;
            }
        }
        apply(&mut self.user, choices);
        for change in remembered {
            put(&mut self.state, &change.path, change.value.as_ref());
        }
        self.workspaces.written = self.workspaces.saved.clone();
        self.workspaces.over_written = self.workspaces.over.clone();
        self.resolve();
        Ok(())
    }

    /// The preferences file as it was last read or written here.
    fn held(&self) -> Doc {
        let store = &self.workspaces;
        let mut doc = self.user.clone();
        if let Some(workspaces) = workspaces_value(store, &store.written) {
            doc.insert("workspaces".into(), workspaces);
        }
        if let Some(workspaces) = workspaces_value(store, &store.over_written) {
            let path = [OVER.to_owned(), "workspaces".to_owned()];
            put(&mut doc, &path, Some(&workspaces));
        }
        doc
    }

    fn workspace_changes(&self) -> Vec<Change> {
        let store = &self.workspaces;
        let mut changes = Vec::new();
        for (under, new, old) in [
            (None, &store.saved, &store.written),
            (Some(OVER), &store.over, &store.over_written),
        ] {
            let empty = Map::new();
            let keys: BTreeSet<&String> = new.keys().chain(old.keys()).collect();
            for key in keys {
                let new = new.get(key).unwrap_or(&empty);
                let old = old.get(key).unwrap_or(&empty);
                let names: BTreeSet<&String> = new.keys().chain(old.keys()).collect();
                for name in names {
                    if new.get(name) != old.get(name) {
                        let path =
                            under
                                .into_iter()
                                .chain(["workspaces", store.spelling(key), name]);
                        changes.push(Change {
                            path: path.map(Into::into).collect(),
                            value: new.get(name).cloned(),
                        });
                    }
                }
            }
        }
        changes
    }

    /// Returns the per-workspace override for `path`, or defaults if none are saved.
    pub fn workspace_prefs(&self, path: &Path) -> WorkspacePrefs {
        self.workspaces
            .get(&workspace_key(path))
            .cloned()
            .unwrap_or_default()
    }

    /// As [`Self::workspace_prefs`] for a canonical path, without touching the disk.
    pub fn canonical_workspace_prefs(&self, path: &Path) -> Option<&WorkspacePrefs> {
        self.workspaces.get(path.to_string_lossy().as_ref())
    }

    pub fn is_workspace_broken(&self, key: &str) -> bool {
        self.workspaces.is_broken(key)
    }

    /// Updates the per-workspace override for `path`, removing what is back to its default.
    /// Settings kept in the workspace are written at once. If that fails, [`Self::save`] says why.
    pub fn edit_workspace(&mut self, path: &Path, f: impl FnOnce(&mut WorkspacePrefs)) {
        self.workspaces.edit(&workspace_key(path), f);
    }

    /// Reads the workspace's own settings file.
    pub fn read_workspace(&mut self, path: &Path) -> Result<(), String> {
        if self.workspaces.read(&workspace_key(path))?
            && let Err(err) = self.save()
        {
            eprintln!("Hibi: Couldn’t save preferences. {err}");
        }
        Ok(())
    }
}

fn workspaces_value(store: &Store, entries: &BTreeMap<String, Doc>) -> Option<Value> {
    let map: Doc = entries
        .iter()
        .filter(|(_, saved)| !saved.is_empty())
        .map(|(key, saved)| (store.spelling(key).into(), Value::Object(saved.clone())))
        .collect();
    (!map.is_empty()).then_some(Value::Object(map))
}

/// Writes the split: the copy of the old file first and only once, then what moved, then what
/// stays. Stopping after any of them loses nothing, and reading again finishes the job.
fn keep_split(path: &Path, original: &[u8], user: &Doc, state: &Doc) -> io::Result<()> {
    let copy = path.with_file_name(BEFORE_SPLIT);
    if copy.symlink_metadata().is_err() {
        crate::write_atomic_bytes(&copy, original)?;
    }
    let at = path.with_file_name(STATE);
    let there = matches!(read_doc(&at), Read::Doc(doc, _) if doc == *state);
    if !there && !state.is_empty() {
        write_doc(&at, state)?;
    }
    write_doc(path, user)
}
