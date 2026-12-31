//! Wires `hibi-workspace` into the app: the open folder and its tree, saving, autosave, outside
//! changes and recent workspaces. The filesystem work itself lives in that crate.

use std::cell::OnceCell;
use std::io;
use std::path::{Path, PathBuf};

use hibi_theme::{Colors, metrics};
use hibi_workspace::{Changes, Entry, Recents, Watcher, scan, write_atomic_if_unchanged};
use rune::{Color, El, FileDialogOptions, Tx, WakeKey, col, row, text};
use rune_kit::{Button, FileNode, FileTree, Kit, Tree, TreeItem, TreeModel, TreeStyle};

use crate::links::Paths;
use crate::menus::{self, Target};
use crate::session::{Conflict, Note, Origin, State, Tab};
use crate::sidebar::{Backlinks, View};
use crate::{UI, color, icons};

const AUTOSAVE_WAKE: WakeKey = WakeKey::new(0x4849_4253);
pub const TREE: &str = "workspace-tree";

/// The folder whose notes the sidebar lists.
pub struct Workspace {
    pub root: PathBuf,
    pub name: String,
    entries: Vec<Entry>,
    /// What links can lead to: the documents, and every listed file. Built when first asked
    /// for, and dropped when `entries` change.
    documents: OnceCell<Paths>,
    listed: OnceCell<Paths>,
    pub tree: TreeModel<FileNode<()>>,
    watcher: Option<Watcher>,
    /// The open file the selection last followed.
    followed: Option<String>,
}

fn build_tree(entries: &[Entry]) -> TreeModel<FileNode<()>> {
    FileTree::new()
        .compact_folders(false)
        .key(TREE)
        .build_entries(
            entries
                .iter()
                .map(|e| (e.path.as_str(), (!e.dir).then_some(()))),
        )
        .multi_select(true)
}

/// What a workspace is called: its folder's name.
pub fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

