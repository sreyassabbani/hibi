//! Moving an entry together with the files whose links it changes, so a workspace is never left
//! half updated without saying so.
//!
//! Every new version is written beside its file before anything moves. If a later step fails, the
//! files already replaced get their old bytes back and the entry moves back. A file someone else
//! changed meanwhile is never overwritten: it is left as it is and named in the error.

use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{ops, write_atomic_bytes};

/// A file's new contents, planned from the contents `before`.
#[derive(Clone, Debug)]
pub struct Rewrite {
    /// The file's path before the move.
    pub path: String,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

/// `path` after `from` moved to `to`.
pub fn relocated(path: &str, from: &str, to: &str) -> String {
    match path.strip_prefix(from) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{to}{rest}"),
        _ => path.to_owned(),
    }
}

fn writable(path: &Path) -> bool {
    let Ok(info) = path.symlink_metadata() else {
        return false;
    };
    if info.permissions().mode() & 0o222 == 0 {
        return false;
    }
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a NUL-terminated string that outlives the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

fn changed_outside(path: &str) -> io::Error {
    io::Error::other(format!(
        "The file changed outside Hibi: {path}. Review it before renaming or moving."
    ))
}

fn unchanged(root: &Path, path: &str, expected: &[u8]) -> io::Result<()> {
    match fs::read(root.join(path)) {
        Ok(bytes) if bytes == expected => Ok(()),
        _ => Err(changed_outside(path)),
    }
}

/// Writes `bytes` to a new hidden file beside `path`, with its permissions, and returns its path
/// relative to the workspace.
fn stage(root: &Path, path: &str, bytes: &[u8]) -> io::Result<String> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let name = format!(
        ".hibi-{}-{}.tmp",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    );
    let staged = match path.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{name}"),
        None => name,
    };
    let target = root.join(&staged);
    let mode = fs::metadata(root.join(path))?.permissions();
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.set_permissions(mode))
        .and_then(|()| file.sync_all());
    if let Err(err) = written {
        let _ = fs::remove_file(target);
        return Err(err);
    }
    Ok(staged)
}

/// Moves `from` to `to` as [`ops::move_to`] does, then gives each rewritten file its new
/// contents. Either everything happens or the error says what was left changed.
pub fn move_rewriting(
    root: &Path,
    from: &str,
    to: &str,
    rewrites: &[Rewrite],
) -> io::Result<String> {
    move_with(root, from, to, rewrites, |_| {})
}

