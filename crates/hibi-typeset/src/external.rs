//! Project staging and process lifecycle shared by external typesetters.

use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(super) const MAX_SOURCE: usize = 2 * 1024 * 1024;
pub const MAX_PAGES: usize = 200;
/// Long enough to download packages the first time.
const TIMEOUT: Duration = Duration::from_secs(90);

/// Where a document's imports, images and data come from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Project {
    /// The workspace, or the note's folder without one.
    pub root: Option<PathBuf>,
    /// The note's own path from `root`, which relative imports start from.
    pub entry: String,
}

/// A folder in the temporary directory, removed on drop.
pub(super) struct Scratch(pub(super) PathBuf);

impl Scratch {
    pub(super) fn new() -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("hibi-typeset-{}-{n}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Builds a copy of the project in `stage` where `entry` holds the text on screen, saved or not.
/// Only the folders that lead to it are real. Everything beside them is a link to the original,
/// so imports work and the project itself is never written to. Returns the entry's path.
pub(super) fn stage(
    stage: &Path,
    project: &Project,
    name: &str,
    text: &str,
) -> io::Result<PathBuf> {
    let mut to = stage.to_owned();
    let folders = Path::new(&project.entry).parent().unwrap_or(Path::new(""));
    if let Some(root) = &project.root {
        let mut from = root.clone();
        let mut rest = folders.iter();
        loop {
            let next = rest.next();
            for item in fs::read_dir(&from)?.flatten() {
                let item_name = item.file_name();
                let entry = next.is_none() && item_name == *name;
                if !entry && Some(item_name.as_os_str()) != next {
                    std::os::unix::fs::symlink(item.path(), to.join(item_name))?;
                }
            }
            let Some(folder) = next else { break };
            from.push(folder);
            to.push(folder);
            fs::create_dir(&to)?;
        }
    }
    let main = to.join(name);
    fs::write(&main, text)?;
    Ok(main)
}

pub(super) fn run(
    name: &str,
    command: &mut Command,
    moot: &dyn Fn() -> bool,
) -> Result<(ExitStatus, String), String> {
    let failed = |err: io::Error| format!("{name} couldn’t run. {err}");
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut pipe = child.stderr.take().expect("stderr is piped");
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = pipe.by_ref().take(16 * 1024).read_to_end(&mut text);
        let _ = io::copy(&mut pipe, &mut io::sink());
        String::from_utf8_lossy(&text).into_owned()
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        let late = started.elapsed() > TIMEOUT;
        if late || moot() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if late {
                format!("{name} took too long, so Hibi stopped it.")
            } else {
                String::new()
            });
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let stderr = reader.join().unwrap_or_default();
    Ok((status, stderr))
}