pub(crate) fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = rel.iter().map(|p| p.to_string_lossy()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

impl State {
    pub fn use_recents(&mut self, recents: Recents) {
        self.recent = recents.list();
        self.recents = Some(recents);
        self.read_known_workspace_prefs();
    }

    /// Reopens the newest remembered workspace that still exists.
    pub fn restore_workspace(&mut self) {
        let Some(recents) = &self.recents else { return };
        for path in recents.list() {
            if !path.is_dir() {
                let _ = recents.forget(&path);
                continue;
            }
            if let Err(err) = self.open_workspace(&path) {
                self.error = Some(format!("Couldn’t open {}. {err}", path.display()));
            }
            break;
        }
        if let Some(recents) = &self.recents {
            self.recent = recents.list();
        }
    }

    pub fn open_workspace(&mut self, path: &Path) -> io::Result<()> {
        let root = match path.canonicalize() {
            Ok(root) if root.is_dir() => root,
            Ok(_) => return self.drop_recent(path, io::Error::other("It isn’t a folder.")),
            Err(err) => return self.drop_recent(path, err),
        };
        let entries = scan(&root, self.ui.prefs.all_files)?;
        // Opening the open folder again leaves its tabs as they are.
        let arriving = self.workspace.as_ref().is_none_or(|ws| ws.root != root);
        if arriving {
            self.leave_workspace_tabs(&root);
            self.peek = Default::default();
            self.peek_queries = Default::default();
        }
        let watcher = self.watch(&root);
        let name = folder_name(&root);
        if let Some(recents) = &self.recents {
            if let Err(err) = recents.remember(&root) {
                eprintln!("Hibi: Couldn’t remember {}. {err}", root.display());
            }
            self.recent = recents.list();
        }
        let unreadable = self.read_workspace_prefs(&root);
        self.wiki_ranking.take();
        self.workspace = Some(Workspace {
            tree: build_tree(&entries),
            entries,
            documents: OnceCell::new(),
            listed: OnceCell::new(),
            name,
            root,
            watcher,
            followed: None,
        });
        self.backlinks = Backlinks::default();
        self.backlinks.invalidate_inventory();
        self.search.workspace_changed();
        self.typeset.look_again();
        self.sidebar = true;
        self.keep_error = unreadable.is_some();
        self.error = unreadable;
        if arriving {
            self.restore_tabs();
        }
        self.select_active_in_tree();
        Ok(())
    }

    /// Opens a known workspace, or says why it can't be opened.
    pub fn switch_workspace(&mut self, path: &Path, tx: &mut Tx) {
        match self.open_workspace(path) {
            Ok(()) => {
                // Picking from the list is done with it. Any other view stays, now for this folder.
                if self.view == View::Workspaces {
                    self.view = View::Workspace;
                }
                self.focus_active(tx);
            }
            Err(err) => self.error = Some(format!("Couldn’t open {}. {err}", path.display())),
        }
    }

    /// Takes a folder off the list of known workspaces. The folder itself stays as it is.
    pub fn forget_workspace(&mut self, path: &Path) {
        crate::backups::closed::forgotten(self, path);
        // Without a saved list, only the one in memory has it.
        self.recent.retain(|recent| recent != path);
        if let Some(recents) = &self.recents {
            if let Err(err) = recents.forget(path) {
                self.error = Some(format!("Couldn’t remove {}. {err}", path.display()));
            }
            self.recent = recents.list();
        }
    }

    pub fn is_folder(&self, rel: &str) -> bool {
        self.workspace
            .as_ref()
            .is_some_and(|ws| ws.entries.iter().any(|e| e.dir && e.path == rel))
    }

    pub fn expanded_folders(&self) -> Vec<String> {
        self.workspace.as_ref().map_or_else(Vec::new, |ws| {
            ws.entries
                .iter()
                .filter(|e| e.dir && ws.tree.is_expanded(&e.path))
                .map(|e| e.path.clone())
                .collect()
        })
    }

    fn watch(&self, root: &Path) -> Option<Watcher> {
        let waker = self.waker.clone();
        Watcher::new(root, move || {
            if let Some(wake) = &waker {
                wake();
            }
        })
        .map_err(|err| eprintln!("Hibi: Not watching {}. {err}", root.display()))
        .ok()
    }

    /// The window hands out its waker after the state exists. A workspace restored before that
    /// starts watching again so changes can wake the app.
    pub fn attach_waker(&mut self, waker: rune::Waker) {
        self.waker = Some(waker);
        let root = self.workspace.as_ref().map(|ws| ws.root.clone());
        if let (Some(root), true) = (root, self.workspace.is_some()) {
            let watcher = self.watch(&root);
            if let Some(ws) = &mut self.workspace {
                ws.watcher = watcher;
            }
        }
    }

    // A folder that can't be opened any more leaves the recents list, as in Electron.
    fn drop_recent(&mut self, path: &Path, err: io::Error) -> io::Result<()> {
        if let Some(recents) = &self.recents {
            let _ = recents.forget(path);
            self.recent = recents.list();
        }
        Err(err)
    }

    /// The notes the workspace holds, as `/`-separated paths from its root.
    pub fn workspace_files(&self) -> Vec<String> {
        let mut files = self.listed_files();
        files.retain(|path| hibi_workspace::is_document_name(path));
        files
    }

    /// Link targets among the workspace's notes.
    pub(crate) fn document_paths(&self) -> Option<&Paths> {
        let ws = self.workspace.as_ref()?;
        Some(
            ws.documents
                .get_or_init(|| Paths::new(self.workspace_files())),
        )
    }

    /// Link targets among every listed file.
    pub(crate) fn listed_paths(&self) -> Option<&Paths> {
        let ws = self.workspace.as_ref()?;
        Some(ws.listed.get_or_init(|| Paths::new(self.listed_files())))
    }

    /// The files the sidebar would list for the folder at `root`, without opening it.
    pub fn files_in(&self, root: &Path) -> Result<Vec<String>, String> {
        let entries = scan(root, self.ui.prefs.all_files)
            .map_err(|err| format!("couldn’t read {}. {err}", root.display()))?;
        Ok(entries
            .into_iter()
            .filter(|e| !e.dir)
            .map(|e| e.path)
            .collect())
    }

    /// Every file the sidebar lists, for quick open.
    pub fn listed_files(&self) -> Vec<String> {
        self.workspace.as_ref().map_or_else(Vec::new, |ws| {
            ws.entries
                .iter()
                .filter(|e| !e.dir)
                .map(|e| e.path.clone())
                .collect()
        })
    }

    pub fn open_workspace_file(&mut self, rel: &str, tx: &mut Tx) {
        let Some(ws) = &self.workspace else { return };
        let path = ws.root.join(rel);
        match self.open_file(&path) {
            Ok(()) => self.focus_active(tx),
            Err(err) => self.error = Some(format!("Couldn’t open {}. {err}", path.display())),
        }
    }

    pub fn active_relative(&self) -> Option<String> {
        let ws = self.workspace.as_ref()?;
        if let Some(Tab::Other(i)) = self.active {
            return relative(&ws.root, self.others.get(i)?);
        }
        match &self.notes.get(self.active_note()?)?.origin {
            Origin::File(path) => relative(&ws.root, path),
            _ => None,
        }
    }

    /// Selects the active file's row and scrolls to it. A group picked in the tree stays until
    /// another file is shown.
    pub fn reveal_active(&mut self, tx: &mut Tx) {
        let rel = self.active_relative();
        let Some(ws) = &mut self.workspace else {
            return;
        };
        if ws.followed == rel && ws.tree.selected().nth(1).is_some() {
            return;
        }
        ws.followed.clone_from(&rel);
        if !rel.is_some_and(|rel| ws.tree.reveal(&rel, tx)) {
            ws.tree.clear_selection();
        }
    }

    fn select_active_in_tree(&mut self) {
        let rel = self.active_relative();
        let Some(ws) = &mut self.workspace else {
            return;
        };
        match rel.filter(|rel| ws.tree.contains(rel)) {
            Some(rel) => {
                ws.tree.expand_to(&rel);
                ws.tree.select(&rel);
            }
            None => ws.tree.clear_selection(),
        }
    }

    /// Scans again and rebuilds the tree if the folder's contents differ, keeping open folders.
    pub fn rescan(&mut self) -> bool {
        let open = self.expanded_folders();
        let picked = self.selection();
        let Some(ws) = &mut self.workspace else {
            return false;
        };
        let entries = match scan(&ws.root, self.ui.prefs.all_files) {
            Ok(entries) => entries,
            Err(err) => {
                self.error = Some(format!("Couldn’t read {}. {err}", ws.root.display()));
                return true;
            }
        };
        if entries == ws.entries {
            return false;
        }
        self.daily.rescanned(&ws.entries, &entries);
        // Another app can change the folder while a name is being typed here.
        let naming = ws.tree.editing().map(str::to_owned);
        let naming = naming.zip(ws.tree.editor().map(|edit| edit.text.clone()));
        ws.tree = build_tree(&entries);
        if let Some((id, typed)) = naming.filter(|(id, _)| ws.tree.contains(id)) {
            ws.tree.expand_to(&id);
            ws.tree.begin_edit(&id, typed);
        }
        for path in &open {
            if ws.tree.contains(path) {
                ws.tree.set_expanded(path, true);
            }
        }
        ws.entries = entries;
        ws.documents.take();
        self.wiki_ranking.take();
        ws.listed.take();
        self.backlinks.invalidate_inventory();
        self.search.invalidate();
        if picked.iter().any(|id| ws.tree.contains(id)) {
            self.select(&picked);
        } else {
            self.select_active_in_tree();
        }
        true
    }

    /// The tree's selected rows, in tree order.
    pub fn selection(&self) -> Vec<String> {
        self.workspace.as_ref().map_or_else(Vec::new, |ws| {
            ws.tree.selected().map(str::to_owned).collect()
        })
    }

    /// Selects exactly the rows of `ids` that the tree has.
    pub fn select(&mut self, ids: &[String]) {
        if let Some(ws) = &mut self.workspace {
            ws.tree.clear_selection();
            for id in ids {
                ws.tree.set_selected(id, true);
            }
        }
    }

    pub fn save_active(&mut self, tx: &mut Tx) {
        self.commit_typed_title(tx);
        let Some(i) = self.active_note() else { return };
        if matches!(self.notes[i].origin, Origin::File(_)) {
            self.write_note(i, false);
        } else {
            self.save_as(i, tx);
        }
    }

    pub fn save_active_as(&mut self, tx: &mut Tx) {
        if let Some(i) = self.active_note() {
            self.save_as(i, tx);
        }
    }

    /// Writes a note's unsaved text to its file without waiting for autosave. A note that
    /// conflicts with its file stays as it is until the person chooses.
    pub(crate) fn save_now(&mut self, i: usize) {
        if self.notes[i].changed() && self.notes[i].conflict.is_none() {
            self.write_note(i, true);
        }
    }

    /// Creates `name` in the workspace folder from draft `i`. An existing file is never replaced.
    pub(crate) fn save_draft(&mut self, i: usize, name: &str, tx: &mut Tx) -> Result<(), String> {
        let Some(ws) = &self.workspace else {
            return Ok(());
        };
        let path = ws.root.join(name);
        hibi_workspace::ops::validate_name(name)
            .map_err(|err| err.to_string())
            .and_then(|()| {
                if path.symlink_metadata().is_ok() || self.is_open(&path) {
                    return Err(
                        "A file or folder exists at that location. Choose another name.".into(),
                    );
                }
                self.write_new(i, path, false, tx)
            })
            .map_err(|err| format!("Couldn’t create {name}. {err}"))?;
        if self.active_note() == Some(i) {
            self.reveal_active(tx);
        }
        Ok(())
    }

    /// Writes a file-backed note and marks it saved. Failures keep the text and say why.
    pub(crate) fn write_note(&mut self, i: usize, automatic: bool) -> bool {
        let note = &mut self.notes[i];
        let Origin::File(path) = &note.origin else {
            return false;
        };
        let text = note.edit.text.clone();
        // Only an explicit save after the notice can replace a version we did not write.
        let expected = match (automatic, note.conflict) {
            (false, Some(Conflict::Missing)) => None,
            _ => Some(note.original.clone()),
        };
        let expected = expected.as_deref();
        let archive = expected
            .filter(|previous| *previous != text)
            .map_or(Ok(None), |previous| self.history.before(path, previous));
        let result = write_atomic_if_unchanged(path, &text, expected);
        match result {
            Ok(true) => {
                note.original = note.tree.snapshot(text);
                note.conflict = None;
                note.edited_at = None;
                note.save_failed = false;
                self.backups.changed();
                self.error = archive
                    .and_then(|before| {
                        let after = self.history.after(path, &note.original, automatic)?;
                        note.tree.saved_as(expected.zip(before), after);
                        self.history
                            .save_undo(path, &note.tree, self.ui.prefs.editor.keep_undo)
                    })
                    .err()
                    .map(|err| {
                        format!(
                            "Saved {}, but couldn’t add this version to history. {err}",
                            note.title
                        )
                    });
                true
            }
            Ok(false) => self.sync_from_disk(i),
            Err(err) => {
                note.edited_at = None;
                note.save_failed = true;
                self.error = Some(format!(
                    "Couldn’t save {}. Your text is still here. {err}",
                    note.title
                ));
                true
            }
        }
    }

    // A draft or sample has no file yet. Ask where it goes, starting in the workspace.
    pub fn save_as(&mut self, i: usize, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Save note".into(),
            directory: self.workspace.as_ref().map(|ws| ws.root.clone()),
            file_name: Some(self.notes[i].title.clone()),
            ..Default::default()
        }
        .filter("Documents", &["md", "markdown", "txt", "typ", "tex"]);
        tx.save_file(options, move |s: &mut State, result, tx| match result {
            Ok(Some(path)) => s.finish_save_as(i, path, tx),
            Ok(None) => {}
            Err(err) => s.error = Some(format!("Couldn’t open the save panel. {err}")),
        });
    }

    fn finish_save_as(&mut self, i: usize, mut path: PathBuf, tx: &mut Tx) {
        if path.extension().is_none() {
            path.set_extension("md");
        }
        let path = path.canonicalize().unwrap_or(path);
        let taken = self
            .notes
            .iter()
            .enumerate()
            .any(|(j, n)| j != i && matches!(&n.origin, Origin::File(p) if *p == path));
        if taken {
            self.error = Some(format!(
                "{} is already open in another note.",
                path.display()
            ));
            return;
        }
        match self.write_new(i, path.clone(), true, tx) {
            Ok(()) => self.focus_active(tx),
            Err(err) => self.error = Some(format!("Couldn’t save {}. {err}", path.display())),
        }
    }

    /// Writes note `i` to `path` and makes it the note's file. With `replace`, a file already
    /// there is kept in version history and overwritten. Without, it makes the write fail.
    fn write_new(
        &mut self,
        i: usize,
        path: PathBuf,
        replace: bool,
        tx: &mut Tx,
    ) -> Result<(), String> {
        let text = self.notes[i].edit.text.clone();
        let write = (|| {
            let previous = match std::fs::read_to_string(&path) {
                _ if !replace => None,
                Ok(previous) => Some(previous),
                Err(err) if err.kind() == io::ErrorKind::NotFound => None,
                Err(err) => return Err(err),
            };
            if let Some(previous) = &previous
                && previous != &text
            {
                self.history.before(&path, previous)?;
            }
            if !write_atomic_if_unchanged(&path, &text, previous.as_deref())? {
                return Err(io::Error::other("The destination changed while saving."));
            }
            Ok(())
        })();
        write.map_err(|err| err.to_string())?;
        let path = path.canonicalize().unwrap_or(path);
        let history = self.history.after(&path, &text, false).and_then(|version| {
            self.notes[i].tree.saved_as(None, version);
            self.history
                .save_undo(&path, &self.notes[i].tree, self.ui.prefs.editor.keep_undo)
        });
        let note = &mut self.notes[i];
        note.title = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        note.sync_title_edit();
        note.origin = Origin::File(path);
        note.original = note.tree.snapshot(text);
        note.conflict = None;
        note.edited_at = None;
        self.error = history.err().map(|err| {
            format!(
                "Saved {}, but couldn’t add this version to history. {err}",
                note.title
            )
        });
        self.rescan();
        self.text_changed(i, tx.clock());
        Ok(())
    }

    /// Tells the views that read workspace notes that note `i` reads differently now.
    fn text_changed(&mut self, i: usize, now: f64) {
        if let (Some(ws), Origin::File(path)) = (&self.workspace, &self.notes[i].origin)
            && let Some(rel) = relative(&ws.root, path)
        {
            self.backlinks.invalidate_buffer(&rel);
            self.search.edited(now);
        }
    }

    /// Refresh syntax and workspace indexes, and schedule autosave after a user edit.
    pub fn edited(&mut self, i: usize, tx: &mut Tx) {
        self.clear_picked();
        self.remote.typed_at = Some(tx.clock());
        let now = self.history.now();
        let note = &mut self.notes[i];
        note.follow_edit(now, &self.parser);
        crate::suggest::changed(self);
        crate::daily::edited(self, i, tx.clock());
        self.text_changed(i, tx.clock());
        let note = &mut self.notes[i];
        note.edited_at = Some(tx.clock());
        note.save_failed = false;
        self.recovery.changed(tx);
        let note = &self.notes[i];
        let autosave = self.ui.prefs.autosave;
        if autosave.enabled && matches!(note.origin, Origin::File(_)) {
            tx.wake_at_key(AUTOSAVE_WAKE, tx.clock() + autosave.delay as f64);
        }
    }

    /// Runs on every frame the app is awake: outside changes first, then autosave.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let changes = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.watcher.as_ref())
            .map(Watcher::drain);
        let mut visible = changes.is_some_and(|c| !c.is_empty() && self.apply_changes(c));
        visible |= self.autosave_tick(now, tx);
        self.sync_scroll(tx);
        if std::mem::take(&mut self.open_tabs.focus) && !self.modal() && !self.ui.open {
            tx.focus_when_shown(self.editor(), false);
        }
        self.remember_tabs(false);
        if let Some(error) = self.open_tabs.writer.take_error() {
            self.error = Some(error);
            visible = true;
        }
        if let Some(error) = self.history.writer.take_error() {
            self.error = Some(error);
            visible = true;
        }
        visible
    }

    fn autosave_tick(&mut self, now: f64, tx: &mut Tx) -> bool {
        let autosave = self.ui.prefs.autosave;
        if !autosave.enabled {
            tx.cancel_wake(AUTOSAVE_WAKE);
            return false;
        }
        let delay = autosave.delay as f64;
        let mut next: Option<f64> = None;
        let mut saved = false;
        for i in 0..self.notes.len() {
            let note = &mut self.notes[i];
            if !matches!(note.origin, Origin::File(_)) {
                continue;
            }
            if !note.changed() {
                note.edited_at = None;
                continue;
            }
            if note.conflict.is_some() || note.save_failed {
                continue;
            }
            let since = *note.edited_at.get_or_insert(now);
            if now - since >= delay {
                saved |= self.write_note(i, true);
            } else {
                next = Some(next.map_or(since + delay, |n| n.min(since + delay)));
            }
        }
        match next {
            Some(due) => tx.wake_at_key(AUTOSAVE_WAKE, due),
            None => tx.cancel_wake(AUTOSAVE_WAKE),
        }
        saved
    }

    fn apply_changes(&mut self, changes: Changes) -> bool {
        if let Some(ws) = &self.workspace {
            self.backlinks.invalidate_disk(&ws.root, &changes);
            self.typeset.files_changed(&changes.paths);
        }
        self.search.invalidate();
        self.daily.changed_on_disk();
        self.backups.changed();
        self.wiki_ranking.take();
        // The search view refreshes its results on the next poll.
        let mut visible = self.showing(View::Search) || self.showing(View::Tags);
        if changes.rescan {
            visible |= self.rescan();
        }
        for i in 0..self.notes.len() {
            let Origin::File(path) = &self.notes[i].origin else {
                continue;
            };
            // A changed folder above a note (renamed, deleted) may not report the note itself.
            if path.ancestors().any(|p| changes.paths.contains(p)) {
                visible |= self.sync_from_disk(i);
            }
        }
        visible
    }

    /// Brings a note in line with its file after an outside change. A clean buffer reloads
    /// silently. A buffer with unsaved edits is never touched: the note keeps its text and warns.
    pub(crate) fn sync_from_disk(&mut self, i: usize) -> bool {
        let Origin::File(path) = &self.notes[i].origin else {
            return false;
        };
        let disk = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let note = &mut self.notes[i];
                return note.conflict.replace(Conflict::Missing) != Some(Conflict::Missing);
            }
            // Mid-write or not text. Another event will follow when it settles.
            Err(_) => return false,
        };
        let parser = &self.parser;
        let note = &mut self.notes[i];
        if disk == *note.original {
            // A file that came back is no longer missing. An outside edit stays flagged until
            // Save or Reload answers it, or autosave would replace it after the next event.
            return note
                .conflict
                .take_if(|conflict| *conflict == Conflict::Missing)
                .is_some();
        }
        if note.changed() {
            note.original = disk.into();
            return note.conflict.replace(Conflict::Changed) != Some(Conflict::Changed);
        }
        note.load(disk, parser);
        true
    }

    /// Takes the file's text as the watcher does, without waiting for it.
    #[cfg(test)]
    pub fn reload_from_disk(&mut self, i: usize) {
        self.sync_from_disk(i);
    }

    /// Discards the buffer in favor of the file's text, from the notice's Reload button.
    pub fn reload_note(&mut self, i: usize) {
        let note = &mut self.notes[i];
        let disk = note.original.to_string();
        note.load(disk, &self.parser);
        self.text_changed(i, 0.0);
    }
}