fn move_with(
    root: &Path,
    from: &str,
    to: &str,
    rewrites: &[Rewrite],
    mut before_commit: impl FnMut(&str),
) -> io::Result<String> {
    for rewrite in rewrites {
        unchanged(root, &rewrite.path, &rewrite.before)?;
        let file = root.join(&rewrite.path);
        let folder: PathBuf = file.parent().unwrap_or(root).to_owned();
        if !writable(&file) || !writable(&folder) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "Could not update links in {}: the file or its folder is read-only or not writable.",
                    rewrite.path
                ),
            ));
        }
    }
    let mut staged: Vec<String> = Vec::new();
    let discard = |staged: &[String]| {
        for path in staged {
            let _ = fs::remove_file(root.join(path));
        }
    };
    for rewrite in rewrites {
        match stage(root, &rewrite.path, &rewrite.after) {
            Ok(path) => staged.push(path),
            Err(err) => {
                discard(&staged);
                return Err(io::Error::new(
                    err.kind(),
                    format!(
                        "Could not stage link updates in {}. Check that its folder is writable. {err}",
                        rewrite.path
                    ),
                ));
            }
        }
    }
    let to = match ops::move_to(root, from, to) {
        Ok(to) => to,
        Err(err) => {
            discard(&staged);
            return Err(err);
        }
    };
    let mut committed = 0;
    let failure = rewrites.iter().zip(&staged).find_map(|(rewrite, staged)| {
        let target = relocated(&rewrite.path, from, &to);
        before_commit(&target);
        let commit = unchanged(root, &target, &rewrite.before)
            .and_then(|()| fs::rename(root.join(relocated(staged, from, &to)), root.join(&target)));
        match commit {
            Ok(()) => {
                committed += 1;
                None
            }
            Err(err) => Some(format!("Could not update links in {target}: {err}")),
        }
    });
    let Some(cause) = failure else {
        return Ok(to);
    };

    // Put everything back.
    let mut conflicts = Vec::new();
    for staged in &staged[committed..] {
        let _ = fs::remove_file(root.join(relocated(staged, from, &to)));
    }
    for rewrite in rewrites[..committed].iter().rev() {
        let target = relocated(&rewrite.path, from, &to);
        let restored = unchanged(root, &target, &rewrite.after)
            .and_then(|()| write_atomic_bytes(&root.join(&target), &rewrite.before));
        if restored.is_err() {
            conflicts.push(target);
        }
    }
    if ops::move_to(root, &to, from).is_err() {
        conflicts.push(to);
    }
    Err(io::Error::other(if conflicts.is_empty() {
        format!("The rename was rolled back. {cause}")
    } else {
        format!(
            "The rename could not finish. Changed files were preserved ({}). {cause}",
            conflicts.join(", ")
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn rewrite(dir: &TempDir, path: &str, after: &str) -> Rewrite {
        Rewrite {
            path: path.into(),
            before: fs::read(dir.path().join(path)).unwrap(),
            after: after.into(),
        }
    }

    fn read(dir: &TempDir, rel: &str) -> String {
        fs::read_to_string(dir.path().join(rel)).unwrap()
    }

    /// Every file below the folder, to show nothing was added or lost.
    fn files(dir: &TempDir) -> Vec<String> {
        let mut found = Vec::new();
        let mut folders = vec![dir.path().to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                if entry.path().is_dir() {
                    folders.push(entry.path());
                } else {
                    let path = entry.path();
                    let path = path.strip_prefix(dir.path()).unwrap();
                    found.push(path.display().to_string());
                }
            }
        }
        found.sort();
        found
    }

    fn fixture() -> TempDir {
        let dir = TempDir::new();
        dir.write("index.md", "[[a]]");
        dir.write("notes/a.md", "[[b]]");
        dir.write("notes/b.md", "b");
        dir.write("other/c.md", "[[a]]");
        dir
    }

    fn plan(dir: &TempDir) -> Vec<Rewrite> {
        vec![
            rewrite(dir, "index.md", "index new"),
            rewrite(dir, "notes/a.md", "a new"),
            rewrite(dir, "other/c.md", "c new"),
        ]
    }

    #[test]
    fn moves_and_rewrites_including_files_inside_the_moved_folder() {
        let dir = fixture();
        fs::set_permissions(
            dir.path().join("index.md"),
            fs::Permissions::from_mode(0o640),
        )
        .unwrap();
        let rewrites = plan(&dir);
        assert_eq!(
            move_rewriting(dir.path(), "notes", "kept", &rewrites).unwrap(),
            "kept"
        );
        assert_eq!(
            files(&dir),
            ["index.md", "kept/a.md", "kept/b.md", "other/c.md"]
        );
        assert_eq!(read(&dir, "index.md"), "index new");
        assert_eq!(read(&dir, "kept/a.md"), "a new");
        let mode = fs::metadata(dir.path().join("index.md"))
            .unwrap()
            .permissions();
        assert_eq!(mode.mode() & 0o777, 0o640);
    }

    #[test]
    fn a_case_only_rename_keeps_the_updates() {
        let dir = fixture();
        let rewrites = vec![rewrite(&dir, "notes/a.md", "a new")];
        move_rewriting(dir.path(), "notes/a.md", "notes/A.md", &rewrites).unwrap();
        assert_eq!(
            files(&dir),
            ["index.md", "notes/A.md", "notes/b.md", "other/c.md"]
        );
        assert_eq!(read(&dir, "notes/A.md"), "a new");
    }

    #[test]
    fn a_read_only_referrer_or_folder_changes_nothing() {
        for (path, mode, restore) in [("other/c.md", 0o444, 0o644), ("other", 0o555, 0o755)] {
            let dir = fixture();
            let rewrites = plan(&dir);
            let path = dir.path().join(path);
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            let err = move_rewriting(dir.path(), "notes/a.md", "a.md", &rewrites).unwrap_err();
            fs::set_permissions(&path, fs::Permissions::from_mode(restore)).unwrap();
            assert!(err.to_string().contains("other/c.md"), "{err}");
            assert_eq!(
                files(&dir),
                ["index.md", "notes/a.md", "notes/b.md", "other/c.md"]
            );
            assert_eq!(read(&dir, "index.md"), "[[a]]");
        }
    }

    #[test]
    fn a_taken_destination_or_a_file_changed_since_planning_changes_nothing() {
        let dir = fixture();
        let rewrites = plan(&dir);
        let err = move_rewriting(dir.path(), "notes/a.md", "other/c.md", &rewrites).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        dir.write("other/c.md", "someone else's edit");
        let err = move_rewriting(dir.path(), "notes/a.md", "a.md", &rewrites).unwrap_err();
        assert!(err.to_string().contains("changed outside Hibi"), "{err}");
        assert_eq!(
            files(&dir),
            ["index.md", "notes/a.md", "notes/b.md", "other/c.md"]
        );
        assert_eq!(read(&dir, "index.md"), "[[a]]");
    }

    #[test]
    fn a_failure_part_way_rolls_back_every_file_and_the_move() {
        let dir = fixture();
        let rewrites = plan(&dir);
        // Another app writes the last file between its check and its turn.
        let err = move_with(dir.path(), "notes/a.md", "a.md", &rewrites, |target| {
            if target == "other/c.md" {
                dir.write("other/c.md", "theirs");
            }
        })
        .unwrap_err();
        assert!(
            err.to_string().starts_with("The rename was rolled back."),
            "{err}"
        );
        assert_eq!(
            files(&dir),
            ["index.md", "notes/a.md", "notes/b.md", "other/c.md"]
        );
        assert_eq!(read(&dir, "index.md"), "[[a]]");
        assert_eq!(read(&dir, "notes/a.md"), "[[b]]");
        assert_eq!(read(&dir, "other/c.md"), "theirs");
    }

    #[test]
    fn a_rollback_keeps_and_names_what_changed_after_it_was_written() {
        let dir = fixture();
        let rewrites = plan(&dir);
        let err = move_with(dir.path(), "notes/a.md", "a.md", &rewrites, |target| {
            if target == "other/c.md" {
                dir.write("index.md", "edited after the update");
                dir.write("other/c.md", "theirs");
            }
        })
        .unwrap_err();
        let message = err.to_string();
        assert!(
            message.contains("Changed files were preserved (index.md)"),
            "{message}"
        );
        assert_eq!(read(&dir, "index.md"), "edited after the update");
        assert_eq!(read(&dir, "notes/a.md"), "[[b]]");
    }
}
