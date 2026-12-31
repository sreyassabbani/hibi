//! The settings of each workspace, from all four places one can be set.
//!
//! [`Store`] caches every workspace read so far. Views only look at the cache. Hidden folders
//! aren't watched, so a folder's file is read again when its workspace opens, when its settings
//! page shows and before a change.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value};

use super::config::Config;
use super::folder::{file_path, read_file, unreadable, write_file};
use super::over::{self, Difference, Fate, Place};
use super::table::{WORKSPACE, WorkspacePrefs, workspace};
use super::{Source, expand_home, workspace_key};

type Entries = BTreeMap<String, Map<String, Value>>;

/// Settings by canonical workspace path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    /// The `workspaces` object of `preferences.json`: what stays on this Mac, and folder
    /// settings from before they moved that couldn't be written to their folder yet.
    pub(super) saved: Entries,
    /// `saved` as it was last written, so only what changed is written again.
    pub(super) written: Entries,
    /// Changes made over the config file, by workspace and name.
    pub(super) over: Entries,
    pub(super) over_written: Entries,
    /// How `preferences.json` spells a workspace, where it isn't the canonical path.
    spelled: BTreeMap<String, String>,
    /// What each folder's file said when it was last read.
    folders: Entries,
    config: Arc<Config>,
    /// What is in effect. A workspace with only defaults has no entry.
    known: BTreeMap<String, WorkspacePrefs>,
    /// Workspaces whose file couldn't be read, so it isn't reported twice or written over.
    broken: BTreeSet<String>,
    /// Why the last edit couldn't be written, for the save that follows it.
    failed: Option<String>,
    /// Never write a folder's file, as for `hibi-backup`.
    pub(super) read_only: bool,
}

impl Store {
    pub(super) fn new(saved: Option<&Value>, over: Option<&Value>, config: Arc<Config>) -> Self {
        let mut store = Self::default();
        store.saved = store.entries(saved);
        store.written = store.saved.clone();
        store.over = store.entries(over);
        store.over_written = store.over.clone();
        store.set_config(config);
        store
    }

    /// An object of objects by folder, as `preferences.json` keeps them.
    fn entries(&mut self, value: Option<&Value>) -> Entries {
        let entries = value.and_then(Value::as_object).into_iter().flatten();
        entries
            .filter_map(|(spelling, value)| {
                let key = if spelling.starts_with("~/") {
                    workspace_key(&expand_home(spelling))
                } else {
                    spelling.clone()
                };
                if key != *spelling {
                    self.spelled.insert(key.clone(), spelling.clone());
                }
                Some((key, value.as_object()?.clone()))
            })
            .collect()
    }

    pub(super) fn set_config(&mut self, config: Arc<Config>) {
        let before = std::mem::replace(&mut self.config, config);
        let keys: BTreeSet<String> = (self.saved.keys())
            .chain(self.over.keys())
            .chain(self.folders.keys())
            .chain(self.config.workspaces.keys())
            .chain(before.workspaces.keys())
            .cloned()
            .collect();
        for key in keys {
            self.remember(&key);
        }
    }

    /// Every folder something is said about.
    pub(super) fn keys(&self) -> Vec<String> {
        let keys: BTreeSet<&String> = (self.saved.keys())
            .chain(self.over.keys())
            .chain(self.config.workspaces.keys())
            .collect();
        keys.into_iter().cloned().collect()
    }

    /// How `preferences.json` names the workspace.
    pub(super) fn spelling<'a>(&'a self, key: &'a str) -> &'a str {
        self.spelled.get(key).map_or(key, String::as_str)
    }

