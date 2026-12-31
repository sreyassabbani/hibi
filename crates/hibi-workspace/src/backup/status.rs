//! `<git dir>/hibi-backup.json`, which whoever backed up last writes. Another tool can write it,
//! so reading trusts none of it: sizes and numbers are bounded and anything odd is ignored.

use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde_json::{Value, json};

use super::{DEFAULT_INTERVAL, HIBI};

const FILE: &str = "hibi-backup.json";
const VERSION: u64 = 1;
const MAX_BYTES: u64 = 64 * 1024;
const MAX_MESSAGE: usize = 200;
const MAX_INTERVAL: u64 = 7 * 24 * 60 * 60;
/// The year 5138, past which a time is nonsense.
const MAX_TIME: u64 = 100_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusResult {
    Ok,
    Nothing,
    NotPushed,
    Conflict,
    Failed,
}

impl StatusResult {
    const NAMES: [(Self, &str); 5] = [
        (Self::Ok, "ok"),
        (Self::Nothing, "nothing"),
        (Self::NotPushed, "not-pushed"),
        (Self::Conflict, "conflict"),
        (Self::Failed, "failed"),
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub version: u64,
    /// `hibi`, or the other tool's name.
    pub by: String,
    pub interval: u64,
    pub started: u64,
    pub finished: u64,
    pub next: Option<u64>,
    /// `None` when a tool wrote a result this version doesn't know.
    pub result: Option<StatusResult>,
    /// Why, in a word a panel can word: `offline`, `sign-in`, `rejected` and so on. Optional.
    pub reason: Option<String>,
    /// For showing only.
    pub message: String,
}

impl Status {
    /// The status in this Git folder. `None` if it is missing, half-written or makes no sense.
    /// One from a newer version is read for the parts this version knows.
    pub fn read(git_dir: &Path) -> Option<Self> {
        let file = fs::OpenOptions::new()
            .read(true)
            // Opening a pipe someone left there must not wait for a writer.
            .custom_flags(libc::O_NONBLOCK)
            .open(git_dir.join(FILE))
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        Self::parse(&bytes)
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let number = |key: &str| value.get(key).and_then(Value::as_u64);
        let time = |key: &str| number(key).filter(|&time| time <= MAX_TIME);
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(shown);
        let version = number("version").filter(|&version| version >= 1)?;
        let by = text("by").filter(|by| !by.is_empty())?;
        Some(Self {
            version,
            by,
            interval: number("interval")
                .filter(|&interval| interval > 0)
                .map_or(DEFAULT_INTERVAL, |interval| {
                    interval.clamp(60, MAX_INTERVAL)
                }),
            started: time("started").unwrap_or(0),
            finished: time("finished").unwrap_or(0),
            next: time("next"),
            result: text("result").and_then(|result| {
                StatusResult::NAMES
                    .iter()
                    .find(|(_, name)| *name == result)
                    .map(|(result, _)| *result)
            }),
            reason: text("reason").filter(|reason| !reason.is_empty()),
            message: text("message").unwrap_or_default(),
        })
    }

    /// Writes the status atomically.
    pub fn write(&self, git_dir: &Path) -> io::Result<()> {
        let result = self.result.and_then(|result| {
            StatusResult::NAMES
                .iter()
                .find(|(known, _)| *known == result)
                .map(|(_, name)| *name)
        });
        let mut value = json!({
            "version": VERSION,
            "by": self.by,
            "interval": self.interval,
            "started": self.started,
            "finished": self.finished,
            "next": self.next,
            "result": result,
            "message": shown(&self.message),
        });
        if let Some(reason) = &self.reason {
            value["reason"] = json!(reason);
        }
        crate::write_atomic(&git_dir.join(FILE), &format!("{value}\n"))
    }

    /// Whether a backup is due: `next` has come, was never written, or is more than two
    /// intervals away because the clock jumped back.
    pub fn due(&self, now: u64) -> bool {
        due(self.next, self.interval, now)
    }

    /// Whether another tool is looking after backups: its `next` is not over two intervals away,
    /// in either direction. A tool that stopped, or one that wrote no `next`, is not current.
    pub fn other_tool(&self, now: u64) -> Option<&str> {
        let window = self.interval.saturating_mul(2);
        let current = self.next.is_some_and(|next| next.abs_diff(now) <= window);
        (self.by != HIBI && current).then_some(&self.by)
    }
}

pub(super) fn due(next: Option<u64>, interval: u64, now: u64) -> bool {
    next.is_none_or(|next| now >= next || next - now > interval.saturating_mul(2))
}

/// Text from the file, short and without control characters.
fn shown(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_MESSAGE)
        .collect()
}
