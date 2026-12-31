//! Each workspace's own settings, kept in `<workspace>/.hibi/workspace.json` so they travel with
//! the folder. Compiler paths are about this Mac, and a cloned folder must never choose which
//! program runs, so they stay in `preferences.json` and are never read from the workspace.
//!
//! [`Store`] caches the settings of every workspace read so far. Views only look at the cache.
//! Hidden folders aren't watched, so the file is read again when its workspace opens, when its
//! settings page shows and before a change.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::prefs::{Keybindings, workspace_key};
use crate::session::State;

const FOLDER: &str = ".hibi";
const FILE: &str = "workspace.json";
const MAX_SIZE: u64 = 64 * 1024;

/// How a setting is kept in JSON. `C` tells apart two ways of keeping one type.
trait Stored<C = ()>: Sized {
    fn read(value: &Value) -> Option<Self>;
    /// `Null` for a value that is only ever left out.
    fn write(&self) -> Value;
}

impl Stored for bool {
    fn read(value: &Value) -> Option<Self> {
        value.as_bool()
    }

    fn write(&self) -> Value {
        (*self).into()
    }
}

/// `displayMath` names the engine, and only Typst is ever written.
struct TypstMath;

impl Stored<TypstMath> for bool {
    fn read(value: &Value) -> Option<Self> {
        Some(value.as_str()? == "typst")
    }

    fn write(&self) -> Value {
        if *self { "typst".into() } else { Value::Null }
    }
}

impl Stored for Option<u32> {
    fn read(value: &Value) -> Option<Self> {
        value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
            .map(Some)
    }

    fn write(&self) -> Value {
        self.map_or(Value::Null, Value::from)
    }
}

impl Stored for Option<String> {
    fn read(value: &Value) -> Option<Self> {
        value
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| Some(s.into()))
    }

    fn write(&self) -> Value {
        self.clone().map_or(Value::Null, Value::from)
    }
}

impl Stored for Option<PathBuf> {
    fn read(value: &Value) -> Option<Self> {
        value
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| Some(s.into()))
    }

    fn write(&self) -> Value {
        self.as_ref()
            .map_or(Value::Null, |path| path.to_string_lossy().into())
    }
}

impl Stored for Option<Keybindings> {
    fn read(value: &Value) -> Option<Self> {
        value.as_str().and_then(Keybindings::from_id).map(Some)
    }

    fn write(&self) -> Value {
        self.map_or(Value::Null, |keys| keys.id().into())
    }
}

