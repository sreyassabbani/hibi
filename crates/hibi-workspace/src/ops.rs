//! Creating, renaming, moving, copying and trashing workspace entries.
//!
//! Paths are `/`-separated and relative to the workspace root, as in [`crate::Entry`]. Every
//! function checks that both ends stay inside the root and never replaces an existing item, as in
//! Electron's `workspace-actions.ts`. Error messages are written for people.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::scan::is_document_name;

fn refuse<T>(message: &str) -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::InvalidInput, message))
}

const TAKEN: &str = "A file or folder exists at that location. Choose another name or location.";

/// Whether `name` can name a workspace file or folder.
///
/// Windows forbids double quotes in filenames; Unix/macOS allows them, and users can already have
/// quoted notes on disk, so Unix only rejects characters that are unsafe on Unix or for sync.
pub fn validate_name(name: &str) -> io::Result<()> {
    let stem = name.split('.').next().unwrap_or("").to_lowercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
    };
    #[cfg(unix)]
    let bad_char = |c: char| r#"\/<>:|?*"#.contains(c) || c.is_control();
    #[cfg(not(unix))]
    let bad_char = |c: char| r#"\/<>:"|?*"#.contains(c) || c.is_control();
    if name.is_empty()
        || name.starts_with('.')
        || name == "node_modules"
        || name.contains(bad_char)
        || name.ends_with(['.', ' '])
        || name.len() > 255
        || ["con", "prn", "aux", "nul"].contains(&stem.as_str())
        || numbered("com")
        || numbered("lpt")
    {
        return refuse("Choose a file or folder name without slashes or reserved characters.");
    }
    Ok(())
}

/// The absolute path of `rel`, whose folder must exist inside `root` without leaving it through
/// a symbolic link. An empty `rel` is the root itself.
fn resolve(root: &Path, rel: &str) -> io::Result<PathBuf> {
    if rel.is_empty() {
        return Ok(root.to_owned());
    }
    const OUTSIDE: &str = "Choose a file or folder inside this workspace.";
    if rel
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return refuse(OUTSIDE);
    }
    let path = root.join(rel);
    let parent = path.parent().expect("a joined path has a parent");
    let parent = parent.canonicalize().map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => io::Error::new(err.kind(), "That folder does not exist."),
        _ => err,
    })?;
    if !parent.starts_with(root.canonicalize()?) {
        return refuse(OUTSIDE);
    }
    Ok(path)
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let parts: Vec<_> = rel.iter().map(OsStr::to_string_lossy).collect();
    parts.join("/")
}

/// `parent/name`, or `parent/stem 2.ext` and so on when that is taken.
fn unused(parent: &Path, name: &str) -> PathBuf {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|n| match n {
            1 => parent.join(name),
            n => parent.join(format!("{stem} {n}{extension}")),
        })
        .find(|path| !exists(path))
        .expect("an endless supply of names")
}

/// Creates an empty note in the folder `parent` and returns its path.
pub fn create_file(root: &Path, parent: &str, name: &str) -> io::Result<String> {
    let path = unused(&resolve_folder(root, parent)?, name);
    fs::File::create_new(&path)?;
    Ok(relative(root, &path))
}

pub fn create_folder(root: &Path, parent: &str, name: &str) -> io::Result<String> {
    let path = unused(&resolve_folder(root, parent)?, name);
    fs::create_dir(&path)?;
    Ok(relative(root, &path))
}

fn resolve_folder(root: &Path, rel: &str) -> io::Result<PathBuf> {
    let path = resolve(root, rel)?;
    if !path.symlink_metadata()?.is_dir() {
        return refuse("Choose a folder.");
    }
    Ok(path)
}

/// Gives an entry a new name in its folder. A file keeps its extension when the name has none.
pub fn rename(root: &Path, rel: &str, name: &str) -> io::Result<String> {
    move_to(root, rel, &renamed(root, rel, name)?)
}

/// Where renaming `rel` to `name` would put it.
pub fn renamed(root: &Path, rel: &str, name: &str) -> io::Result<String> {
    validate_name(name)?;
    let from = resolve(root, rel)?;
    let mut name = name.to_owned();
    if from.is_file()
        && Path::new(&name).extension().is_none()
        && let Some(extension) = from.extension()
    {
        name = format!("{name}.{}", extension.to_string_lossy());
    }
    Ok(relative(root, &from.with_file_name(&name)))
}

/// Moves an entry to `destination`, which includes its new name.
pub fn move_to(root: &Path, rel: &str, destination: &str) -> io::Result<String> {
    let (from, to, same_item) = checked(root, rel, destination)?;
    if from != to {
        if same_item {
            fs::rename(&from, &to)?;
        } else {
            rename_exclusive(&from, &to)?;
        }
    }
    Ok(relative(root, &to))
}

