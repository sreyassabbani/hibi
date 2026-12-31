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
    pub(super) fn new(value: Option<&Value>, config: Arc<Config>) -> Self {
        let mut store = Self::default();
        for (spelling, value) in value.and_then(Value::as_object).into_iter().flatten() {
            if let Some(saved) = value.as_object() {
                let key = if spelling.starts_with("~/") {
                    workspace_key(&expand_home(spelling))
                } else {
                    spelling.clone()
                };
                if key != *spelling {
                    store.spelled.insert(key.clone(), spelling.clone());
                }
                store.saved.insert(key, saved.clone());
            }
        }
        store.written = store.saved.clone();
        store.set_config(config);
        store
    }

    pub(super) fn set_config(&mut self, config: Arc<Config>) {
        let before = std::mem::replace(&mut self.config, config);
        let keys: BTreeSet<String> = (self.saved.keys())
            .chain(self.folders.keys())
            .chain(self.config.workspaces.keys())
            .chain(before.workspaces.keys())
            .cloned()
            .collect();
        for key in keys {
            self.remember(&key);
        }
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
        config
            .map(|value| (value, Source::Config))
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

    /// Changes a workspace's settings, over what its file says now. What the config file sets
    /// stays. A failure is kept for [`Self::failure`] and changes nothing.
    pub(super) fn edit(&mut self, key: &str, f: impl FnOnce(&mut WorkspacePrefs)) {
        self.failed = None;
        let read = self.read(key);
        let before = self.known.get(key).cloned().unwrap_or_default();
        let mut after = before.clone();
        f(&mut after);
        let default = WorkspacePrefs::default().encode();
        let changed: Vec<_> = (after.encode().into_iter())
            .zip(before.encode())
            .zip(&default)
            .filter(|(((name, new), (_, old)), _)| {
                new != old && self.source(key, name) != Source::Config
            })
            .map(|(((name, new), _), (_, unsaid))| {
                (name, (!new.is_null() && new != *unsaid).then_some(new))
            })
            .collect();
        let in_folder = |name: &str| workspace(name).is_some_and(|setting| setting.folder);
        if changed.iter().any(|(name, _)| in_folder(name)) {
            let root = Path::new(key);
            let written = read.and_then(|_| {
                let mut file = self.unmoved(key);
                file.extend(read_file(root).map_err(|err| unreadable(root, &err))?);
                for (name, value) in changed.iter().filter(|(name, _)| in_folder(name)) {
                    match value {
                        Some(value) => file.insert((*name).into(), value.clone()),
                        None => file.remove(*name),
                    };
                }
                // Nothing in the file says no more than the default.
                for (name, unsaid) in &default {
                    if in_folder(name)
                        && file.get(*name).is_some_and(|v| v.is_null() || v == unsaid)
                    {
                        file.remove(*name);
                    }
                }
                write_file(root, &file).map_err(|err| {
                    format!("Couldn’t write {}. {err}", file_path(root).display())
                })?;
                Ok(file)
            });
            match written {
                Ok(file) => {
                    self.folders.insert(key.to_owned(), file);
                }
                Err(err) => {
                    self.failed = Some(err);
                    return;
                }
            }
            self.forget_unmoved(key);
        }
        let saved = self.saved.entry(key.to_owned()).or_default();
        for (name, value) in changed.into_iter().filter(|(name, _)| !in_folder(name)) {
            match value {
                Some(value) => saved.insert(name.into(), value),
                None => saved.remove(name),
            };
        }
        self.remember(key);
    }
}
