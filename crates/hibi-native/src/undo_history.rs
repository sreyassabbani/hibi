//! Keeps a note's undo tree past a restart, up to its last save. Each note's folder holds
//! `tree.json` and, so a rename or a deletion can be followed, `note` with its path.
//! `undo.json`, one line of Rune history, is what earlier builds wrote; it still loads.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rune::{TextEdit, rune_json};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::undo_tree::{Change, Step, Tree};

const TREE: &str = "tree.json";
const NOTE: &str = "note";
const MISSING: &str = "missing";
const LINE: &str = "undo.json";
const LINE_BYTES: u64 = 8 * 1024 * 1024;
const FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Notes saved longest ago lose their kept history first past this.
const TOTAL_BYTES: u64 = 64 * 1024 * 1024;
/// A note missing this long lets go of its kept history.
const MISSING_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Bytes of kept steps per note folder as of the last walk and the saves since, so a save looks
/// at every folder only when they may be past the total. Removals can leave it high, which
/// costs one walk. Anything that moves steps between folders has to reset it.
#[derive(Default)]
pub struct Sizes(Option<HashMap<PathBuf, u64>>);

impl Sizes {
    pub fn reset(&mut self) {
        self.0 = None;
    }
}

/// The folder under `root` that holds everything kept for the note at `path`.
pub fn directory(root: &Path, path: &Path) -> PathBuf {
    let key = Sha256::digest(path.as_os_str().as_encoded_bytes());
    root.join(format!("{key:x}"))
}

fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn read(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn encode(tree: &Tree) -> Value {
    let steps: Vec<Value> = tree
        .steps
        .iter()
        .map(|s| {
            json!([
                s.parent,
                s.change.at,
                s.change.removed,
                s.change.inserted,
                s.started,
                s.time,
                s.operations,
                s.joined,
                s.next,
                s.saved
            ])
        })
        .collect();
    json!({
        "format": 1, "hash": hash(&tree.text), "current": tree.current,
        "rootNext": tree.root_next, "rootSaved": tree.root_saved, "steps": steps,
    })
}

/// The stored tree, if it is whole and leads to `text`.
fn decode(value: &Value, text: &str) -> Option<Tree> {
    if value.get("format")?.as_u64()? != 1 || value.get("hash")?.as_str()? != hash(text) {
        return None;
    }
    let list = value.get("steps")?.as_array()?;
    if list.len() > 1024 {
        return None;
    }
    let index = |v: &Value, below: usize| -> Option<Option<usize>> {
        if v.is_null() {
            return Some(None);
        }
        let n = usize::try_from(v.as_u64()?).ok()?;
        (n < below).then_some(Some(n))
    };
    let mut tree = Tree::new(text);
    for (i, item) in list.iter().enumerate() {
        let [
            parent,
            at,
            removed,
            inserted,
            started,
            time,
            operations,
            joined,
            next,
            saved,
        ] = item.as_array()?.as_slice()
        else {
            return None;
        };
        tree.steps.push(Step {
            parent: index(parent, i)?,
            change: Change {
                at: usize::try_from(at.as_u64()?).ok()?,
                removed: removed.as_str()?.to_owned(),
                inserted: inserted.as_str()?.to_owned(),
            },
            started: started.as_u64()?,
            time: time.as_u64()?,
            operations: u32::try_from(operations.as_u64()?).ok()?,
            joined: joined.as_bool()?,
            next: index(next, list.len())?,
            saved: saved.as_u64(),
        });
    }
    tree.current = index(value.get("current")?, list.len())?;
    tree.root_next = index(value.get("rootNext")?, list.len())?;
    tree.root_saved = value.get("rootSaved")?.as_u64();
    // Redo only leads to a state's own child.
    let child =
        |from: Option<usize>, to: Option<usize>| to.is_none_or(|to| tree.steps[to].parent == from);
    let sound = child(None, tree.root_next)
        && tree
            .steps
            .iter()
            .enumerate()
            .all(|(i, s)| child(Some(i), s.next) && (s.parent.is_some() || !s.joined));
    (sound && tree.fits()).then_some(tree)
}

/// Gives a newly opened note its kept steps, in the tree and in Rune's history. Anything
/// unreadable leaves the note without them.
pub fn load(dir: &Path, edit: &mut TextEdit, tree: &mut Tree) {
    let kept = read(&dir.join(TREE), FILE_BYTES)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .and_then(|value| decode(&value, &edit.text));
    if let Some(mut kept) = kept {
        kept.revision = tree.revision + 1;
        if *tree.text == edit.text {
            kept.text = tree.text.clone();
        }
        *tree = kept;
        tree.project(edit);
        return;
    }
    if load_line(dir, edit) {
        let time = fs::metadata(dir.join(LINE))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |t| t.as_millis() as u64);
        tree.import(edit, time);
    }
}

