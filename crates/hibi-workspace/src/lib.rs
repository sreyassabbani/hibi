//! Filesystem behavior for Hibi's native workspaces: scanning a folder for notes, saving a file
//! atomically, watching for outside changes and remembering recent folders. Nothing here knows
//! about the UI, so every piece is tested over temporary directories.

pub mod agent;
mod atomic;
pub mod backup;
pub mod daily;
pub mod git;
pub mod ops;
mod recents;
pub mod relink;
mod scan;
pub mod settings;
pub mod tools;
mod vault;
mod watch;

pub use atomic::{write_atomic, write_atomic_bytes, write_atomic_if_unchanged};
pub use recents::{MAX_SHOWN, Recents};
pub use scan::{Entry, is_document_name, markup_reader, scan};
pub use vault::{Vault, vault, vault_files};
pub use watch::{Changes, Watcher};

#[cfg(test)]
pub(crate) mod testing {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A directory under the system temp dir, removed on drop. Canonical, so paths compare equal
    /// to what the watcher reports.
    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "hibi-workspace-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }

        pub fn path(&self) -> &Path {
            &self.0
        }

        pub fn write(&self, rel: &str, text: &str) {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
