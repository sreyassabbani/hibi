//! Running programs with a time limit. Output goes to files, not pipes, so an agent that a
//! program leaves running, such as `gpg-agent` or a shared SSH connection, can't keep us
//! waiting. Each program leads its own process group, which is stopped as a whole.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::Cancel;

const MAX_STDOUT: u64 = 64 << 20;
/// Errors and hook output are shown, not parsed, so only their end is kept.
const MAX_STDERR: u64 = 8 << 10;
/// How long a program has to tidy up its lock files after being asked to stop.
const GRACE: Duration = Duration::from_secs(2);

/// A private folder under the system's temporary one, removed on drop.
#[derive(Debug)]
pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new() -> io::Result<Self> {
        static N: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "hibi-backup-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
    }

    /// A path in the folder that nothing else has used.
    pub fn file(&self, name: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        self.0
            .join(format!("{name}-{}", N.fetch_add(1, Ordering::Relaxed)))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
pub struct Output {
    /// `None` if it was stopped.
    pub status: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub cancelled: bool,
}

impl Output {
    pub fn success(&self) -> bool {
        self.status.is_some_and(|status| status.success())
    }

    pub fn code(&self) -> Option<i32> {
        self.status?.code()
    }

    pub fn timed_out(&self) -> bool {
        self.status.is_none() && !self.cancelled
    }

    /// What it said, for a person: errors first, else its output.
    pub fn said(&self) -> String {
        let errors = self.stderr.trim();
        if errors.is_empty() {
            tail(&self.stdout, MAX_STDERR).trim().to_owned()
        } else {
            errors.to_owned()
        }
    }
}

fn tail(bytes: &[u8], max: u64) -> String {
    let start = bytes.len().saturating_sub(max as usize);
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

/// Runs `command` for at most `limit`, or until `cancel` is used.
pub fn run(
    mut command: Command,
    input: Option<&[u8]>,
    limit: Duration,
    cancel: Option<&Cancel>,
    scratch: &Scratch,
) -> io::Result<Output> {
    let out = scratch.file("out");
    let err = scratch.file("err");
    let stdin = match input {
        Some(input) => {
            let path = scratch.file("in");
            fs::write(&path, input)?;
            Stdio::from(File::open(path)?)
        }
        None => Stdio::null(),
    };
    let mut child = command
        .stdin(stdin)
        .stdout(File::create(&out)?)
        .stderr(File::create(&err)?)
        .process_group(0)
        .spawn()?;
    let (status, cancelled) = wait(&mut child, limit, cancel)?;

    let mut stdout = Vec::new();
    File::open(&out)?
        .take(MAX_STDOUT + 1)
        .read_to_end(&mut stdout)?;
    if stdout.len() as u64 > MAX_STDOUT {
        return Err(io::Error::other("A program wrote too much."));
    }
    let mut errors = File::open(&err)?;
    let length = errors.metadata()?.len();
    errors.seek(SeekFrom::Start(length.saturating_sub(MAX_STDERR)))?;
    let mut stderr = Vec::new();
    errors.take(MAX_STDERR).read_to_end(&mut stderr)?;
    let _ = (fs::remove_file(out), fs::remove_file(err));
    Ok(Output {
        status,
        stdout,
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        cancelled,
    })
}

fn wait(
    child: &mut Child,
    limit: Duration,
    cancel: Option<&Cancel>,
) -> io::Result<(Option<ExitStatus>, bool)> {
    let started = Instant::now();
    let mut pause = Duration::from_micros(100);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((Some(status), false));
        }
        let cancelled = cancel.is_some_and(Cancel::is_cancelled);
        if cancelled || started.elapsed() >= limit {
            stop(child)?;
            return Ok((None, cancelled));
        }
        std::thread::sleep(pause);
        // Most Git commands take milliseconds, so look often at first: a summary runs dozens.
        let longest = if started.elapsed() < Duration::from_millis(200) {
            Duration::from_micros(500)
        } else {
            Duration::from_millis(10)
        };
        pause = (pause * 2).min(longest);
    }
}

fn stop(child: &mut Child) -> io::Result<()> {
    let Ok(group) = libc::pid_t::try_from(child.id()) else {
        return child.kill();
    };
    let signal = |signal| {
        // SAFETY: the group is the child's own, which is not yet reaped, so the id is not reused.
        unsafe { libc::kill(-group, signal) };
    };
    signal(libc::SIGTERM);
    let asked = Instant::now();
    while asked.elapsed() < GRACE {
        // Its children may still be tidying up after it ends.
        // SAFETY: as above.
        if child.try_wait()?.is_some() && unsafe { libc::kill(-group, 0) } != 0 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    signal(libc::SIGKILL);
    child.wait()?;
    Ok(())
}
