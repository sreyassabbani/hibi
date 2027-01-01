//! Keeps a copy of unsaved text in app data while you edit, and offers it back after a crash.
//! A copy never touches the note's file. As `recovery-journal.ts` and `recovery-offer.tsx`.
//!
//! Each run writes `<run>.<note>.recovery` and holds `<run>.lock`, so another window never
//! offers a running window's copies. A copy is a line of JSON about the note, then its text.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use hibi_theme::{Colors, metrics};
use rune::{El, ScrollSpec, TextStyle, Tx, WakeKey, col, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::history_points::date_time;
use crate::session::{Conflict, Origin, State};
use crate::{UI, color, disk, editing};

pub use hibi_workspace::settings::Recovery as Settings;

pub const DAYS: [u64; 6] = Settings::DAYS;
pub const MEGABYTES: [u64; 5] = Settings::MEGABYTES;
/// Past this many at launch, the rest wait in the prompt.
const OPEN_LIMIT: usize = 20;
const WAKE: WakeKey = WakeKey::new(0x4849_4252);
const FORMAT: u64 = 1;
const HEADER_BYTES: usize = 64 * 1024;
const DAY: u64 = 24 * 60 * 60 * 1000;
const MIB: u64 = 1024 * 1024;
/// Seconds to the first write after an edit, and at most between writes.
const FIRST_GAP: f64 = 1.0;
const LONGEST_GAP: f64 = 30.0;
/// One more second to the next write for this much just written, so large notes cost the app
/// about the same as small ones.
const BYTES_PER_GAP_SECOND: f64 = 8.0 * MIB as f64;
const PREVIEW_CHARS: usize = 120;

/// Whether the note's file still holds the text a copy's edits began from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Unchanged,
    Changed,
    Missing,
    Untitled,
}

impl Standing {
    fn description(self) -> &'static str {
        match self {
            Self::Unchanged => "Opens the note with this text as unsaved changes.",
            Self::Changed => {
                "The file changed after this text was written. It opens as a separate note, \
                 and the file stays as it is."
            }
            Self::Missing => "The file was moved or deleted. This text opens as a separate note.",
            Self::Untitled => "This note was never saved. It opens as a new note.",
        }
    }
}

/// Text an earlier run left unsaved.
pub struct Waiting {
    file: PathBuf,
    path: Option<PathBuf>,
    pub name: String,
    saved_hash: String,
    text_hash: String,
    pub standing: Standing,
    time: u64,
    bytes: u64,
    preview: String,
    offered: Option<u64>,
}

struct Written {
    key: u64,
    file: PathBuf,
    bytes: u64,
}

#[derive(Default)]
pub struct Journal {
    folder: Option<PathBuf>,
    run: String,
    /// This run's copies, by note.
    written: HashMap<usize, Written>,
    pub waiting: Vec<Waiting>,
    /// The prompt is up.
    offering: bool,
    /// A setting that would delete waiting copies, until confirmed.
    pub confirm: Option<Settings>,
    /// When the next copies are due, on the app's clock.
    due: Option<f64>,
    gap: f64,
    too_large: HashSet<usize>,
    pub writer: disk::Writer,
    /// Declared after `writer`, so it is let go only once this run's last copy is written.
    lock: Option<Lock>,
}

/// The lock a running window holds on its copies.
struct Lock(File);

impl Drop for Lock {
    /// Closing the file isn't enough: a program being started just then holds it open for a
    /// moment more, and the copies would look like a running window's.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn remove(path: &Path) {
    let _ = fs::remove_file(path);
}

/// The copy's header and text, if it is whole.
fn inspect(path: &Path, limit: u64) -> Option<(Value, String)> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit + HEADER_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let end = bytes.iter().take(HEADER_BYTES).position(|&b| b == b'\n')?;
    let header: Value = serde_json::from_slice(&bytes[..end]).ok()?;
    let text = String::from_utf8(bytes.split_off(end + 1)).ok()?;
    let whole = header.get("format")?.as_u64()? == FORMAT
        && header.get("bytes")?.as_u64()? == text.len() as u64
        && header.get("textHash")?.as_str()? == hash(text.as_bytes());
    whole.then_some((header, text))
}

