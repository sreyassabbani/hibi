//! Persistent `typst watch` session for fast incremental previews of open documents.
//!
//! Keeps one symlinked staging directory and warm `typst watch` process per open document so edits
//! skip process startup, font scanning, and package loading while leaving
//! the user's project directory untouched.

use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::external::{MAX_SOURCE, Project, Scratch, stage};
use crate::typst::errors;

/// Long enough for an initial compile that downloads packages.
const TIMEOUT: Duration = Duration::from_secs(90);
const POLL: Duration = Duration::from_millis(10);

struct WatchState {
    seq: u64,
    error: Option<String>,
    exited: bool,
}

pub struct TypstWatch {
    program: PathBuf,
    project: Project,
    revision: u64,
    _scratch: Scratch,
    main: PathBuf,
    pdf: PathBuf,
    child: Child,
    state: Arc<(Mutex<WatchState>, Condvar)>,
    last_source: String,
    last_result: Option<Result<(), String>>,
    pending: Option<(u64, Instant)>,
}

impl TypstWatch {
    pub fn matches(&self, program: &Path, project: &Project, revision: u64) -> bool {
        self.program == program && self.project == *project && self.revision == revision
    }

    pub fn alive(&self) -> bool {
        !self
            .state
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .exited
    }

    pub fn start(
        program: &Path,
        source: &str,
        project: &Project,
        revision: u64,
    ) -> Result<Self, String> {
        if source.len() > MAX_SOURCE {
            return Err("This Typst document is too large to preview.".into());
        }
        let failed = |err: io::Error| format!("Typst couldn’t run. {err}");
        let scratch = Scratch::new().map_err(failed)?;
        let work = scratch.0.canonicalize().map_err(failed)?;
        let (root, pdf) = (work.join("project"), work.join("preview.pdf"));
        fs::create_dir(&root).map_err(failed)?;
        let name = Path::new(&project.entry)
            .file_name()
            .map_or_else(|| "note.typ".into(), |n| n.to_string_lossy());
        let main = stage(&root, project, &name, source).map_err(failed)?;
        let mut child = Command::new(program)
            .arg("watch")
            .arg("--root")
            .arg(&root)
            .args(["--format", "pdf", "--diagnostic-format", "short"])
            .arg(&main)
            .arg(&pdf)
            .current_dir(work)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let stderr = child.stderr.take().expect("stderr is piped");
        let state = Arc::new((
            Mutex::new(WatchState {
                seq: 0,
                error: None,
                exited: false,
            }),
            Condvar::new(),
        ));
        let reader_state = Arc::clone(&state);
        std::thread::spawn(move || read_stderr(stderr, reader_state));
        Ok(Self {
            program: program.to_owned(),
            project: project.clone(),
            revision,
            _scratch: scratch,
            main,
            pdf,
            child,
            state,
            last_source: source.to_owned(),
            last_result: None,
            pending: Some((0, Instant::now() + TIMEOUT)),
        })
    }

    /// Wait for any previous revision before writing the next one. A cancelled caller
    /// leaves the watch job pending, so its completion cannot be mistaken for the next edit.
    pub fn compile(
        &mut self,
        source: &str,
        limit: usize,
        moot: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        if source.len() > MAX_SOURCE {
            return Err("This Typst document is too large to preview.".into());
        }
        self.finish_pending(moot)?;
        if source != self.last_source {
            if moot() {
                return Err(String::new());
            }
            let guard = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
            // This is the regular entry that staging created. Keep its inode so
            // the watch process sees changes even when the project is reached through a symlink.
            fs::write(&self.main, source)
                .map_err(|err| format!("Typst couldn’t update source. {err}"))?;
            self.pending = Some((guard.seq, Instant::now() + Duration::from_secs(5)));
            self.last_source = source.to_owned();
            drop(guard);
            self.finish_pending(moot)?;
        }
        self.last_result.clone().unwrap_or(Ok(()))?;
        let read_error = |err: io::Error| format!("Typst couldn’t read the rendered PDF. {err}");
        let mut bytes = Vec::new();
        fs::File::open(&self.pdf)
            .map_err(read_error)?
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        if bytes.len() > limit {
            return Err("The resulting PDF is too large to preview.".into());
        }
        Ok(bytes)
    }

    fn finish_pending(&mut self, moot: &dyn Fn() -> bool) -> Result<(), String> {
        let Some((seq, deadline)) = self.pending else {
            return Ok(());
        };
        let (lock, ready) = &*self.state;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while state.seq == seq && !state.exited {
            if moot() {
                return Err(String::new());
            }
            if Instant::now() >= deadline {
                return Err("Typst watcher timed out.".into());
            }
            state = ready
                .wait_timeout(state, POLL)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        if state.exited {
            return Err("Typst watcher exited.".into());
        }
        self.last_result = Some(state.error.clone().map_or(Ok(()), Err));
        self.pending = None;
        Ok(())
    }
}

impl Drop for TypstWatch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_stderr(stderr: impl io::Read, state: Arc<(Mutex<WatchState>, Condvar)>) {
    let reader = BufReader::new(stderr);
    let mut failed = false;
    let publish = |err: Option<String>| {
        let mut guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.seq += 1;
        guard.error = err;
        state.1.notify_all();
    };
    for line in reader.lines().map_while(Result::ok) {
        if line.starts_with('[') && line.contains("] compiled successfully") {
            publish(None);
        } else if line.starts_with('[') && line.ends_with("] compiled with errors") {
            failed = true;
        } else if failed && line.contains("error: ") {
            publish(Some(errors(&line, 0)));
            failed = false;
        }
    }
    let mut guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
    guard.exited = true;
    state.1.notify_all();
}