/// Declares the settings. A new one is one line: its field, default and JSON key. `shared`
/// settings are kept in the workspace, `local` ones on this Mac.
macro_rules! settings {
    (
        shared { $($(#[$a:meta])* $shared:ident: $st:ty = $sd:expr, $sk:literal $(as $sc:ty)?;)* }
        local { $($(#[$b:meta])* $local:ident: $lt:ty = $ld:expr, $lk:literal;)* }
    ) => {
        /// Per-workspace optional overrides.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct WorkspacePrefs {
            $($(#[$a])* pub $shared: $st,)*
            $($(#[$b])* pub $local: $lt,)*
        }

        impl Default for WorkspacePrefs {
            fn default() -> Self {
                Self { $($shared: $sd,)* $($local: $ld,)* }
            }
        }

        impl WorkspacePrefs {
            const SHARED: &[&str] = &[$($sk),*];

            fn decode(shared: &Map<String, Value>, local: &Map<String, Value>) -> Self {
                let default = Self::default();
                Self {
                    $($shared: shared
                        .get($sk)
                        .and_then(<$st as Stored<$($sc)?>>::read)
                        .unwrap_or(default.$shared),)*
                    $($local: local
                        .get($lk)
                        .and_then(<$lt as Stored>::read)
                        .unwrap_or(default.$local),)*
                }
            }

            fn same_shared(&self, other: &Self) -> bool {
                true $(&& self.$shared == other.$shared)*
            }

            /// Puts the shared settings that differ from `before` into `file`, and takes out
            /// every one that says no more than the default. Other keys and values stay.
            fn update_shared(&self, before: &Self, file: &mut Map<String, Value>) {
                let default = Self::default();
                $(
                    if self.$shared != before.$shared {
                        file.insert($sk.into(), <$st as Stored<$($sc)?>>::write(&self.$shared));
                    }
                    let unsaid = <$st as Stored<$($sc)?>>::write(&default.$shared);
                    if file.get($sk).is_some_and(|v| v.is_null() || *v == unsaid) {
                        file.remove($sk);
                    }
                )*
            }

            fn update_local(&self, saved: &mut Map<String, Value>) {
                let default = Self::default();
                $(
                    if self.$local == default.$local {
                        saved.remove($lk);
                    } else {
                        saved.insert($lk.into(), Stored::<()>::write(&self.$local));
                    }
                )*
            }
        }
    };
}

settings! {
    shared {
        keys: Option<Keybindings> = None, "keybindings";
        typst_display_math: bool = false, "displayMath" as TypstMath;
        /// Auto-detect and offer `justfile` recipes for this workspace.
        justfile_enabled: bool = true, "justfileEnabled";
        build_recipe: Option<String> = None, "buildRecipe";
        export_recipe: Option<String> = None, "exportRecipe";
        clean_recipe: Option<String> = None, "cleanRecipe";
        /// `@` links to daily notes and Open today's daily note.
        daily_notes: bool = false, "dailyNotes";
        /// Today's note lists the notes changed today. Only with daily notes on.
        daily_log: bool = false, "dailyLog";
    }
    local {
        typst: Option<PathBuf> = None, "typst";
        tectonic: Option<PathBuf> = None, "tectonic";
        /// Git backups. All of them are about this Mac: a cloned folder must not start
        /// pushing, or name a program to run.
        backups: bool = false, "backups";
        /// Minutes between runs, when it isn't 30.
        backup_minutes: Option<u32> = None, "backupMinutes";
        backup_by_command: bool = false, "backupByCommand";
        backup_command: Option<String> = None, "backupCommand";
    }
}

impl WorkspacePrefs {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn file_path(root: &Path) -> PathBuf {
    root.join(FOLDER).join(FILE)
}

/// The workspace's own file, or nothing if it has none. Links are refused: a cloned folder must
/// not point Hibi at a file elsewhere.
fn read_file(root: &Path) -> io::Result<Map<String, Value>> {
    let invalid = |why: &str| io::Error::new(ErrorKind::InvalidData, why.to_owned());
    let info = |path: &Path| match path.symlink_metadata() {
        Ok(info) => Ok(Some(info)),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(err) => Err(err),
    };
    match info(&root.join(FOLDER))? {
        None => return Ok(Map::new()),
        Some(folder) if !folder.is_dir() => return Err(invalid("`.hibi` isn’t a folder.")),
        Some(_) => {}
    }
    let path = file_path(root);
    match info(&path)? {
        None => return Ok(Map::new()),
        Some(file) if !file.is_file() => return Err(invalid("It isn’t a regular file.")),
        Some(file) if file.len() > MAX_SIZE => return Err(invalid("It is too large.")),
        Some(_) => {}
    }
    let text = fs::read_to_string(path)?;
    match serde_json::from_str(text.trim_start_matches('\u{feff}'))? {
        Value::Object(object) => Ok(object),
        _ => Err(invalid("It isn’t a JSON object.")),
    }
}

/// Saves `file`, or removes it and then its empty folder when there is nothing to keep. The
/// workspace folder itself is never created.
fn write_file(root: &Path, file: &Map<String, Value>) -> io::Result<()> {
    let path = file_path(root);
    let folder = root.join(FOLDER);
    if file.is_empty() {
        match fs::remove_file(path) {
            Err(err) if err.kind() != ErrorKind::NotFound => return Err(err),
            _ => {}
        }
        // Fails, rightly, when something else is in it.
        let _ = fs::remove_dir(folder);
        return Ok(());
    }
    match fs::create_dir(folder) {
        Err(err) if err.kind() != ErrorKind::AlreadyExists => return Err(err),
        _ => {}
    }
    let mut text = serde_json::to_string_pretty(file)?;
    text.push('\n');
    hibi_workspace::write_atomic(&path, &text)
}

fn unreadable(root: &Path, err: &io::Error) -> String {
    format!(
        "Couldn’t read {}, so default workspace settings are in use. {err}",
        file_path(root).display()
    )
}

/// Settings by canonical workspace path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    /// The `workspaces` object of `preferences.json`: compiler paths, and shared settings from
    /// before they moved that couldn't be written to their folder yet.
    saved: BTreeMap<String, Map<String, Value>>,
    /// What is in effect. A workspace with only defaults has no entry.
    known: BTreeMap<String, WorkspacePrefs>,
    /// Workspaces whose file couldn't be read, so it isn't reported twice or written over.
    broken: BTreeSet<String>,
    /// Why the last edit couldn't be written, for the save that follows it.
    failed: Option<String>,
}

impl Store {
    pub fn from_json(value: Option<&Value>) -> Self {
        let mut store = Self::default();
        for (key, value) in value.and_then(Value::as_object).into_iter().flatten() {
            if let Some(saved) = value.as_object() {
                store.saved.insert(key.clone(), saved.clone());
                store.remember(key, WorkspacePrefs::decode(saved, saved));
            }
        }
        store
    }

    pub fn to_json(&self) -> Option<Value> {
        let map: Map<String, Value> = self
            .saved
            .iter()
            .filter(|(_, saved)| !saved.is_empty())
            .map(|(key, saved)| (key.clone(), Value::Object(saved.clone())))
            .collect();
        (!map.is_empty()).then_some(Value::Object(map))
    }

    pub fn failure(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    pub fn get(&self, key: &str) -> Option<&WorkspacePrefs> {
        self.known.get(key)
    }

    fn remember(&mut self, key: &str, prefs: WorkspacePrefs) {
        if prefs.is_default() {
            self.known.remove(key);
        } else {
            self.known.insert(key.to_owned(), prefs);
        }
    }

    /// Shared settings still kept in `preferences.json`.
    fn unmoved(&self, key: &str) -> Map<String, Value> {
        let saved = self.saved.get(key).into_iter().flatten();
        saved
            .filter(|(name, _)| WorkspacePrefs::SHARED.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    fn forget_unmoved(&mut self, key: &str) {
        if let Some(saved) = self.saved.get_mut(key) {
            saved.retain(|name, _| !WorkspacePrefs::SHARED.contains(&name.as_str()));
        }
    }

    fn cache(&mut self, key: &str, shared: &Map<String, Value>) {
        let empty = Map::new();
        let local = self.saved.get(key).unwrap_or(&empty);
        let prefs = WorkspacePrefs::decode(shared, local);
        self.remember(key, prefs);
    }

    /// Reads the workspace's file, first moving older settings into it. A value already in the
    /// file wins. Returns whether settings left `preferences.json`, which then needs saving.
    pub fn read(&mut self, key: &str) -> Result<bool, String> {
        let root = Path::new(key);
        let file = match read_file(root) {
            Ok(file) => file,
            Err(err) => {
                self.broken.insert(key.to_owned());
                self.cache(key, &Map::new());
                return Err(unreadable(root, &err));
            }
        };
        self.broken.remove(key);
        let mut shared = self.unmoved(key);
        let older = !shared.is_empty();
        shared.extend(file.clone());
        // A folder that is missing or read-only keeps its old entry for next time.
        let moved = older && root.is_dir() && (shared == file || write_file(root, &shared).is_ok());
        if moved {
            self.forget_unmoved(key);
        }
        self.cache(key, &shared);
        Ok(moved)
    }

    pub fn is_broken(&self, key: &str) -> bool {
        self.broken.contains(key)
    }

    /// Changes a workspace's settings, over what its file says now. A failure is kept for
    /// [`Self::failure`] and changes nothing.
    pub fn edit(&mut self, key: &str, f: impl FnOnce(&mut WorkspacePrefs)) {
        self.failed = None;
        let read = self.read(key);
        let before = self.known.get(key).cloned().unwrap_or_default();
        let mut after = before.clone();
        f(&mut after);
        if !after.same_shared(&before) {
            let root = Path::new(key);
            let written = read.and_then(|_| {
                let mut file = self.unmoved(key);
                file.extend(read_file(root).map_err(|err| unreadable(root, &err))?);
                after.update_shared(&before, &mut file);
                write_file(root, &file)
                    .map_err(|err| format!("Couldn’t write {}. {err}", file_path(root).display()))
            });
            if let Err(err) = written {
                self.failed = Some(err);
                return;
            }
            self.forget_unmoved(key);
        }
        after.update_local(self.saved.entry(key.to_owned()).or_default());
        self.remember(key, after);
    }
}

impl State {
    /// Reads a workspace's settings. Returns why its file couldn't be read.
    pub(crate) fn read_workspace_prefs(&mut self, root: &Path) -> Option<String> {
        self.ui.prefs.read_workspace(root).err()
    }

    /// Reads the settings of the open workspace and every recent one.
    pub(crate) fn read_known_workspace_prefs(&mut self) {
        let open = self.workspace.as_ref().map(|ws| ws.root.clone());
        for root in open.iter().chain(&self.recent) {
            // The one that is shown reports its own problem.
            let _ = self.ui.prefs.read_workspace(root);
        }
    }

    /// Picks up outside changes as Settings shows the workspaces, or one of them.
    pub(crate) fn workspace_settings_shown(&mut self, selected: Option<&Path>) {
        self.read_known_workspace_prefs();
        self.ui.error = selected
            .filter(|path| self.ui.prefs.workspaces.is_broken(&workspace_key(path)))
            .and_then(|path| self.read_workspace_prefs(path));
    }
}

#[cfg(test)]
#[path = "workspace_prefs_tests.rs"]
mod tests;