/// The copy a whole file holds, unless its text reached the note after all.
fn waiting_in(file: PathBuf, offered: Option<u64>, limit: u64) -> Option<Option<Waiting>> {
    let (header, text) = inspect(&file, limit)?;
    let string = |key: &str| header.get(key).and_then(Value::as_str);
    let named = header.get("named")?.as_bool()?;
    let path = string("path")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let (saved_hash, text_hash) = (string("savedHash")?, string("textHash")?);
    let standing = match (&path, named) {
        (_, false) => Standing::Untitled,
        (None, true) => Standing::Missing,
        (Some(path), true) => match fs::read(path) {
            Ok(disk) if hash(&disk) == text_hash => return Some(None),
            Ok(disk) if hash(&disk) == saved_hash => Standing::Unchanged,
            Err(err) if err.kind() == io::ErrorKind::NotFound => Standing::Missing,
            _ => Standing::Changed,
        },
    };
    Some(Some(Waiting {
        path,
        name: string("name")?.to_owned(),
        saved_hash: saved_hash.to_owned(),
        text_hash: text_hash.to_owned(),
        standing,
        time: header.get("time")?.as_u64()?,
        bytes: text.len() as u64,
        preview: text.chars().take(PREVIEW_CHARS).collect(),
        offered,
        file,
    }))
}

/// `<run>.<note>.recovery`, or with `.<offered>` before the extension.
fn parts(name: &str) -> Option<(&str, &str, Option<u64>)> {
    let mut parts = name.strip_suffix(".recovery")?.split('.');
    let (run, note) = (parts.next()?, parts.next()?);
    let offered = match parts.next() {
        Some(time) => Some(time.parse().ok()?),
        None => None,
    };
    parts.next().is_none().then_some((run, note, offered))
}

fn expired(offered: Option<u64>, days: u64, now: u64) -> bool {
    days > 0 && offered.is_some_and(|time| now.saturating_sub(time) >= days * DAY)
}

fn lock(folder: &Path, run: &str) -> Option<Lock> {
    let file = File::options()
        .create(true)
        .append(true)
        .open(folder.join(format!("{run}.lock")))
        .ok()?;
    file.try_lock().is_ok().then(|| Lock(file))
}

impl Journal {
    /// Takes up `folder`: gathers what earlier runs left and starts this run's own copies.
    pub fn open(&mut self, folder: PathBuf, settings: Settings, now: u64) -> io::Result<()> {
        if !settings.keep {
            match fs::remove_dir_all(&folder) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)?;
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        let n = RUNS.fetch_add(1, Ordering::Relaxed);
        self.run = format!("{}-{now}-{n}", std::process::id());
        self.lock = lock(&folder, &self.run);
        self.folder = Some(folder.clone());
        self.waiting.clear();
        // Runs whose lock can be taken have ended.
        let mut ended: HashMap<String, Option<Lock>> = HashMap::new();
        let names: Vec<String> = fs::read_dir(&folder)?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        let mut held = HashSet::new();
        for name in &names {
            let Some((run, _, offered)) = parts(name) else {
                continue;
            };
            let dead = ended
                .entry(run.to_owned())
                .or_insert_with(|| lock(&folder, run));
            if dead.is_none() {
                continue;
            }
            let file = folder.join(name);
            match waiting_in(file.clone(), offered, 4096 * MIB) {
                Some(Some(copy)) if !expired(offered, settings.days, now) => {
                    held.insert(run.to_owned());
                    self.waiting.push(copy);
                }
                Some(_) => remove(&file),
                // Damaged, or from a newer Hibi: left for rescue until its time runs out.
                None if expired(offered, settings.days, now) => remove(&file),
                None => {
                    held.insert(run.to_owned());
                }
            }
        }
        for name in &names {
            if let Some(run) = name.strip_suffix(".lock")
                && run != self.run
                && !held.contains(run)
                && ended
                    .entry(run.to_owned())
                    .or_insert_with(|| lock(&folder, run))
                    .is_some()
            {
                remove(&folder.join(name));
            }
            // A write a crash cut short leaves its temporary copy, with note text.
            if name.ends_with(".tmp") {
                remove(&folder.join(name));
            }
        }
        self.waiting.sort_by_key(|a| std::cmp::Reverse(a.time));
        Ok(())
    }