impl Note {
    /// Replaces the buffer and its history with `text` read from the file, keeping the caret.
    fn load(&mut self, text: String, parser: &hibi_lezer_md::Parser) {
        let caret = self.edit.focus.min(text.len());
        self.edit.replace_text(text);
        self.edit.set_caret(caret);
        // Another app's text ends the history, as its steps no longer fit.
        self.edit.clear_history();
        let revision = self.tree.revision + 1;
        self.tree = crate::undo_tree::Tree::new(&self.edit.text);
        self.tree.revision = revision;
        self.original = self.tree.text.clone();
        self.conflict = None;
        self.edited_at = None;
        self.reparse(parser);
    }
}

/// The folder's tree for the sidebar body, with indentation inside the full-width hit target.
pub fn tree(s: &State, theme: &Colors, k: &Kit) -> El {
    let mut style = TreeStyle::from_kit(k)
        .radius(0.0)
        .hover(k.c.hover)
        .label(UI, k.c.text_base, k.c.text_base)
        .chevron_colors(k.c.icon_muted, k.c.icon_muted);
    style.row_height = metrics::SIDEBAR_ROW_HEIGHT;
    style.padding = metrics::SPACE_2;
    style.guides = false;
    // The shared highlight marks the selection instead.
    style.selected = Color::TRANSPARENT;
    let active = color(theme.active);
    let (kit, colors) = (k.clone(), *theme);
    let picked = s
        .workspace
        .as_ref()
        .map_or(0, |ws| ws.tree.selected().count());
    let hide_ext = s.ui.prefs.hide_md_extensions;
    let hide_icons = s.ui.prefs.hide_md_icons;
    let tree = Tree::new(
        |s: &State| &s.workspace.as_ref().expect("workspace").tree,
        |s: &mut State| &mut s.workspace.as_mut().expect("workspace").tree,
        FileNode::label,
    )
    .row(move |node, row| {
        let is_md = !node.dir && crate::ui::is_md(&node.name);
        let label = crate::ui::display_name(&node.name, !node.dir && hide_ext);
        let item = TreeItem::new(label);
        if is_md && hide_icons {
            item
        } else {
            item.icon(match (node.dir, row.expanded) {
                (true, Some(true)) => &icons::FOLDER_OPEN,
                (true, _) => &icons::FOLDER,
                (false, _) => icons::of_file(&node.name),
            })
        }
    })
    .row_el(move |s: &State, _, row, mut el| {
        let tree = &s.workspace.as_ref().expect("workspace").tree;
        if tree.is_selected(row.id) {
            el = crate::explorer::mark(el, picked > 1, active);
        }
        crate::explorer::row_el(s, row.id, el, picked, &kit, &colors)
    })
    .on_drag_payload(crate::explorer::drag)
    .style(style)
    .name("Workspace files")
    .open_on_click(true)
    .on_menu(crate::explorer::menu)
    .on_background_menu(|s: &mut State, at, _| menus::open(s, Target::Root, at))
    .on_rename(State::commit_rename)
    .on_open(|s: &mut State, id, tx| s.open_workspace_file(id, tx))
    .build(s, k);
    crate::explorer::background(s, tree, k)
}