/// Whether [`move_to`] would be refused, without moving anything.
pub fn check_move(root: &Path, rel: &str, destination: &str) -> io::Result<()> {
    checked(root, rel, destination).map(|_| ())
}

/// Both ends of a move, and whether they are one item on disk.
fn checked(root: &Path, rel: &str, destination: &str) -> io::Result<(PathBuf, PathBuf, bool)> {
    let from = resolve(root, rel)?;
    let to = resolve(root, destination)?;
    let from_name = from.file_name().unwrap_or_default();
    let to_name = to.file_name().unwrap_or_default();
    if from_name != to_name {
        validate_name(&to_name.to_string_lossy())?;
    } else if to_name.is_empty() || to_name.to_string_lossy().contains(['/', '\0']) {
        return refuse("Choose a file or folder name without slashes or reserved characters.");
    }
    if from == to {
        return Ok((from, to, true));
    }
    check_target(&from, &to)?;
    // On a case-insensitive disk, changing only a name's case finds the item itself there. Two
    // names of one hard-linked file are not that: renaming between them would do nothing.
    let case_only = from.parent() == to.parent()
        && from.file_name().zip(to.file_name()).is_some_and(|(a, b)| {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        });
    let same_item = case_only
        && match (from.symlink_metadata(), to.symlink_metadata()) {
            (Ok(a), Ok(b)) => {
                use std::os::unix::fs::MetadataExt;
                (a.dev(), a.ino()) == (b.dev(), b.ino())
            }
            _ => false,
        };
    if !same_item && exists(&to) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, TAKEN));
    }
    Ok((from, to, same_item))
}

fn check_target(from: &Path, to: &Path) -> io::Result<()> {
    let folder = from.symlink_metadata()?.is_dir();
    if folder && to.starts_with(from) {
        return refuse("A folder cannot be placed inside itself. Choose another location.");
    }
    // A note that stopped being one would leave the sidebar. Other files can have any name.
    let name = |path: &Path| is_document_name(&path.to_string_lossy());
    if !folder && name(from) && !name(to) {
        return refuse("Use a supported file extension: .md, .markdown, .txt or .typ.");
    }
    Ok(())
}

/// Renames in one step that fails if anything is at `to`, even if it appeared a moment ago.
#[cfg(target_os = "macos")]
fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let from_c = CString::new(from.as_os_str().as_bytes())?;
    let to_c = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both arguments are NUL-terminated strings that outlive the call.
    if unsafe { libc::renamex_np(from_c.as_ptr(), to_c.as_ptr(), libc::RENAME_EXCL) } == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::EEXIST) => Err(io::Error::new(io::ErrorKind::AlreadyExists, TAKEN)),
        // Some network and FAT disks can't do it in one step.
        Some(libc::ENOTSUP) => rename_checked(from, to),
        _ => Err(err),
    }
}

#[cfg(not(target_os = "macos"))]
fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    rename_checked(from, to)
}

fn rename_checked(from: &Path, to: &Path) -> io::Result<()> {
    if exists(to) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, TAKEN));
    }
    fs::rename(from, to)
}

/// Copies an entry to `destination`, which includes its new name.
pub fn copy_to(root: &Path, rel: &str, destination: &str) -> io::Result<String> {
    let from = resolve(root, rel)?;
    let to = resolve(root, destination)?;
    let from_name = from.file_name().unwrap_or_default();
    let to_name = to.file_name().unwrap_or_default();
    if from_name != to_name {
        validate_name(&to_name.to_string_lossy())?;
    } else if to_name.is_empty() || to_name.to_string_lossy().contains(['/', '\0']) {
        return refuse("Choose a file or folder name without slashes or reserved characters.");
    }
    check_target(&from, &to)?;
    copy(&from, &to)?;
    Ok(relative(root, &to))
}

/// Copies an entry beside itself as `name copy`.
pub fn duplicate(root: &Path, rel: &str) -> io::Result<String> {
    let from = resolve(root, rel)?;
    let (stem, extension) = match (from.is_file(), from.extension()) {
        (true, Some(extension)) => (
            from.file_stem().unwrap_or_default(),
            format!(".{}", extension.to_string_lossy()),
        ),
        _ => (from.file_name().unwrap_or_default(), String::new()),
    };
    let name = format!("{} copy{extension}", stem.to_string_lossy());
    let to = unused(from.parent().unwrap_or(root), &name);
    copy(&from, &to)?;
    Ok(relative(root, &to))
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let taken = |err: io::Error| match err.kind() {
        io::ErrorKind::AlreadyExists => io::Error::new(err.kind(), TAKEN),
        _ => err,
    };
    let meta = from.symlink_metadata()?;
    if meta.is_symlink() {
        return refuse(
            "Symbolic links cannot be copied. Copy the original file or folder instead.",
        );
    }
    if meta.is_dir() {
        // List the folder first: the copy may land inside a folder being read.
        let children = fs::read_dir(from)?.collect::<io::Result<Vec<_>>>()?;
        fs::create_dir(to).map_err(taken)?;
        for child in children {
            copy(&child.path(), &to.join(child.file_name()))?;
        }
    } else {
        let mut source = fs::File::open(from)?;
        let mut target = fs::File::create_new(to).map_err(taken)?;
        io::copy(&mut source, &mut target)?;
    }
    fs::set_permissions(to, meta.permissions())
}