/// An earlier build's `undo.json`.
fn load_line(dir: &Path, edit: &mut TextEdit) -> bool {
    let Some(bytes) = read(&dir.join(LINE), LINE_BYTES) else {
        return false;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return false;
    };
    let fits = rune_json::parse(text).is_ok_and(|parsed| {
        parsed.root().get("d").and_then(|node| node.as_str()) == Some(&edit.text)
    });
    fits && edit.restore_history_json_str(text)
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Removes a note's kept steps, leaving its saved versions.
pub fn forget(dir: &Path) -> io::Result<()> {
    for name in [TREE, LINE, NOTE, MISSING] {
        remove(&dir.join(name))?;
    }
    Ok(())
}

/// Writes the note's steps as of this save.
pub fn save(root: &Path, path: &Path, tree: &Tree, sizes: &mut Sizes) -> io::Result<()> {
    let dir = directory(root, path);
    if tree.steps.is_empty() {
        return forget(&dir);
    }
    let text = serde_json::to_string(&encode(tree))?;
    if text.len() as u64 > FILE_BYTES {
        return forget(&dir);
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    hibi_workspace::write_atomic(&dir.join(TREE), &text)?;
    hibi_workspace::write_atomic_bytes(&dir.join(NOTE), path.as_os_str().as_encoded_bytes())?;
    remove(&dir.join(LINE))?;
    remove(&dir.join(MISSING))?;
    evict(root, &dir, text.len() as u64, sizes, TOTAL_BYTES)
}

/// The note folders under `root`.
fn folders(root: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut folders = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let named = name
            .to_str()
            .is_some_and(|n| n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit()));
        if named && entry.file_type()?.is_dir() {
            folders.push(entry.path());
        }
    }
    Ok(folders)
}

/// Makes room once `newest` holds `written` bytes of steps.
fn evict(
    root: &Path,
    newest: &Path,
    written: u64,
    sizes: &mut Sizes,
    limit: u64,
) -> io::Result<()> {
    if let Some(known) = &mut sizes.0 {
        known.insert(newest.to_owned(), written);
        if known.values().sum::<u64>() <= limit {
            return Ok(());
        }
    }
    // Left unknown if anything below fails, so the next save looks again.
    sizes.0 = None;
    let mut kept = Vec::new();
    for dir in folders(root)? {
        for name in [TREE, LINE] {
            if let Ok(meta) = fs::metadata(dir.join(name)) {
                kept.push((meta.modified()?, meta.len(), dir.clone()));
            }
        }
    }
    let mut total: u64 = kept.iter().map(|(_, size, _)| size).sum();
    kept.sort();
    let mut known = HashMap::new();
    for (_, size, dir) in kept {
        if total > limit && dir != newest {
            forget(&dir)?;
            total -= size;
            known.remove(&dir);
        } else {
            *known.entry(dir).or_insert(0) += size;
        }
    }
    sizes.0 = Some(known);
    Ok(())
}

pub fn clear_all(root: &Path) -> io::Result<()> {
    folders(root)?.iter().try_for_each(|dir| forget(dir))
}

fn note_of(dir: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let bytes = read(&dir.join(NOTE), 64 * 1024)?;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

/// Kept steps follow a note, or every note under a folder, that moved inside Hibi.
pub fn relocate(root: &Path, from: &Path, to: &Path) -> io::Result<()> {
    for dir in folders(root)? {
        let Some(path) = note_of(&dir) else { continue };
        let Ok(below) = path.strip_prefix(from) else {
            continue;
        };
        let moved = if below.as_os_str().is_empty() {
            to.to_owned()
        } else {
            to.join(below)
        };
        let target = directory(root, &moved);
        if dir == target {
            hibi_workspace::write_atomic_bytes(
                &target.join(NOTE),
                moved.as_os_str().as_encoded_bytes(),
            )?;
            continue;
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&target)?;
        fs::rename(dir.join(TREE), target.join(TREE))?;
        hibi_workspace::write_atomic_bytes(
            &target.join(NOTE),
            moved.as_os_str().as_encoded_bytes(),
        )?;
        forget(&dir)?;
    }
    Ok(())
}

/// Kept steps go with notes Hibi moves to the trash.
pub fn trashed(root: &Path, path: &Path) -> io::Result<()> {
    forget(&directory(root, path))?;
    for dir in folders(root)? {
        if note_of(&dir).is_some_and(|note| note.starts_with(path)) {
            forget(&dir)?;
        }
    }
    Ok(())
}

/// Kept steps of notes missing for 30 days go, as a note on another Git branch comes back with
/// its history. A note counts as missing only when its folder holds something, so a drive that
/// isn't mounted loses nothing.
pub fn prune_missing(root: &Path, now: u64) -> io::Result<()> {
    for dir in folders(root)? {
        let Some(path) = note_of(&dir) else { continue };
        let marker = dir.join(MISSING);
        // iCloud Drive before macOS 14 swaps a note it evicts for `.name.icloud`.
        let evicted = path
            .file_name()
            .map(|name| path.with_file_name(format!(".{}.icloud", name.to_string_lossy())));
        let there = match path.try_exists() {
            Ok(false) => evicted.map_or(Ok(false), |evicted| evicted.try_exists()),
            there => there,
        };
        match there {
            Ok(true) => remove(&marker)?,
            Ok(false) => {
                let holds = path
                    .parent()
                    .and_then(|parent| fs::read_dir(parent).ok())
                    .is_some_and(|mut entries| entries.next().is_some());
                if !holds {
                    continue;
                }
                let since = read(&marker, 32)
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .and_then(|text| text.parse::<u64>().ok());
                match since {
                    Some(since) if now.saturating_sub(since) >= MISSING_MS => forget(&dir)?,
                    Some(_) => {}
                    None => hibi_workspace::write_atomic(&marker, &now.to_string())?,
                }
            }
            Err(_) => {}
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "undo_history_tests.rs"]
mod tests;
