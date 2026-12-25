//! The Backlinks view: the workspace notes that link to the open one.
//!
//! While the view is showing, a thread reads and parses the notes, and the UI thread resolves
//! their links in short slices. Open notes are read from their buffers, unsaved text and all.
//! What a file held is kept, so only a changed file is parsed again.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{self, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
    mpsc::{self, Receiver, TryRecvError},
};
use std::time::{Duration, Instant};

use hibi_lezer_md::{Parser, Span};
use hibi_theme::metrics;
use hibi_workspace::{Changes, daily::Layout};
use rune::{El, Tx, WakeKey, Waker, col};
use rune_kit::{Kit, shell::SidebarRow};

use super::search::{Stamp, checked_file, open_checked};
use super::{View, message};
use crate::icons;
use crate::links::Paths;
use crate::note_index::{Reference, references, references_at};
use crate::session::{Origin, State};

const WAKE: WakeKey = WakeKey::new(0x4849_424c);
const SLICE: Duration = Duration::from_millis(4);
// Match the guide's supported document size when indexing unopened files.
const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// How many files the reader finishes between wakes.
const BATCH: usize = 256;

/// What a file on disk linked to when it was read. `None` for one that couldn't be.
struct Cached {
    stamp: Option<Stamp>,
    refs: Option<Vec<Reference>>,
    /// Whether the stamp still has to be compared with the file's.
    doubted: bool,
}

enum Outcome {
    Unchanged,
    Read(Option<Stamp>, Option<Vec<Reference>>),
}

struct Job {
    cancelled: Arc<AtomicBool>,
    results: Receiver<(String, Outcome)>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Relaxed);
    }
}

#[derive(Default)]
pub struct Backlinks {
    inventory_stale: bool,
    /// The notes the index covers.
    known: BTreeSet<String>,
    /// Where `@2026.12.20` leads, if daily notes are on.
    days: Option<Layout>,
    disk: HashMap<String, Cached>,
    /// Notes whose links have to be resolved again.
    pending: BTreeSet<String>,
    /// Notes to read from disk, and those the running job was given.
    unread: BTreeSet<String>,
    reading: HashSet<String>,
    job: Option<Job>,
    outgoing: HashMap<String, HashSet<String>>,
    incoming: HashMap<String, BTreeSet<String>>,
    unreadable: HashSet<String>,
}

impl Backlinks {
    pub(crate) fn loading(&self) -> bool {
        self.inventory_stale || self.busy()
    }

    fn busy(&self) -> bool {
        !self.pending.is_empty() || !self.unread.is_empty() || !self.reading.is_empty()
    }