/// The notice above a note whose file changed or went away, as Electron's document notice.
pub fn notice(s: &State, i: usize, theme: &Colors, k: &Kit) -> Option<El> {
    let note = &s.notes[i];
    let (title, message) = match note.conflict? {
        Conflict::Changed if note.changed() => (
            format!("{} changed outside Hibi.", note.title),
            "Your unsaved changes are still here. Save to replace the file with them, or reload to use the file’s version.",
        ),
        Conflict::Changed => return None,
        Conflict::Missing => (
            format!("{} was moved or deleted outside Hibi.", note.title),
            "Save to keep this text.",
        ),
    };
    let warning = color(theme.status_warning);
    let mut body = col()
        .gap(metrics::SPACE_1)
        .grow(1.0)
        .min_w(0.0)
        .child(text(title).font(UI).color(color(theme.ink)))
        .child(text(message).font(UI).color(color(theme.muted)));
    if note.conflict == Some(Conflict::Changed) {
        body = body.child(
            row().child(
                Button::new("Reload")
                    .on_press(move |s: &mut State, _: &mut Tx| s.reload_note(i))
                    .build(k)
                    .key("reload-disk"),
            ),
        );
    }
    Some(
        row()
            .key("document-notice")
            .role("status")
            .w_full()
            .padding(metrics::SPACE_4)
            .mb(metrics::SPACE_3)
            .gap(metrics::SPACE_3)
            .radius(metrics::RADIUS_CONTROL)
            .fill(color(theme.surface))
            .border(1.0, warning.alpha(0.4))
            .child(rune::icon(&icons::WARNING, metrics::ICON_SIZE).color(warning))
            .child(body),
    )
}

