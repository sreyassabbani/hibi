use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

/// What happened since the last [`Watcher::drain`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Paths below the root that were touched, as absolute paths under the canonical root.
    pub paths: BTreeSet<PathBuf>,
    /// The tree may have gained, lost or renamed entries, or events were lost. Scan again.
    pub rescan: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && !self.rescan
    }
}

/// Watches a workspace folder recursively and gathers what changed until the app asks. The
/// `wake` callback runs on the watcher's thread after events arrive; it should only ask the UI
/// to poll.
pub struct Watcher {
    root: PathBuf,
    pending: Arc<Mutex<Changes>>,
    _inner: RecommendedWatcher,
}

impl Watcher {
    pub fn new(root: &Path, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let root = root.canonicalize()?;
        let pending = Arc::new(Mutex::new(Changes::default()));
        let sink = pending.clone();
        let base = root.clone();
        let mut inner = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let mut changes = sink.lock().unwrap_or_else(|e| e.into_inner());
            let before = (changes.paths.len(), changes.rescan);
            match event {
                Ok(event) => record(&base, &event, &mut changes),
                // The OS dropped events or the watch broke; whatever we hold is stale.
                Err(_) => changes.rescan = true,
            }
            let after = (changes.paths.len(), changes.rescan);
            drop(changes);
            if before != after {
                wake();
            }
        })
        .map_err(io::Error::other)?;
        inner
            .watch(&root, RecursiveMode::Recursive)
            .map_err(io::Error::other)?;
        Ok(Self {
            root,
            pending,
            _inner: inner,
        })
    }

    /// The canonical root being watched.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn drain(&self) -> Changes {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Hidden folders, our own `.tmp` staging files, `.DS_Store` and `node_modules` never matter to
/// the tree or to open notes.
fn ignored(base: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(base) else {
        return true;
    };
    let count = rel.components().count();
    rel.components().enumerate().any(|(i, part)| {
        let part = part.as_os_str().to_string_lossy();
        // This runs under the watcher's lock, so the disk is asked only about a hidden last
        // part. Every earlier part is a folder already.
        part == "node_modules"
            || part == ".DS_Store"
            || (part.starts_with('.') && (i + 1 < count || part.ends_with(".tmp") || path.is_dir()))
    })
}

fn record(base: &Path, event: &Event, changes: &mut Changes) {
    if matches!(event.kind, EventKind::Access(_)) {
        return;
    }
    let structural = !matches!(
        event.kind,
        EventKind::Modify(notify::event::ModifyKind::Data(_))
            | EventKind::Modify(notify::event::ModifyKind::Metadata(_))
    );
    for path in &event.paths {
        if ignored(base, path) {
            continue;
        }
        changes.paths.insert(path.clone());
        changes.rescan |= structural;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// Gathers changes until `done` accepts them or five seconds pass.
    fn collect(
        watcher: &Watcher,
        wakes: &mpsc::Receiver<()>,
        done: impl Fn(&Changes) -> bool,
    ) -> Changes {
        let mut all = Changes::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let _ = wakes.recv_timeout(Duration::from_millis(100));
            let got = watcher.drain();
            all.paths.extend(got.paths);
            all.rescan |= got.rescan;
            if done(&all) {
                break;
            }
        }
        all
    }

    fn start(dir: &TempDir) -> (Watcher, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::channel();
        let watcher = Watcher::new(dir.path(), move || {
            let _ = tx.send(());
        })
        .unwrap();
        // FSEvents may replay the folder's creation; start from a quiet state.
        std::thread::sleep(Duration::from_millis(300));
        watcher.drain();
        (watcher, rx)
    }

    #[test]
    fn reports_new_changed_renamed_and_deleted_files() {
        let dir = TempDir::new();
        dir.write("keep.md", "one");
        dir.write("gone.md", "x");
        dir.write("old.md", "x");
        let (watcher, wakes) = start(&dir);

        dir.write("new.md", "hello");
        let got = collect(&watcher, &wakes, |c| {
            c.paths.contains(&dir.path().join("new.md"))
        });
        assert!(got.paths.contains(&dir.path().join("new.md")), "{got:?}");
        assert!(got.rescan);

        std::thread::sleep(Duration::from_millis(300));
        watcher.drain();
        dir.write("keep.md", "two");
        let got = collect(&watcher, &wakes, |c| {
            c.paths.contains(&dir.path().join("keep.md"))
        });
        assert!(got.paths.contains(&dir.path().join("keep.md")), "{got:?}");

        std::thread::sleep(Duration::from_millis(300));
        watcher.drain();
        std::fs::remove_file(dir.path().join("gone.md")).unwrap();
        std::fs::rename(dir.path().join("old.md"), dir.path().join("renamed.md")).unwrap();
        let got = collect(&watcher, &wakes, |c| {
            [("gone.md"), ("old.md"), ("renamed.md")]
                .iter()
                .all(|n| c.paths.contains(&dir.path().join(n)))
        });
        for name in ["gone.md", "old.md", "renamed.md"] {
            assert!(
                got.paths.contains(&dir.path().join(name)),
                "{name}: {got:?}"
            );
        }
        assert!(got.rescan);
    }

    #[test]
    fn ignored_paths() {
        let dir = TempDir::new();
        let base = dir.path();
        std::fs::create_dir_all(base.join("a/.cache")).unwrap();
        std::fs::create_dir_all(base.join("folder.tmp")).unwrap();
        dir.write("a/.env", "");
        for path in [
            ".git/HEAD",
            "a/.obsidian/deep/app.json",
            "a/b/.hidden/c.md",
            "a/.cache",
            ".gone/child.md",
            "a/.saved.md.123.tmp",
            ".x.tmp",
            "node_modules",
            "a/node_modules/pkg/readme.md",
            ".DS_Store",
            "a/b/.DS_Store",
        ] {
            assert!(ignored(base, &base.join(path)), "{path}");
        }
        for path in [
            "",
            "a",
            "a/.env",
            ".hidden.md",
            "a/b/deleted/.gone",
            "folder.tmp",
            "folder.tmp/note.md",
            "a/draft.tmp",
            "a/b/c/note.md",
        ] {
            assert!(!ignored(base, &base.join(path)), "{path}");
        }
        assert!(ignored(base, Path::new("/outside/the/root.md")));
    }

    #[test]
    fn ignores_hidden_files_and_staging_files() {
        let dir = TempDir::new();
        let (watcher, wakes) = start(&dir);
        dir.write(".git/HEAD", "ref");
        dir.write(".secret/a.md", "x");
        crate::write_atomic(&dir.path().join("saved.md"), "text").unwrap();
        let got = collect(&watcher, &wakes, |c| {
            c.paths.contains(&dir.path().join("saved.md"))
        });
        assert!(got.paths.contains(&dir.path().join("saved.md")), "{got:?}");
        assert!(
            got.paths
                .iter()
                .all(|p| !p.to_string_lossy().contains("/.")),
            "{got:?}"
        );
    }
}