    pub(crate) fn sources(&self, target: &str) -> impl Iterator<Item = &str> {
        self.incoming
            .get(target)
            .filter(|_| !self.inventory_stale)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    pub(crate) fn incomplete(&self, target: &str) -> bool {
        self.unreadable.len() > usize::from(self.unreadable.contains(target))
    }

    pub fn invalidate_inventory(&mut self) {
        self.inventory_stale = true;
    }

    pub fn invalidate_buffer(&mut self, rel: &str) {
        if self.known.contains(rel) {
            self.remove_source(rel);
            self.unread.remove(rel);
            self.reading.remove(rel);
            self.pending.insert(rel.to_owned());
        }
    }

    pub fn invalidate_disk(&mut self, root: &Path, changes: &Changes) {
        if changes.rescan && changes.paths.is_empty() {
            // Events were lost, so any file may differ.
            self.stop();
            for cached in self.disk.values_mut() {
                cached.doubted = true;
            }
            self.invalidate_inventory();
            return;
        }
        let mut affected = Vec::new();
        for changed in &changes.paths {
            if root.starts_with(changed) {
                affected = self.known.iter().cloned().collect();
                break;
            }
            let Some(rel) = changed.strip_prefix(root).ok().and_then(Path::to_str) else {
                continue;
            };
            affected.extend(self.known.get(rel).cloned());
            // A changed folder takes everything in it.
            let folder = format!("{rel}/");
            let inside = self.known.range(folder.clone()..);
            affected.extend(inside.take_while(|p| p.starts_with(&folder)).cloned());
        }
        for rel in affected {
            self.disk.remove(&rel);
            self.invalidate_buffer(&rel);
        }
    }

    /// Takes the workspace's notes as they are now. Every link is resolved again, as a note
    /// that came or went can change where others lead, but only new files are read.
    fn set_inventory(&mut self, paths: Vec<String>, days: Option<Layout>) {
        self.days = days;
        let known: BTreeSet<String> = paths.into_iter().collect();
        for gone in std::mem::take(&mut self.known).difference(&known) {
            self.remove_source(gone);
            self.incoming.remove(gone);
            self.disk.remove(gone);
        }
        self.unread.retain(|path| known.contains(path));
        self.reading.retain(|path| known.contains(path));
        self.pending = known
            .iter()
            .filter(|path| !self.unread.contains(*path) && !self.reading.contains(*path))
            .cloned()
            .collect();
        self.known = known;
        self.inventory_stale = false;
    }

    fn remove_source(&mut self, source: &str) {
        self.unreadable.remove(source);
        if let Some(targets) = self.outgoing.remove(source) {
            for target in targets {
                if let Some(sources) = self.incoming.get_mut(&target) {
                    sources.remove(source);
                    if sources.is_empty() {
                        self.incoming.remove(&target);
                    }
                }
            }
        }
    }

    /// Whether days are links.
    pub(crate) fn days_on(&self) -> bool {
        self.days.is_some()
    }

    /// The note that `reference` opens from the note at `source`.
    pub(crate) fn leads_to(
        &self,
        source: &str,
        reference: &Reference,
        paths: &Paths,
    ) -> Option<String> {
        match reference {
            Reference::Local(href) => paths.local(source, href).map(str::to_owned),
            Reference::Wiki(name) => paths.wiki(source, name).map(str::to_owned),
            Reference::Day(day) => {
                let path = self.days.as_ref()?.path(*day);
                paths.files.contains(&path).then_some(path)
            }
        }
    }

    /// Records where `source` leads: by `buffer`'s links, or else by those read from its file.
    fn resolve(&mut self, source: String, buffer: Option<Vec<Reference>>, paths: &Paths) {
        let refs = buffer
            .as_deref()
            .or_else(|| self.disk.get(&source)?.refs.as_deref());
        let Some(refs) = refs else {
            self.remove_source(&source);
            self.unreadable.insert(source);
            return;
        };
        let targets = refs
            .iter()
            .filter_map(|reference| self.leads_to(&source, reference, paths))
            .filter(|target| *target != source)
            .collect::<HashSet<_>>();
        self.unreadable.remove(&source);
        if self.outgoing.get(&source) == Some(&targets)
            || targets.is_empty() && !self.outgoing.contains_key(&source)
        {
            return;
        }
        self.remove_source(&source);
        for target in &targets {
            self.incoming
                .entry(target.clone())
                .or_default()
                .insert(source.clone());
        }
        if !targets.is_empty() {
            self.outgoing.insert(source, targets);
        }
    }

    /// Stops the reader. What it hadn't finished is read again later.
    fn stop(&mut self) {
        if self.job.take().is_some() {
            self.unread.extend(self.reading.drain());
        }
    }

    fn start(&mut self, root: PathBuf, waker: Option<Waker>) {
        let batch: Vec<(String, Option<Stamp>)> = std::mem::take(&mut self.unread)
            .into_iter()
            .map(|path| {
                let stamp = self.disk.get(&path).and_then(|cached| cached.stamp);
                (path, stamp)
            })
            .collect();
        self.reading = batch.iter().map(|(path, _)| path.clone()).collect();
        let (send, results) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        std::thread::spawn(move || read_all(&root, batch, send, &stop, waker));
        self.job = Some(Job { cancelled, results });
    }
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if !s.showing(View::Backlinks) && !s.peek.needs_index() {
        s.backlinks.stop();
        tx.cancel_wake(WAKE);
        return false;
    }
    let Some(ws) = &s.workspace else { return false };
    if !s
        .active_relative()
        .is_some_and(|path| ws.tree.contains(&path))
    {
        tx.cancel_wake(WAKE);
        return false;
    }

    let days = crate::daily::enabled(s);
    let mut updated = s.backlinks.inventory_stale || s.backlinks.days.is_some() != days;
    if updated {
        let paths = s.workspace_files();
        let days = days.then(|| crate::daily::layout(s));
        s.backlinks.set_inventory(paths, days);
    }
    if !s.backlinks.busy() {
        s.backlinks.job = None;
        tx.cancel_wake(WAKE);
        return updated;
    }
    let mut index = std::mem::take(&mut s.backlinks);
    updated |= advance(&mut index, s);
    s.backlinks = index;
    if s.backlinks.busy() {
        tx.wake_at_key(WAKE, now + 1.0 / 60.0);
    } else {
        tx.cancel_wake(WAKE);
    }
    updated
}

/// One slice of indexing: takes what the reader sent, resolves what can be, and starts the
/// reader on the rest.
fn advance(index: &mut Backlinks, s: &State) -> bool {
    let (Some(ws), Some(paths)) = (&s.workspace, s.document_paths()) else {
        return false;
    };
    let deadline = Instant::now() + SLICE;
    let mut updated = false;

    while Instant::now() < deadline
        && let Some(job) = &index.job
    {
        match job.results.try_recv() {
            Ok((path, outcome)) => {
                // A file changed since the job started isn't wanted from it.
                if !index.reading.remove(&path) {
                    continue;
                }
                match outcome {
                    Outcome::Unchanged => {
                        if let Some(cached) = index.disk.get_mut(&path) {
                            cached.doubted = false;
                        }
                    }
                    Outcome::Read(stamp, refs) => {
                        let cached = Cached {
                            stamp,
                            refs,
                            doubted: false,
                        };
                        index.disk.insert(path.clone(), cached);
                    }
                }
                index.pending.insert(path);
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                // Anything still wanted from it was lost with it.
                updated |= !index.reading.is_empty();
                index.unreadable.extend(index.reading.drain());
                index.job = None;
            }
        }
    }

    // Built only for a slice with something to resolve, as a polling slice often has nothing.
    let buffers: HashMap<_, _> = s
        .notes
        .iter()
        .filter(|_| !index.pending.is_empty())
        .filter_map(|note| match &note.origin {
            Origin::File(path) => Some((path.as_path(), note)),
            _ => None,
        })
        .collect();
    while Instant::now() < deadline
        && let Some(path) = index.pending.pop_first()
    {
        let buffer = buffers
            .get(ws.root.join(&path).as_path())
            .map(|note| references(&note.edit.text, note.nodes()));
        if buffer.is_none() && index.disk.get(&path).is_none_or(|cached| cached.doubted) {
            index.unread.insert(path);
            continue;
        }
        index.resolve(path, buffer, paths);
        updated = true;
    }

    // The reader starts once everything it has to read is known.
    if index.job.is_none() && index.pending.is_empty() && !index.unread.is_empty() {
        index.start(ws.root.clone(), s.waker.clone());
    }
    updated
}

fn read_all(
    root: &Path,
    batch: Vec<(String, Option<Stamp>)>,
    send: mpsc::Sender<(String, Outcome)>,
    cancelled: &AtomicBool,
    waker: Option<Waker>,
) {
    let wake = || {
        if let Some(wake) = &waker {
            wake();
        }
    };
    // Without a parser, dropping the channel marks the batch unreadable.
    if let Ok(parser) = Parser::new() {
        for (i, (path, known)) in batch.into_iter().enumerate() {
            if cancelled.load(Relaxed) {
                break;
            }
            let outcome = read(root, &path, known, &parser);
            if send.send((path, outcome)).is_err() {
                break;
            }
            if i % BATCH == BATCH - 1 {
                wake();
            }
        }
    }
    drop(send);
    wake();
}

fn read(root: &Path, rel: &str, known: Option<Stamp>, parser: &Parser) -> Outcome {
    let Ok((path, stamp)) = checked_file(root, rel) else {
        return Outcome::Read(None, None);
    };
    if known == Some(stamp) {
        return Outcome::Unchanged;
    }
    Outcome::Read(Some(stamp), read_references(&path, parser).ok())
}

fn read_source(path: &Path) -> io::Result<String> {
    let mut source = String::new();
    open_checked(path)?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut source)?;
    if source.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("The note exceeds the supported size."));
    }
    Ok(source)
}