    pub fn offering(&self) -> bool {
        self.offering || self.confirm.is_some()
    }

    /// The first offer starts a copy's time limit.
    fn offer(&mut self, now: u64) {
        for copy in &mut self.waiting {
            if copy.offered.is_some() {
                continue;
            }
            let Some(name) = copy.file.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let marked = name.replace(".recovery", &format!(".{now}.recovery"));
            let marked = copy.file.with_file_name(marked);
            if fs::rename(&copy.file, &marked).is_ok() {
                copy.file = marked;
                copy.offered = Some(now);
            }
        }
        self.offering = !self.waiting.is_empty();
    }

    /// A note's text changed. The first change starts the clock and later ones don't push it
    /// back, so typing without a pause is still kept.
    pub fn changed(&mut self, tx: &mut Tx) {
        if self.folder.is_some() && self.due.is_none() {
            let due = tx.clock() + self.gap.max(FIRST_GAP);
            self.due = Some(due);
            tx.wake_at_key(WAKE, due);
        }
    }

    /// Something a copy records besides the text changed, as a note's path: write it again.
    pub fn touch(&mut self) {
        if self.folder.is_some() {
            self.due = Some(0.0);
        }
    }

    /// Drops the copies of notes that are saved now.
    fn settle(&mut self, unsaved: impl Fn(usize) -> bool) {
        let settled: Vec<usize> = self
            .written
            .keys()
            .copied()
            .filter(|&i| !unsaved(i))
            .collect();
        for i in settled {
            if let Some(copy) = self.written.remove(&i) {
                self.writer
                    .run("Couldn’t remove a recovery copy.".into(), move || {
                        remove(&copy.file);
                        Ok(())
                    });
            }
            self.too_large.remove(&i);
        }
    }

    /// The user chose to lose this run's unsaved text.
    pub fn discard_written(&mut self) {
        self.writer.flush();
        for (_, copy) in self.written.drain() {
            remove(&copy.file);
        }
        self.folder = None;
    }

    /// The waiting copies `next` would remove: past the time limit, then oldest past the size
    /// limit.
    pub fn going_with(&self, next: Settings, now: u64) -> Vec<usize> {
        let mut going: Vec<usize> = (0..self.waiting.len())
            .filter(|&i| !next.keep || expired(self.waiting[i].offered, next.days, now))
            .collect();
        let mut bytes: u64 = self.written.values().map(|w| w.bytes).sum();
        bytes += (0..self.waiting.len())
            .filter(|i| !going.contains(i))
            .map(|i| self.waiting[i].bytes)
            .sum::<u64>();
        // `waiting` is newest first.
        for i in (0..self.waiting.len()).rev() {
            if bytes <= next.megabytes * MIB {
                break;
            }
            if !going.contains(&i) {
                going.push(i);
                bytes -= self.waiting[i].bytes;
            }
        }
        going.sort_unstable();
        going
    }

    /// Applies new settings, removing what they no longer keep.
    pub fn apply(&mut self, next: Settings, now: u64) {
        for i in self.going_with(next, now).into_iter().rev() {
            remove(&self.waiting.remove(i).file);
        }
        if !next.keep {
            self.writer.flush();
            for (_, copy) in self.written.drain() {
                remove(&copy.file);
            }
        }
    }
}

