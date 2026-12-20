//! Obsidian vaults, as Electron's `workspace-obsidian.ts` reads them. Hibi only reads their
//! settings; the configuration folder is never written.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use serde_json::{Map, Value};

/// The vault settings Hibi follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vault {
    /// Rewrite links when a file moves. Off, the app asks each time.
    pub always_update_links: bool,
}

const MAX_CONFIG: u64 = 64 * 1024;

fn json_object(path: &Path) -> Option<Map<String, Value>> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() > MAX_CONFIG {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_CONFIG + 1)
        .read_to_string(&mut text)
        .ok()?;
    match serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// A renamed configuration folder has `app.json` and another of Obsidian's files, so an ordinary
/// `.tool/app.json` doesn't turn a folder into a vault.
fn is_configuration(folder: &Path) -> bool {
    json_object(&folder.join("app.json")).is_some()
        && [
            "appearance.json",
            "workspace.json",
            "workspace-mobile.json",
            "core-plugins.json",
            "community-plugins.json",
        ]
        .iter()
        .any(|name| {
            let path = folder.join(name);
            path.symlink_metadata()
                .is_ok_and(|info| info.is_file() && info.len() <= MAX_CONFIG)
                && fs::read_to_string(path).is_ok_and(|text| {
                    serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).is_ok()
                })
        })
}

/// The settings of the vault at `root`, or `None` when it isn't an Obsidian vault.
pub fn vault(root: &Path) -> Option<Vault> {
    let standard = root.join(".obsidian");
    let settings = match standard.symlink_metadata() {
        Ok(info) if info.is_dir() => Some(standard),
        // A link or a file there still marks a vault, read with the default settings.
        Ok(_) => None,
        Err(_) => {
            let mut folders: Vec<_> = fs::read_dir(root)
                .ok()?
                .flatten()
                .filter(|entry| {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    name.starts_with('.')
                        && ![".hibi", ".trash", ".git"].contains(&name.as_ref())
                        && entry.file_type().is_ok_and(|kind| kind.is_dir())
                })
                .map(|entry| entry.path())
                .filter(|folder| is_configuration(folder))
                .collect();
            if folders.is_empty() {
                return None;
            }
            // Between several, there is no telling which is in use.
            (folders.len() == 1).then(|| folders.remove(0))
        }
    };
    let saved = settings.and_then(|folder| json_object(&folder.join("app.json")));
    Some(Vault {
        always_update_links: saved.and_then(|app| app.get("alwaysUpdateLinks").cloned())
            != Some(Value::Bool(false)),
    })
}

/// Every file of the vault, as `/`-separated paths: links can point at any of them. Hidden
/// entries, `node_modules` and symbolic links are left out. A folder that can't be read fails,
/// because links inside it would be missed.
pub fn vault_files(root: &Path) -> io::Result<Vec<String>> {
    let mut files = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(root.join(&folder))? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let kind = entry.file_type()?;
            if name.starts_with('.') || name == "node_modules" || kind.is_symlink() {
                continue;
            }
            let path = if folder.is_empty() {
                name.to_owned()
            } else {
                format!("{folder}/{name}")
            };
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn a_vault_is_recognized_by_its_configuration_folder() {
        let dir = TempDir::new();
        dir.write("a.md", "");
        dir.write(".tool/app.json", "{}");
        assert_eq!(vault(dir.path()), None);

        dir.write(".config/app.json", "{\"alwaysUpdateLinks\": false}");
        dir.write(".config/workspace.json", "{}");
        let off = Some(Vault {
            always_update_links: false,
        });
        assert_eq!(vault(dir.path()), off);

        // The standard folder wins, and links update unless it says not to.
        dir.write(".obsidian/app.json", "\u{feff}{}");
        let on = Some(Vault {
            always_update_links: true,
        });
        assert_eq!(vault(dir.path()), on);
        dir.write(".obsidian/app.json", "broken");
        assert_eq!(vault(dir.path()), on);
    }

    #[test]
    fn vault_files_skip_hidden_entries_and_links() {
        let dir = TempDir::new();
        dir.write("a.md", "");
        dir.write("sub/b.png", "");
        dir.write(".obsidian/app.json", "{}");
        dir.write("node_modules/c.md", "");
        std::os::unix::fs::symlink(dir.path().join("sub"), dir.path().join("link")).unwrap();
        assert_eq!(vault_files(dir.path()).unwrap(), ["a.md", "sub/b.png"]);
    }
}
