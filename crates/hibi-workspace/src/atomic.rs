use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Replaces `path` with `text` so readers see the old bytes or the new bytes, never a mix.
///
/// Like Electron's workspace update, the bytes go to a hidden temporary file beside the target,
/// are flushed to disk, and then renamed over it. The target keeps its permissions. A failure
/// leaves the original untouched and removes the temporary file. The parent folder must exist.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    write_atomic_bytes(path, text.as_bytes())
}

pub fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write(path, bytes, Expect::Any).map(|_| ())
}

/// Replaces a file only if its bytes still match the saved version, or creates a file that
/// is expected to be missing. The check runs after staging the bytes, just before the rename.
pub fn write_atomic_if_unchanged(
    path: &Path,
    text: &str,
    expected: Option<&str>,
) -> io::Result<bool> {
    write(
        path,
        text.as_bytes(),
        expected.map_or(Expect::Missing, Expect::Text),
    )
}

enum Expect<'a> {
    Any,
    Missing,
    Text(&'a str),
}

fn write(path: &Path, bytes: &[u8], expected: Expect<'_>) -> io::Result<bool> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let parent = parent.unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let temporary: PathBuf = parent.join(format!(
        ".{}.{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let replaced = fs::metadata(path).ok();
    let mode = replaced.as_ref().map(|m| m.permissions());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        file.write_all(bytes)?;
        if let Some(mode) = mode {
            file.set_permissions(mode)?;
        }
        // Replacing a file must not make it look newly created.
        #[cfg(target_os = "macos")]
        if let Some(created) = replaced.as_ref().and_then(|m| m.created().ok()) {
            use std::os::macos::fs::FileTimesExt;
            let _ = file.set_times(fs::FileTimes::new().set_created(created));
        }
        file.sync_all()?;
        drop(file);
        if !matches!(expected, Expect::Any) {
            match (expected, fs::read(path)) {
                (Expect::Text(old), Ok(bytes)) if bytes == old.as_bytes() => {}
                (Expect::Missing, Err(err)) if err.kind() == io::ErrorKind::NotFound => {}
                (_, Ok(_)) => return Ok(false),
                (_, Err(err)) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
                (_, Err(err)) => return Err(err),
            }
        }
        fs::rename(&temporary, path)?;
        Ok(true)
    })();
    if !matches!(&result, Ok(true)) {
        let _ = fs::remove_file(&temporary);
        return result;
    }
    // Make the rename itself durable. Not every filesystem allows syncing a folder.
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use std::os::unix::fs::PermissionsExt;

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn replaces_bytes_keeps_mode_and_leaves_no_temporary_file() {
        let dir = TempDir::new();
        dir.write("a.md", "old");
        let path = dir.path().join("a.md");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        write_atomic(&path, "new ✓\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new ✓\n");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn creates_a_missing_file_and_fails_without_a_folder() {
        let dir = TempDir::new();
        let path = dir.path().join("fresh.md");
        write_atomic(&path, "hi").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hi");
        let err = write_atomic(&dir.path().join("missing/x.md"), "hi").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_failed_rename_keeps_the_original_and_cleans_up() {
        let dir = TempDir::new();
        // Renaming a file over a non-empty directory fails.
        let target = dir.path().join("taken.md");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("inside"), "x").unwrap();
        assert!(write_atomic(&target, "new").is_err());
        assert!(target.join("inside").exists());
        assert!(leftovers(dir.path()).is_empty());
    }
}