/// Writes a copy of every unsaved note now and reads each back. An error says why a note's
/// text would not outlive this process.
pub fn keep_all(s: &mut State) -> Result<(), String> {
    let unsaved: Vec<usize> = (0..s.notes.len())
        .filter(|&i| s.notes[i].changed())
        .collect();
    if unsaved.is_empty() {
        return Ok(());
    }
    if s.recovery.folder.is_none() || !s.ui.prefs.recovery.keep {
        return Err(
            "unsaved notes only come along as recovery copies, which are off. Save them first"
                .into(),
        );
    }
    // Every copy again, whatever was thought to be on disk.
    s.recovery.writer.flush();
    s.recovery.writer.take_error();
    for written in s.recovery.written.values_mut() {
        written.key = written.key.wrapping_add(1);
    }
    s.recovery.too_large.clear();
    write_due(s);
    s.recovery.writer.flush();
    if s.recovery.writer.take_error().is_some() {
        return Err("a recovery copy couldn’t be written. Save your notes first".into());
    }
    for i in unsaved {
        let kept = s.recovery.written.get(&i).is_some_and(|written| {
            inspect(&written.file, 4096 * MIB)
                .is_some_and(|(_, text)| text == *s.notes[i].edit.text)
        });
        if !kept {
            return Err(format!(
                "there is no room for a recovery copy of {}. Save it first",
                s.notes[i].title
            ));
        }
    }
    Ok(())
}

/// Writes the copies due, on the writer thread.
fn write_due(s: &mut State) {
    let settings = s.ui.prefs.recovery;
    let Some(folder) = s.recovery.folder.clone() else {
        return;
    };
    if !settings.keep {
        return;
    }
    let limit = settings.megabytes * MIB;
    let now = s.history.now();
    let mut total = 0;
    for (i, note) in s.notes.iter().enumerate() {
        if !note.changed() {
            continue;
        }
        let text = &note.edit.text;
        let named = matches!(note.origin, Origin::File(_));
        let path = match &note.origin {
            Origin::File(path) => Some(path.clone()),
            _ => None,
        };
        let key = {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut key = DefaultHasher::new();
            let conflict = note.conflict.is_some();
            (text, &*note.original, &path, &note.title, conflict).hash(&mut key);
            key.finish()
        };
        if s.recovery.written.get(&i).is_some_and(|w| w.key == key) {
            continue;
        }
        let bytes = text.len() as u64;
        // Open notes' copies all stay, so this one needs its own room among them.
        let others: u64 = s
            .recovery
            .written
            .iter()
            .filter(|&(&j, _)| j != i)
            .map(|(_, w)| w.bytes)
            .sum();
        if bytes + others > limit {
            if s.recovery.too_large.insert(i) {
                s.error = Some(if bytes > limit {
                    format!(
                        "{} is too large for a recovery copy. Save it to keep your changes, \
                         or raise the limit in Settings.",
                        note.title
                    )
                } else {
                    format!(
                        "Open notes leave no room for a recovery copy of {}. Save them to keep \
                         your changes, or raise the limit in Settings.",
                        note.title
                    )
                });
            }
            continue;
        }
        s.recovery.too_large.remove(&i);
        let file = folder.join(format!("{}.{i}.recovery", s.recovery.run));
        let (title, text) = (note.title.clone(), text.clone());
        // Edits to a note whose file changed or went away began from another text than the
        // file holds. No saved hash says so, so they come back as a separate note.
        let original = note.conflict.is_none().then(|| note.original.to_string());
        let target = file.clone();
        total += bytes;
        s.recovery.written.insert(i, Written { key, file, bytes });
        s.recovery.writer.run(
            "Couldn’t keep a recovery copy of your unsaved text. Save your notes to keep your \
             changes."
                .into(),
            move || {
                let header = json!({
                    "format": FORMAT, "path": path.as_ref().and_then(|p| p.to_str()),
                    "named": named, "name": title,
                    "savedHash": original.map_or_else(String::new, |o| hash(o.as_bytes())),
                    "textHash": hash(text.as_bytes()), "time": now, "bytes": bytes,
                });
                let mut contents = header.to_string().into_bytes();
                contents.push(b'\n');
                contents.extend_from_slice(text.as_bytes());
                hibi_workspace::write_atomic_bytes(&target, &contents)
            },
        );
    }
    if total > 0 {
        // The oldest unclaimed copies go once the size limit needs their room.
        let going = s.recovery.going_with(
            Settings {
                days: 0,
                ..settings
            },
            now,
        );
        if !going.is_empty() {
            for &i in going.iter().rev() {
                remove(&s.recovery.waiting.remove(i).file);
            }
            s.error = Some(if going.len() == 1 {
                "Hibi removed an older recovery copy to stay under its size limit.".into()
            } else {
                format!(
                    "Hibi removed {} older recovery copies to stay under their size limit.",
                    going.len()
                )
            });
        }
    }
    s.recovery.gap = (total as f64 / BYTES_PER_GAP_SECOND).clamp(FIRST_GAP, LONGEST_GAP);
}