/// The absolute path of an existing entry, for the clipboard, Finder and [`trash`].
pub fn locate(root: &Path, rel: &str) -> io::Result<PathBuf> {
    let path = resolve(root, rel)?;
    path.symlink_metadata()?;
    Ok(path)
}

/// Moves `path` to the system Trash, where it can be put back.
#[cfg(target_os = "macos")]
pub fn trash(path: &Path) -> io::Result<()> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut context = trash::TrashContext::default();
    // The default asks Finder to do it, which needs permission to control Finder.
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(path).map_err(io::Error::other)
}

#[cfg(not(target_os = "macos"))]
pub fn trash(path: &Path) -> io::Result<()> {
    trash::delete(path).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn read(dir: &TempDir, rel: &str) -> String {
        fs::read_to_string(dir.path().join(rel)).unwrap()
    }

    #[test]
    fn creates_with_the_next_free_name() {
        let dir = TempDir::new();
        dir.write("notes/a.md", "");
        let root = dir.path();
        assert_eq!(
            create_file(root, "notes", "untitled.md").unwrap(),
            "notes/untitled.md"
        );
        assert_eq!(
            create_file(root, "notes", "untitled.md").unwrap(),
            "notes/untitled 2.md"
        );
        assert_eq!(create_folder(root, "", "untitled").unwrap(), "untitled");
        assert_eq!(create_folder(root, "", "untitled").unwrap(), "untitled 2");
        assert!(create_file(root, "notes/a.md", "x.md").is_err());
    }

    #[test]
    fn rename_keeps_the_extension_and_never_replaces() {
        let dir = TempDir::new();
        dir.write("a.md", "a");
        dir.write("b.md", "b");
        let root = dir.path();
        let err = rename(root, "a.md", "b").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            (read(&dir, "a.md"), read(&dir, "b.md")),
            ("a".into(), "b".into())
        );
        assert_eq!(rename(root, "a.md", "c").unwrap(), "c.md");
        assert_eq!(rename(root, "c.md", "C.md").unwrap(), "C.md");
        assert_eq!(read(&dir, "C.md"), "a");
        assert!(rename(root, "b.md", "b.png").is_err());
        for bad in [
            "",
            ".x",
            "a/b",
            "nul.md",
            "com1",
            "x.",
            "node_modules",
            "a:b",
        ] {
            assert!(rename(root, "b.md", bad).is_err(), "{bad:?}");
        }
        assert!(validate_name("company.md").is_ok());
        #[cfg(unix)]
        assert!(validate_name("\"spooky action at a distance\".md").is_ok());
    }

    #[test]
    fn moves_and_copies_stay_inside_the_workspace() {
        let dir = TempDir::new();
        dir.write("root/one/a.md", "a");
        dir.write("root/two/b.md", "b");
        dir.write("outside.md", "out");
        std::os::unix::fs::symlink(dir.path(), dir.path().join("root/escape")).unwrap();
        let root = &dir.path().join("root");
        assert_eq!(move_to(root, "one/a.md", "two/a.md").unwrap(), "two/a.md");
        assert!(move_to(root, "two/a.md", "two/b.md").is_err());
        assert!(move_to(root, "two", "two/inner").is_err());
        for bad in [
            "../a.md",
            "/tmp/a.md",
            "two/../../a.md",
            "escape/a.md",
            "missing/a.md",
        ] {
            assert!(move_to(root, "two/a.md", bad).is_err(), "{bad}");
        }
        assert_eq!(copy_to(root, "two", "copied").unwrap(), "copied");
        assert_eq!(read(&dir, "root/copied/b.md"), "b");
        assert!(copy_to(root, "two", "copied").is_err());
        assert_eq!(duplicate(root, "two/b.md").unwrap(), "two/b copy.md");
        assert_eq!(duplicate(root, "two/b.md").unwrap(), "two/b copy 2.md");
        assert_eq!(duplicate(root, "two").unwrap(), "two copy");
        assert_eq!(read(&dir, "root/two/a.md"), "a");
    }
}
