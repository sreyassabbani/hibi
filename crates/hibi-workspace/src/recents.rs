use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::write_atomic;

/// Electron's welcome screen and menu list this many recent workspaces.
pub const MAX_SHOWN: usize = 5;

/// The recent-workspaces list in one JSON file, newest first. The format matches Electron's
/// `recent-workspaces.json`: an array of `{path, pinned, hidden}` records (bare path strings are
/// accepted too). The file belongs to the caller, so tests point it at a temporary folder.
#[derive(Clone, Debug)]
pub struct Recents {
    file: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Saved {
    path: PathBuf,
    pinned: bool,
    hidden: bool,
}

impl Recents {
    /// `directory` holds `recent-workspaces.json`.
    pub fn new(directory: &Path) -> Self {
        Self {
            file: directory.join("recent-workspaces.json"),
        }
    }

    /// Where Hibi Native keeps its files: `$HIBI_NATIVE_DATA_DIR`, or
    /// `~/Library/Application Support/Hibi Native`.
    pub fn default_directory() -> Option<PathBuf> {
        if let Some(dir) = std::env::var_os("HIBI_NATIVE_DATA_DIR") {
            return Some(dir.into());
        }
        let home = std::env::var_os("HOME")?;
        Some(Path::new(&home).join("Library/Application Support/Hibi Native"))
    }

    /// The workspaces to show, newest first, without hidden ones and at most [`MAX_SHOWN`].
    pub fn list(&self) -> Vec<PathBuf> {
        self.read()
            .into_iter()
            .filter(|item| !item.hidden)
            .take(MAX_SHOWN)
            .map(|item| item.path)
            .collect()
    }

    /// The workspace to reopen at launch: the newest one that still exists as a folder.
    pub fn last(&self) -> Option<PathBuf> {
        self.list().into_iter().find(|path| path.is_dir())
    }

    /// Moves `path` to the front, keeping its pinned state.
    pub fn remember(&self, path: &Path) -> std::io::Result<()> {
        let mut saved = self.read();
        let pinned = saved
            .iter()
            .find(|item| item.path == path)
            .is_some_and(|item| item.pinned);
        saved.retain(|item| item.path != path);
        saved.insert(
            0,
            Saved {
                path: path.to_owned(),
                pinned,
                hidden: false,
            },
        );
        self.write(&saved)
    }

    /// Drops `path` from the list, as Electron does when a workspace can't be opened any more.
    pub fn forget(&self, path: &Path) -> std::io::Result<()> {
        let mut saved = self.read();
        let before = saved.len();
        saved.retain(|item| item.path != path);
        if saved.len() == before {
            return Ok(());
        }
        self.write(&saved)
    }

    /// Follows a folder that moved from `from` to `to`, with the known folders inside it.
    pub fn relocate(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        let mut saved = self.read();
        let mut changed = false;
        for item in &mut saved {
            let Ok(below) = item.path.strip_prefix(from) else {
                continue;
            };
            item.path = if below.as_os_str().is_empty() {
                to.to_owned()
            } else {
                to.join(below)
            };
            changed = true;
        }
        if changed {
            self.write(&saved)?;
        }
        Ok(())
    }

    fn read(&self) -> Vec<Saved> {
        let Ok(text) = std::fs::read_to_string(&self.file) else {
            return Vec::new();
        };
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) else {
            return Vec::new();
        };
        let mut seen = Vec::new();
        let mut saved = Vec::new();
        for item in items {
            let path = match &item {
                Value::String(path) => Some(path.as_str()),
                Value::Object(map) => map.get("path").and_then(Value::as_str),
                _ => None,
            };
            let Some(path) = path else { continue };
            let path = PathBuf::from(path);
            if !path.is_absolute() || path.as_os_str().len() > 4096 || seen.contains(&path) {
                continue;
            }
            let flag = |key| item.get(key).and_then(Value::as_bool) == Some(true);
            saved.push(Saved {
                pinned: flag("pinned"),
                hidden: flag("hidden"),
                path: path.clone(),
            });
            seen.push(path);
        }
        saved
    }

    fn write(&self, saved: &[Saved]) -> std::io::Result<()> {
        if let Some(parent) = self.file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let items: Vec<_> = saved
            .iter()
            .map(|item| {
                json!({
                    "path": item.path.to_string_lossy(),
                    "pinned": item.pinned,
                    "hidden": item.hidden,
                })
            })
            .collect();
        write_atomic(&self.file, &Value::Array(items).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn remembers_newest_first_without_duplicates_and_persists() {
        let dir = TempDir::new();
        let recents = Recents::new(&dir.path().join("support"));
        assert!(recents.list().is_empty());
        for name in ["/a", "/b", "/c", "/a"] {
            recents.remember(Path::new(name)).unwrap();
        }
        let again = Recents::new(&dir.path().join("support"));
        assert_eq!(again.list(), ["/a", "/c", "/b"].map(PathBuf::from).to_vec());
        again.forget(Path::new("/c")).unwrap();
        assert_eq!(recents.list(), ["/a", "/b"].map(PathBuf::from).to_vec());
    }

    #[test]
    fn lists_five_and_reads_electron_files() {
        let dir = TempDir::new();
        dir.write(
            "recent-workspaces.json",
            r#"["/one", {"path":"/two","pinned":true}, {"path":"/hidden","hidden":true},
                {"path":"relative"}, 7, {"path":"/one"}, "/3", "/4", "/5", "/6"]"#,
        );
        let recents = Recents::new(dir.path());
        assert_eq!(
            recents.list(),
            ["/one", "/two", "/3", "/4", "/5"]
                .map(PathBuf::from)
                .to_vec()
        );
        recents.remember(Path::new("/two")).unwrap();
        let text = std::fs::read_to_string(dir.path().join("recent-workspaces.json")).unwrap();
        let first: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            first[0],
            json!({"path":"/two","pinned":true,"hidden":false})
        );
    }

    #[test]
    fn damaged_files_read_as_empty_and_last_skips_missing_folders() {
        let dir = TempDir::new();
        dir.write("recent-workspaces.json", "{not json");
        let recents = Recents::new(dir.path());
        assert!(recents.list().is_empty());
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        recents.remember(&real).unwrap();
        recents.remember(&dir.path().join("gone")).unwrap();
        assert_eq!(recents.last(), Some(real));
    }
}