/// Runs on every frame the app is awake.
pub fn poll(s: &mut State, now: f64) -> bool {
    let mut visible = false;
    let notes = &s.notes;
    s.recovery
        .settle(|i| notes.get(i).is_some_and(|note| note.changed()));
    if s.recovery.due.is_some_and(|due| now >= due) {
        s.recovery.due = None;
        let error = s.error.clone();
        write_due(s);
        visible = s.error != error;
    }
    if let Some(error) = s.recovery.writer.take_error() {
        s.error = Some(error);
        visible = true;
    }
    visible
}

impl State {
    /// Keeps unsaved text under `folder`, and takes up what earlier runs left there.
    pub fn use_recovery(&mut self, folder: PathBuf) {
        if self.open_journal(folder) {
            self.offer_recovered();
        }
    }

    /// Takes up `folder` and gathers what earlier runs left, without opening or offering it.
    pub fn open_journal(&mut self, folder: PathBuf) -> bool {
        let settings = self.ui.prefs.recovery;
        let now = self.history.now();
        if let Err(err) = self.recovery.open(folder, settings, now) {
            self.error = Some(format!("Couldn’t open recovery copies. {err}"));
            return false;
        }
        true
    }

    /// Opens or offers the waiting copies, as the setting says.
    pub fn offer_recovered(&mut self) {
        let settings = self.ui.prefs.recovery;
        let now = self.history.now();
        if settings.open_at_launch {
            let count = self.recovery.waiting.len().min(OPEN_LIMIT);
            let mut opened = 0;
            let mut at = 0;
            for _ in 0..count {
                if self.open_recovered(at).is_some() {
                    opened += 1;
                } else {
                    at += 1;
                }
            }
            if opened > 0 {
                self.error = Some(if opened == 1 {
                    "Hibi opened a note with unsaved text. Edit or save it when you are ready \
                     to resume autosave."
                        .into()
                } else {
                    format!(
                        "Hibi opened {opened} notes with unsaved text. Edit or save each note \
                         when you are ready to resume autosave."
                    )
                });
            }
        }
        self.recovery.offer(now);
    }