fn read_references(path: &Path, parser: &Parser) -> io::Result<Vec<Reference>> {
    let source = read_source(path)?;
    let nodes = parser
        .parse(&source)
        .map_err(|err| io::Error::other(err.to_string()))?;
    Ok(references(&source, &nodes))
}

/// A note that links somewhere, read whole to show the lines that do.
pub(crate) struct Source {
    pub path: String,
    pub text: String,
    pub nodes: Vec<Span>,
    pub refs: Vec<(Range<usize>, Reference)>,
}

/// Reads and parses `notes`, each by its path and its buffer's text if it is open, off the UI
/// thread. One that can't be read is left out.
pub(crate) fn read_sources(root: &Path, notes: Vec<(String, Option<String>)>) -> Vec<Source> {
    let Ok(parser) = Parser::new() else {
        return Vec::new();
    };
    notes
        .into_iter()
        .filter_map(|(path, buffer)| {
            let text = match buffer {
                Some(text) => text,
                None => read_source(&checked_file(root, &path).ok()?.0).ok()?,
            };
            let nodes = parser.parse(&text).ok()?;
            let refs = references_at(&text, &nodes);
            Some(Source {
                path,
                text,
                nodes,
                refs,
            })
        })
        .collect()
}

pub(super) fn view(s: &State, k: &Kit) -> El {
    let Some(ws) = &s.workspace else {
        return message(
            &icons::LINK,
            "No workspace open",
            "Open a workspace to see backlinks.",
            k,
        );
    };
    let Some(target) = s.active_relative().filter(|path| ws.tree.contains(path)) else {
        return message(
            &icons::LINK,
            "No note open",
            "Open a note to see its backlinks.",
            k,
        );
    };
    let index = &s.backlinks;
    if index.loading() && index.sources(&target).next().is_none() {
        return message(&icons::LINK, "Looking for backlinks…", "", k);
    }
    let mut list = col().w_full();
    let mut empty = true;
    let hide_ext = s.ui.prefs.hide_md_extensions;
    let hide_icons = s.ui.prefs.hide_md_icons;
    for path in index.sources(&target) {
        empty = false;
        let path = path.to_owned();
        let label = path.clone();
        let shown = crate::ui::display_name(&path, hide_ext).to_owned();
        let mut item = SidebarRow::new(shown)
            .height(metrics::SIDEBAR_ROW_HEIGHT)
            .on_select({
                let path = path.clone();
                move |s: &mut State, tx: &mut Tx| {
                    if tx.mods().cmd {
                        s.open_behind(&path);
                    } else {
                        s.open_workspace_file(&path, tx);
                    }
                }
            });
        if !(hide_icons && crate::ui::is_md(&path)) {
            item = item.icon(icons::for_file(&path));
        }
        list = list.child(
            item.build(k)
                .on_middle_press({
                    let path = path.clone();
                    move |s: &mut State, _: &mut Tx| s.open_behind(&path)
                })
                .key(format!("backlink-{path}"))
                .help(label)
                .radius(0.0)
                .pl(metrics::SPACE_4)
                .pr(metrics::SPACE_3),
        );
    }
    if empty {
        return message(
            &icons::LINK,
            "No backlinks",
            "No notes link to this note.",
            k,
        );
    }
    if index.incomplete(&target) {
        list = list.child(super::note("Some notes could not be read.", k));
    }
    list
}