impl State {
    /// A demo folder for `--snap`: nested folders, one open note, and optionally the notice for
    /// a note edited here while its file changed elsewhere.
    pub fn workspace_scene(&mut self, conflict: bool) {
        use crate::session::{DEMO, READING};
        let dir = std::env::temp_dir().join("hibi-native-scene-workspace");
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in [
            ("Field notes.md", DEMO),
            ("Reading list.md", READING),
            ("Inbox.md", "# Inbox\n"),
            ("Journal/2026-12-18.md", "# Thursday\n"),
            ("Journal/2026-12-19.md", "# Friday\n"),
            ("Projects/Garden/Seeds.txt", "Basil\nChives\n"),
            ("Projects/Hibi/Roadmap.md", "# Roadmap\n"),
            ("Projects/Hibi/Notes 2.md", "# Notes 2\n"),
            ("Projects/Hibi/Notes 10.md", "# Notes 10\n"),
            ("Projects/Hibi/budget.csv", "item,cost\nseeds,12\n"),
        ] {
            let file = dir.join(path);
            let _ = std::fs::create_dir_all(file.parent().expect("parent"));
            let _ = std::fs::write(file, text);
        }
        if let Err(err) = self.open_workspace(&dir) {
            self.error = Some(err.to_string());
            return;
        }
        if let Some(ws) = &mut self.workspace {
            ws.name = "Field notebook".into();
            for folder in ["Journal", "Projects", "Projects/Hibi"] {
                ws.tree.set_expanded(folder, true);
            }
        }
        if self
            .open_file(&dir.join("Projects/Hibi/Roadmap.md"))
            .is_ok()
        {
            self.select_active_in_tree();
        }
        if conflict && let Some(i) = self.active_note() {
            let note = &mut self.notes[i];
            note.edit.replace_text("# Roadmap\n\nMy edit.\n");
            note.original = String::from("# Roadmap\n\nEdited elsewhere.\n").into();
            note.conflict = Some(Conflict::Changed);
            note.reparse(&self.parser);
        }
    }
}