    /// Opens waiting copy `at`, never touching its file. Over the text it began from, the note
    /// opens with it as unsaved edits. Otherwise it opens as a separate note.
    fn open_recovered(&mut self, at: usize) -> Option<usize> {
        let copy = self.recovery.waiting.get(at)?;
        let Some((header, recovered)) = inspect(&copy.file, 4096 * MIB) else {
            self.error = Some("Hibi could not read this recovery copy. It stays waiting.".into());
            return None;
        };
        if header.get("textHash").and_then(Value::as_str) != Some(&copy.text_hash) {
            return None;
        }
        let (path, name, standing) = (copy.path.clone(), copy.name.clone(), copy.standing);
        let saved_hash = copy.saved_hash.clone();
        let over_file = match &path {
            Some(path) if standing != Standing::Untitled => {
                self.open_file(path).ok().and_then(|()| {
                    let i = self.active_note()?;
                    let note = &self.notes[i];
                    (!note.changed() && hash(note.original.as_bytes()) == saved_hash).then_some(i)
                })
            }
            _ => None,
        };
        let index = match over_file {
            Some(i) => i,
            None => {
                let title = match (standing, name.rsplit_once('.')) {
                    (Standing::Untitled, _) => name,
                    (_, Some((stem, extension))) => format!("{stem} (recovered).{extension}"),
                    (_, None) => format!("{name} (recovered)"),
                };
                self.add(title, Origin::Draft, String::new());
                self.notes.len() - 1
            }
        };
        let now = self.history.now();
        self.put_recovered(index, &recovered, now);
        // The old copy goes only once the note has one of its own.
        let old = self.recovery.waiting.remove(at).file;
        self.keep_opened(index, old);
        Some(index)
    }

    fn put_recovered(&mut self, index: usize, recovered: &str, now: u64) {
        let note = &mut self.notes[index];
        let len = note.edit.text.len();
        note.edit
            .undo_group(|edit| editing::replace(edit, 0..len, recovered));
        note.edit.set_caret(0);
        note.tree.observe(&note.edit, now);
        note.reparse(&self.parser);
        // Autosave waits for an edit, as after a failed save.
        note.save_failed = true;
    }

    fn waiting_with(&self, text_hash: &str) -> Option<usize> {
        let waiting = &self.recovery.waiting;
        waiting.iter().position(|copy| copy.text_hash == text_hash)
    }

    /// Opens the waiting copy holding the text with this hash.
    pub fn recover(&mut self, text_hash: &str) -> Option<usize> {
        self.open_recovered(self.waiting_with(text_hash)?)
    }

    /// Puts back a note whose buffer had parted from its file, as it was before a restart: over
    /// the file, not as a separate note, and marked as before.
    pub fn resume_conflict(
        &mut self,
        text_hash: &str,
        path: &Path,
        title: &str,
        conflict: Conflict,
    ) -> Option<usize> {
        let at = self.waiting_with(text_hash)?;
        let (_, recovered) = inspect(&self.recovery.waiting[at].file, 4096 * MIB)?;
        let index = if conflict == Conflict::Changed && self.open_file(path).is_ok() {
            self.active_note()?
        } else {
            let origin = Origin::File(path.to_owned());
            self.add(title.to_owned(), origin, String::new());
            self.notes.len() - 1
        };
        let now = self.history.now();
        self.put_recovered(index, &recovered, now);
        self.notes[index].conflict = Some(conflict);
        let old = self.recovery.waiting.remove(at).file;
        self.keep_opened(index, old);
        Some(index)
    }

    fn keep_opened(&mut self, index: usize, old: PathBuf) {
        write_due(self);
        if self.recovery.written.contains_key(&index) {
            self.recovery
                .writer
                .run("Couldn’t remove a recovery copy.".into(), move || {
                    remove(&old);
                    Ok(())
                });
        }
    }
}

fn restore(s: &mut State, at: usize, tx: &mut Tx) {
    s.open_recovered(at);
    s.recovery.offering = !s.recovery.waiting.is_empty();
    s.recovery.changed(tx);
    s.focus_active(tx);
}

fn discard(s: &mut State, at: usize, tx: &mut Tx) {
    if at < s.recovery.waiting.len() {
        remove(&s.recovery.waiting.remove(at).file);
    }
    s.recovery.offering = !s.recovery.waiting.is_empty();
    if !s.recovery.offering {
        s.focus_active(tx);
    }
}

/// Asks again next launch.
fn later(s: &mut State, tx: &mut Tx) {
    s.recovery.offering = false;
    s.focus_active(tx);
}

