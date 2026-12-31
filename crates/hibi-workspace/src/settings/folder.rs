//! A workspace's own file, `<workspace>/.hibi/workspace.json`.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

const FOLDER: &str = ".hibi";
const FILE: &str = "workspace.json";
const MAX_SIZE: u64 = 64 * 1024;

pub(super) fn file_path(root: &Path) -> PathBuf {
    root.join(FOLDER).join(FILE)
}

/// The workspace's own file, or nothing if it has none. Links are refused: a cloned folder must
/// not point Hibi at a file elsewhere.
pub(super) fn read_file(root: &Path) -> io::Result<Map<String, Value>> {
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
pub(super) fn write_file(root: &Path, file: &Map<String, Value>) -> io::Result<()> {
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
    crate::write_atomic(&path, &text)
}

pub(super) fn unreadable(root: &Path, err: &io::Error) -> String {
    format!(
        "Couldn’t read {}, so default workspace settings are in use. {err}",
        file_path(root).display()
    )
}
