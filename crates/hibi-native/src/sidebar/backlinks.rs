//! The Backlinks view: the workspace notes that link to the open one.
//!
//! The index is built in short slices on the UI thread while the view is showing, and follows
//! unsaved text in open notes.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hibi_lezer_md::Parser;
use hibi_theme::metrics;
use hibi_workspace::{Changes, daily::Layout};
use rune::{El, Tx, WakeKey, col};
use rune_kit::{Kit, shell::SidebarRow};

use super::{View, message};
use crate::icons;
use crate::links::Paths;
use crate::note_index::{Reference, references};
use crate::session::{Origin, State};

const WAKE: WakeKey = WakeKey::new(0x4849_424c);
const SLICE: Duration = Duration::from_millis(4);
// Match the guide's supported document size when indexing unopened files.
const MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Default)]
pub struct Backlinks {
    inventory_stale: bool,
    paths: Paths,
    /// Where `@2026.12.20` leads, if daily notes are on.
    days: Option<Layout>,
    disk: HashMap<String, Option<Vec<Reference>>>,
    pending: BTreeSet<String>,
    outgoing: HashMap<String, HashSet<String>>,
    incoming: HashMap<String, BTreeSet<String>>,
    unreadable: HashSet<String>,
}

impl Backlinks {
    fn loading(&self) -> bool {
        self.inventory_stale || !self.pending.is_empty()
    }

    fn sources(&self, target: &str) -> impl Iterator<Item = &str> {
        self.incoming
            .get(target)
            .filter(|_| !self.inventory_stale)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    fn incomplete(&self, target: &str) -> bool {
        self.unreadable.len() > usize::from(self.unreadable.contains(target))
    }

    pub fn invalidate_inventory(&mut self) {
        self.inventory_stale = true;
    }

    pub fn invalidate_buffer(&mut self, rel: &str) {
        if self.paths.files.contains(rel) {
            self.remove_source(rel);
            self.pending.insert(rel.to_owned());
        }
    }

    pub fn invalidate_disk(&mut self, root: &Path, changes: &Changes) {
        if changes.rescan && changes.paths.is_empty() {
            self.disk.clear();
            self.invalidate_inventory();
            return;
        }
        let affected = self
            .paths
            .files
            .iter()
            .filter(|rel| {
                let path = root.join(rel);
                changes
                    .paths
                    .iter()
                    .any(|changed| path.starts_with(changed))
            })
            .cloned()
            .collect::<Vec<_>>();
        for rel in affected {
            self.disk.remove(&rel);
            self.invalidate_buffer(&rel);
        }
    }

    fn set_inventory(&mut self, paths: Vec<String>, days: Option<Layout>) {
        self.days = days;
        self.paths = Paths::new(paths);
        self.disk.retain(|path, _| self.paths.files.contains(path));
        self.pending = self.paths.files.iter().cloned().collect();
        self.outgoing.clear();
        self.incoming.clear();
        self.unreadable.clear();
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

    fn add(
        &mut self,
        root: &Path,
        source: String,
        cached_buffer: Option<Vec<Reference>>,
        parser: &Parser,
    ) {
        let refs = match cached_buffer.as_ref() {
            Some(refs) => Some(refs),
            None => self
                .disk
                .entry(source.clone())
                .or_insert_with(|| read_references(root, &source, parser).ok())
                .as_ref(),
        };
        let Some(refs) = refs else {
            self.unreadable.insert(source);
            return;
        };
        let targets = refs
            .iter()
            .filter_map(|reference| match reference {
                Reference::Local(href) => self.paths.local(&source, href).map(str::to_owned),
                Reference::Wiki(name) => self.paths.wiki(&source, name).map(str::to_owned),
                Reference::Day(day) => {
                    let path = self.days.as_ref()?.path(*day);
                    self.paths.files.contains(&path).then_some(path)
                }
            })
            .filter(|target| *target != source)
            .collect::<HashSet<_>>();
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
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if !s.showing(View::Backlinks) {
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
    let index = &mut s.backlinks;
    if index.pending.is_empty() {
        tx.cancel_wake(WAKE);
        return updated;
    }
    let buffers: HashMap<_, _> = s
        .notes
        .iter()
        .filter_map(|note| match &note.origin {
            Origin::File(path) => Some((path.as_path(), note)),
            _ => None,
        })
        .collect();

    let deadline = Instant::now() + SLICE;
    while let Some(path) = index.pending.pop_first() {
        let absolute = ws.root.join(&path);
        index.add(
            &ws.root,
            path,
            buffers
                .get(absolute.as_path())
                .map(|note| references(&note.edit.text, note.nodes())),
            &s.parser,
        );
        updated = true;
        if Instant::now() >= deadline {
            break;
        }
    }
    if index.pending.is_empty() {
        tx.cancel_wake(WAKE);
    } else {
        tx.wake_at_key(WAKE, now + 1.0 / 60.0);
    }
    updated
}

fn checked_path(root: &Path, rel: &str) -> io::Result<PathBuf> {
    let path = root.join(rel);
    let canonical = path.canonicalize()?;
    if canonical != path || !canonical.starts_with(root) || !canonical.is_file() {
        return Err(io::Error::other("The note is no longer a workspace file."));
    }
    Ok(canonical)
}

fn read_references(root: &Path, rel: &str, parser: &Parser) -> io::Result<Vec<Reference>> {
    let path = checked_path(root, rel)?;
    let mut source = String::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut source)?;
    if source.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("The note exceeds the supported size."));
    }
    let nodes = parser
        .parse(&source)
        .map_err(|err| io::Error::other(err.to_string()))?;
    Ok(references(&source, &nodes))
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