    pub fn failure(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    pub fn get(&self, key: &str) -> Option<&WorkspacePrefs> {
        self.known.get(key)
    }

    pub fn is_broken(&self, key: &str) -> bool {
        self.broken.contains(key)
    }

    /// The value in effect for one workspace setting and where it came from. `None` when no
    /// place sets it for this workspace.
    fn found(&self, key: &str, name: &str) -> Option<(&Value, Source)> {
        let setting = workspace(name)?;
        let config = self.config.workspaces.get(key).and_then(|m| m.get(name));
        let saved = self.saved.get(key).and_then(|m| m.get(name));
        let folder = self.folders.get(key).and_then(|m| m.get(name));
        // A folder never sets what stays on this Mac.
        let folder = folder.filter(|_| setting.folder);
        let accepted = |value: &&Value| setting.kind.accepts(value);
        let record = self.over.get(key).and_then(|m| m.get(name));
        let changed = over::applies(record, config)
            .filter(|value| value.is_null() || setting.kind.accepts(value))
            .map(|value| {
                let over_file = config.map_or(Source::Settings, |_| Source::Changed);
                (value, over_file)
            });
        changed
            .or_else(|| config.map(|value| (value, Source::Config)))
            // Kept here: this Mac's own choice.
            .or_else(|| {
                let own = saved.filter(|_| !setting.folder).filter(accepted);
                own.map(|value| (value, Source::Settings))
            })
            .or_else(|| folder.filter(accepted).map(|value| (value, Source::Folder)))
            // A folder setting that hasn't moved into its folder yet.
            .or_else(|| {
                let readable = folder.is_none() && !self.broken.contains(key);
                let unmoved = saved.filter(|_| setting.folder && readable);
                unmoved
                    .filter(accepted)
                    .map(|value| (value, Source::Settings))
            })
    }

    /// Where the workspace's value of `name` comes from.
    pub fn source(&self, key: &str, name: &str) -> Source {
        self.found(key, name)
            .map_or(Source::Default, |(_, source)| source)
    }

    fn remember(&mut self, key: &str) {
        let effective: Map<String, Value> = WORKSPACE
            .iter()
            .filter_map(|setting| {
                let (value, _) = self.found(key, setting.key)?;
                Some((setting.key.to_owned(), value.clone()))
            })
            .collect();
        let prefs = WorkspacePrefs::decode(&effective);
        if prefs.is_default() {
            self.known.remove(key);
        } else {
            self.known.insert(key.to_owned(), prefs);
        }
    }

    /// Folder settings still kept in `preferences.json`.
    fn unmoved(&self, key: &str) -> Map<String, Value> {
        let saved = self.saved.get(key).into_iter().flatten();
        saved
            .filter(|(name, _)| workspace(name).is_some_and(|setting| setting.folder))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    fn forget_unmoved(&mut self, key: &str) {
        if let Some(saved) = self.saved.get_mut(key) {
            saved.retain(|name, _| !workspace(name).is_some_and(|setting| setting.folder));
        }
    }

    /// Reads the workspace's file, first moving older settings into it. A value already in the
    /// file wins. Returns whether settings left `preferences.json`, which then needs saving.
    pub(super) fn read(&mut self, key: &str) -> Result<bool, String> {
        let root = Path::new(key);
        let file = match read_file(root) {
            Ok(file) => file,
            Err(err) => {
                self.broken.insert(key.to_owned());
                self.folders.insert(key.to_owned(), Map::new());
                self.remember(key);
                return Err(unreadable(root, &err));
            }
        };
        self.broken.remove(key);
        let mut shared = self.unmoved(key);
        let older = !shared.is_empty() && !self.read_only;
        shared.extend(file.clone());
        // A folder that is missing or read-only keeps its old entry for next time.
        let moved = older && root.is_dir() && (shared == file || write_file(root, &shared).is_ok());
        if moved {
            self.forget_unmoved(key);
        }
        self.folders
            .insert(key.to_owned(), if moved { shared } else { file });
        self.remember(key);
        Ok(moved)
    }

    /// The config file's value for one workspace setting.
    fn stated(&self, key: &str, name: &str) -> Option<&Value> {
        self.config.workspaces.get(key).and_then(|m| m.get(name))
    }

    /// Changes a workspace's settings, over what its file says now. A failure is kept for
    /// [`Self::failure`] and changes nothing.
    pub(super) fn edit(&mut self, key: &str, f: impl FnOnce(&mut WorkspacePrefs)) {
        self.failed = None;
        let read = self.read(key);
        let before = self.known.get(key).cloned().unwrap_or_default();
        let mut after = before.clone();
        f(&mut after);
        let changed = (after.encode().into_iter())
            .zip(before.encode())
            .filter(|((_, new), (_, old))| new != old)
            .map(|((name, new), _)| (name, new));
        let (mut ordinary, mut records) = (Vec::new(), Vec::new());
        for (name, new) in changed {
            let record = self.over.get(key).and_then(|m| m.get(name));
            match self.stated(key, name) {
                // Back to what the file says, however the file spells it.
                Some(stated) if canonical(name, stated) == new => records.push((name, None)),
                Some(stated) => records.push((name, Some(over::record(stated, &new)))),
                None => match record.and_then(|r| r.get("config")) {
                    // The file wasn't read, so this is still a change over it.
                    Some(stated) if self.config.doubtful() => {
                        records.push((name, Some(over::record(stated, &new))));
                    }
                    _ => {
                        records.push((name, None));
                        ordinary.push((name, new));
                    }
                },
            }
        }
        if let Err(err) = self.write(key, read.map(|_| ()), ordinary) {
            self.failed = Some(err);
            return;
        }
        for (name, record) in records {
            self.record(key, name, record);
        }
        self.remember(key);
    }

    fn record(&mut self, key: &str, name: &str, record: Option<Value>) {
        match record {
            Some(record) => {
                let records = self.over.entry(key.to_owned()).or_default();
                records.insert(name.into(), record);
            }
            None => {
                if let Some(records) = self.over.get_mut(key) {
                    records.remove(name);
                }
            }
        }
    }

    /// Keeps ordinary choices: folder settings in the folder, the rest here.
    fn write(
        &mut self,
        key: &str,
        read: Result<(), String>,
        changed: Vec<(&'static str, Value)>,
    ) -> Result<(), String> {
        let default = WorkspacePrefs::default().encode();
        let unsaid = |name: &str, value: &Value| {
            value.is_null() || default.iter().any(|(n, v)| *n == name && v == value)
        };
        let in_folder = |name: &str| workspace(name).is_some_and(|setting| setting.folder);
        if changed.iter().any(|(name, _)| in_folder(name)) {
            let root = Path::new(key);
            read?;
            let mut file = self.unmoved(key);
            file.extend(read_file(root).map_err(|err| unreadable(root, &err))?);
            for (name, value) in changed.iter().filter(|(name, _)| in_folder(name)) {
                file.insert((*name).into(), value.clone());
            }
            // Nothing in the file says no more than the default.
            for (name, _) in &default {
                if in_folder(name) && file.get(*name).is_some_and(|v| unsaid(name, v)) {
                    file.remove(*name);
                }
            }
            write_file(root, &file)
                .map_err(|err| format!("Couldn’t write {}. {err}", file_path(root).display()))?;
            self.folders.insert(key.to_owned(), file);
            self.forget_unmoved(key);
        }
        let saved = self.saved.entry(key.to_owned()).or_default();
        for (name, value) in changed.into_iter().filter(|(name, _)| !in_folder(name)) {
            // Turning backups off is kept, so that `hibi-backup` stops too.
            if !unsaid(name, &value) || name == "backups" {
                saved.insert(name.into(), value);
            } else {
                saved.remove(name);
            }
        }
        Ok(())
    }

    /// Settles the changes made over the config file with what it says now. Returns whether
    /// anything is to be saved.
    pub(super) fn reconcile(&mut self) -> bool {
        let mut settled = false;
        for (key, records) in self.over.clone() {
            for (name, record) in records {
                let fate = over::fate(&record, self.stated(&key, &name), self.config.doubtful());
                match (fate, workspace(&name)) {
                    (Fate::Stays, _) | (_, None) => continue,
                    (Fate::Dropped, _) => {}
                    (Fate::Chosen(value), Some(setting)) => {
                        let read = self.read(&key).map(|_| ());
                        // A folder that can't take it keeps the record for next time.
                        if (setting.folder && !Path::new(&key).is_dir())
                            || self.write(&key, read, vec![(setting.key, value)]).is_err()
                        {
                            continue;
                        }
                    }
                }
                self.record(&key, &name, None);
                settled = true;
            }
            self.remember(&key);
        }
        settled
    }

    /// Where a workspace differs from the config file.
    pub(super) fn differences(&self) -> Vec<Difference> {
        let mut found = Vec::new();
        for (key, records) in &self.over {
            for (name, record) in records {
                let (Some(setting), Some(stated)) = (workspace(name), self.stated(key, name))
                else {
                    continue;
                };
                if let Some(yours) = over::applies(Some(record), Some(stated)) {
                    found.push(Difference {
                        place: Place::Workspace(key.clone(), setting.key),
                        yours: yours.clone(),
                        config: stated.clone(),
                    });
                }
            }
        }
        found
    }

    /// Takes the config file's value again, once saved.
    pub(super) fn go_back(&mut self, key: &str, name: &str) {
        self.record(key, name, None);
        self.remember(key);
    }

    /// The config file's value for one workspace setting, if it states one.
    pub fn config_value(&self, key: &str, name: &str) -> Option<&Value> {
        self.stated(key, name)
    }
}

/// `value` as this setting is written.
fn canonical(name: &str, value: &Value) -> Value {
    let one = Map::from_iter([(name.to_owned(), value.clone())]);
    let encoded = WorkspacePrefs::decode(&one).encode();
    let found = encoded.into_iter().find(|(n, _)| *n == name);
    found.map_or(Value::Null, |(_, value)| value)
}
