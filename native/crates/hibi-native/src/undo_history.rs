//! Persist Rune's validated undo/redo data alongside the saved buffer.
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use rune::{TextEdit, rune_json};

const FILE: &str = "undo.json";
const MAX_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn save(dir: &Path, edit: &TextEdit, enabled: bool) -> io::Result<()> {
    let path = dir.join(FILE);
    if !enabled {
        return remove(&path);
    }
    let Some(history) = edit.history_json(200, MAX_BYTES / 2) else {
        return remove(&path);
    };
    let bytes = rune_json::to_vec(&history).map_err(io::Error::other)?;
    if bytes.len() > MAX_BYTES || !dir.is_dir() {
        return remove(&path);
    }
    hibi_workspace::write_atomic_bytes(&path, &bytes)
}

pub(super) fn load(dir: &Path, edit: &mut TextEdit) {
    let mut bytes = Vec::new();
    let path = dir.join(FILE);
    if File::open(&path)
        .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .is_err()
        || bytes.len() > MAX_BYTES
    {
        return;
    }
    if let Ok(text) = std::str::from_utf8(&bytes)
        && let Ok(parsed) = rune_json::parse(text)
        && parsed.root().get("d").and_then(|node| node.as_str()) == Some(&edit.text)
    {
        edit.restore_history_json_str(text);
    }
}

pub(super) fn clear_all(root: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() && entry.file_name().to_str().is_some_and(valid_dir) {
            remove(&entry.path().join(FILE))?;
        }
    }
    Ok(())
}

fn valid_dir(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