/// A capture of the prompt after a crash.
pub fn scene(s: &mut State) {
    s.samples();
    let copy = |name: &str, path: Option<&str>, standing, preview: &str, bytes| Waiting {
        file: PathBuf::new(),
        path: path.map(PathBuf::from),
        name: name.into(),
        saved_hash: String::new(),
        text_hash: String::new(),
        standing,
        time: 1_766_235_600_000,
        bytes,
        preview: preview.into(),
        offered: None,
    };
    s.recovery.waiting = vec![
        copy(
            "Field notes.md",
            Some("/Users/me/Notes/Field notes.md"),
            Standing::Unchanged,
            "# Field notes\n\nA paragraph typed just before the power went out.",
            4_200,
        ),
        copy(
            "untitled.md",
            None,
            Standing::Untitled,
            "A new thought that was never saved.",
            36,
        ),
    ];
    s.recovery.offering = true;
}

fn size(bytes: u64) -> String {
    if bytes < MIB {
        format!("{} KB", ((bytes + 512) / 1024).max(1))
    } else {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    }
}

fn line(content: String, ink: rune::Color) -> El {
    text(content).font(UI).color(ink).wrap()
}

pub fn overlay(s: &State, theme: &Colors, window: (f32, f32), k: &Kit, overlays: &mut Vec<El>) {
    if s.recovery.confirm.is_some() {
        return crate::settings::confirm_recovery(s, k, overlays);
    }
    let (ink, muted) = (color(theme.ink), color(theme.muted));
    let mut list = col()
        .key("recovery-copies")
        .w_full()
        .max_h((window.1 * 0.55).max(160.0))
        .gap(metrics::SPACE_4)
        .clip_rounded(0.0)
        .scroll(ScrollSpec::default());
    for (i, copy) in s.recovery.waiting.iter().enumerate() {
        let mut item = col()
            .key(format!("recovery-copy-{i}"))
            .w_full()
            .gap(metrics::SPACE_1)
            .child(
                text(copy.name.clone())
                    .font(TextStyle {
                        weight: 600.0,
                        ..UI
                    })
                    .color(ink)
                    .wrap(),
            );
        if let Some(folder) = copy.path.as_deref().and_then(Path::parent) {
            item = item.child(line(folder.display().to_string(), muted));
        }
        item = item.child(line(
            format!("{} · {}", date_time(copy.time), size(copy.bytes)),
            muted,
        ));
        if !copy.preview.is_empty() {
            // As a block quote: indented, fainter, its line breaks run together.
            let quote = copy
                .preview
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            item = item.child(
                col()
                    .w_full()
                    .pl(metrics::SPACE_4)
                    .child(line(quote, muted)),
            );
        }
        item = item
            .child(line(copy.standing.description().into(), ink))
            .child(
                row()
                    .gap(metrics::SPACE_2)
                    .child(
                        Button::new("Restore")
                            .variant(ButtonVariant::Submit)
                            .on_press(move |s: &mut State, tx: &mut Tx| restore(s, i, tx))
                            .build(k)
                            .key(format!("recovery-restore-{i}")),
                    )
                    .child(
                        crate::ui::danger_button(k, "Discard")
                            .on_press(move |s: &mut State, tx: &mut Tx| discard(s, i, tx))
                            .build(k)
                            .key(format!("recovery-discard-{i}")),
                    ),
            );
        list = list.child(item);
    }
    let body = col()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_3)
        .child(list)
        .child(
            row().w_full().justify_end().child(
                Button::new("Decide later")
                    .on_press(later)
                    .build(k)
                    .key("recovery-later"),
            ),
        );
    Dialog::alert("recovery", "Get back unsaved text?")
        .description("Hibi closed before these notes were saved. Your files have not been changed.")
        .open(true)
        .width(520.0)
        .fit()
        .close_button(false)
        .on_close_tx(later)
        .child(body)
        .build(k, overlays);
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
