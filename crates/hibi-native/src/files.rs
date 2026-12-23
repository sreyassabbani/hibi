//! What the file menus do: create, rename, move, copy and trash workspace entries, keeping open
//! notes pointed at their files. The filesystem work is `hibi_workspace::ops`.

use std::io;
use std::path::{Path, PathBuf};

use hibi_workspace::ops;
use rune::Tx;

use crate::moves::{Stopped, join, leaf, run_each, selected_roots};
use crate::session::{Note, Origin, State, Tab};

impl State {
    fn root(&self) -> Option<PathBuf> {
        self.workspace.as_ref().map(|ws| ws.root.clone())
    }

    /// Shows why an action failed in the status bar.
    fn report(&mut self, action: &str, err: &io::Error) {
        self.error = Some(format!("Couldn’t {action}. {err}"));
    }

    /// Creates an empty note or a folder in `parent` and starts naming it.
    pub fn create_entry(&mut self, parent: &str, folder: bool, tx: &mut Tx) {
        let Some(root) = self.root() else { return };
        let created = if folder {
            ops::create_folder(&root, parent, "untitled folder")
        } else {
            ops::create_file(&root, parent, "untitled.md")
        };
        match created {
            Ok(rel) => {
                self.rescan();
                if !folder {
                    self.open_workspace_file(&rel, tx);
                }
                self.begin_rename(&rel, tx);
            }
            Err(err) => self.report("create that", &err),
        }
    }

    /// Puts the tree row for `rel` into its name field.
    pub fn begin_rename(&mut self, rel: &str, tx: &mut Tx) {
        self.view = crate::sidebar::View::Workspace;
        self.sidebar = true;
        let Some(ws) = &mut self.workspace else {
            return;
        };
        let name = rel.rsplit('/').next().unwrap_or(rel).to_owned();
        ws.tree.reveal(rel, tx);
        // Select the name without its extension, so typing keeps the kind of file.
        ws.tree.begin_edit_stem(rel, name);
    }

    pub fn commit_rename(&mut self, rel: &str, name: &str, tx: &mut Tx) {
        let name = name.trim();
        if name.is_empty() || leaf(rel) == name {
            return;
        }
        if let Err(stopped) = self.rename_entry(rel, name, tx) {
            self.error = Some(stopped.message);
        }
    }

    /// Copies every entry of `paths` into `folder`, stopping at the first failure.
    pub fn copy_into(&mut self, paths: &[String], folder: &str) -> Result<(), Stopped> {
        run_each(&selected_roots(paths), "copied", |path| {
            self.copy_entry(path, &join(folder, leaf(path)))
        })
    }

    pub fn duplicate_entries(&mut self, paths: &[String]) {
        let Some(root) = self.root() else { return };
        let result = run_each(&selected_roots(paths), "duplicated", |path| {
            ops::duplicate(&root, path).map(|_| ())
        });
        self.rescan();
        self.error = result.err().map(|stopped| stopped.message);
    }

    pub fn open_entries(&mut self, paths: &[String], tx: &mut Tx) {
        for path in paths {
            self.open_workspace_file(path, tx);
        }
    }

    pub fn trash_entries(&mut self, paths: &[String], tx: &mut Tx) {
        let result = run_each(&selected_roots(paths), "moved to trash", |path| {
            self.try_trash(path, tx)
        });
        self.error = result.err().map(|stopped| stopped.message);
    }

    pub fn duplicate_entry(&mut self, rel: &str, _: &mut Tx) {
        let Some(root) = self.root() else { return };
        match ops::duplicate(&root, rel) {
            Ok(_) => {
                self.rescan();
            }
            Err(err) => self.report(&format!("duplicate {rel}"), &err),
        }
    }

    /// Moves or copies `rel` to `destination`, a path within the workspace with the new name.
    pub fn place_entry(
        &mut self,
        rel: &str,
        destination: &str,
        copy: bool,
        tx: &mut Tx,
    ) -> io::Result<()> {
        if !copy {
            return self
                .move_entry(rel, destination, tx)
                .map_err(|stopped| io::Error::other(stopped.message));
        }
        self.copy_entry(rel, destination)
    }

    fn copy_entry(&mut self, rel: &str, destination: &str) -> io::Result<()> {
        let Some(root) = self.root().filter(|_| destination != rel) else {
            return Ok(());
        };
        if self.is_open(&root.join(destination)) {
            return Err(io::Error::other(
                "A document is open at that location. Choose another name or location.",
            ));
        }
        ops::copy_to(&root, rel, destination)?;
        self.rescan();
        Ok(())
    }

    pub(crate) fn is_open(&self, path: &Path) -> bool {
        self.notes
            .iter()
            .any(|note| matches!(&note.origin, Origin::File(p) if p == path))
    }

    /// Follows an entry that moved from `from` to `to`: open notes keep their text, history and
    /// unsaved edits under the new path, and open folders stay open.
    pub(crate) fn moved(&mut self, root: &Path, from: &str, to: &str) {
        let (old, new) = (root.join(from), root.join(to));
        self.history.moved(old.clone(), new.clone());
        self.recovery.touch();
        for note in &mut self.notes {
            let Origin::File(path) = &mut note.origin else {
                continue;
            };
            let Ok(below) = path.strip_prefix(&old) else {
                continue;
            };
            *path = if below.as_os_str().is_empty() {
                new.clone()
            } else {
                new.join(below)
            };
            note.title = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            note.sync_title_edit();
        }
        for other in &mut self.others {
            if let Ok(below) = other.strip_prefix(&old) {
                *other = if below.as_os_str().is_empty() {
                    new.clone()
                } else {
                    new.join(below)
                };
            }
        }
        let expanded = self.expanded_folders();
        let follow = |id: &str| {
            let below = id
                .strip_prefix(from)
                .filter(|rest| rest.is_empty() || rest.starts_with('/'));
            below.map_or_else(|| id.to_owned(), |below| format!("{to}{below}"))
        };
        let picked: Vec<String> = self.selection().iter().map(|id| follow(id)).collect();
        self.rescan();
        self.select(&picked);
        // Finish moving undo trees before relocating snapshot directories so both don't race.
        self.history.writer.flush();
        self.relocate_memory(&old, &new);
        if let Some(ws) = &mut self.workspace {
            for folder in expanded {
                let below = folder
                    .strip_prefix(from)
                    .filter(|rest| rest.is_empty() || rest.starts_with('/'));
                if let Some(below) = below {
                    ws.tree.set_expanded(&format!("{to}{below}"), true);
                }
            }
        }
        self.error = None;
    }

    pub fn copy_path(&mut self, rel: &str, absolute: bool, tx: &mut Tx) {
        let Some(root) = self.root() else { return };
        tx.copy(if absolute {
            root.join(rel).display().to_string()
        } else {
            rel.to_owned()
        });
    }

    /// Moves what is remembered by path: saved versions and undo, and known workspaces.
    fn relocate_memory(&mut self, old: &Path, new: &Path) {
        let mut pending = vec![new.to_owned()];
        while let Some(path) = pending.pop() {
            if path.symlink_metadata().is_ok_and(|info| info.is_dir()) {
                let children = std::fs::read_dir(&path).into_iter().flatten().flatten();
                pending.extend(children.map(|child| child.path()));
                continue;
            }
            let Ok(below) = path.strip_prefix(new) else {
                continue;
            };
            let previous = if below.as_os_str().is_empty() {
                old.to_owned()
            } else {
                old.join(below)
            };
            if let Err(err) = self.history.relocate(&previous, &path) {
                eprintln!("Hibi: Couldn’t move history to {}. {err}", path.display());
            }
        }
        if let Some(recents) = &self.recents {
            if let Err(err) = recents.relocate(old, new) {
                eprintln!("Hibi: Couldn’t update recent workspaces. {err}");
            }
            self.recent = recents.list();
        }
    }

    pub fn copy_paths(&mut self, paths: &[String], absolute: bool, tx: &mut Tx) {
        let Some(root) = self.root() else { return };
        let paths: Vec<String> = paths
            .iter()
            .map(|rel| {
                if absolute {
                    root.join(rel).display().to_string()
                } else {
                    rel.clone()
                }
            })
            .collect();
        tx.copy(paths.join("\n"));
    }

    pub fn reveal_entry(&mut self, rel: &str, tx: &mut Tx) {
        let Some(root) = self.root() else { return };
        match ops::locate(&root, rel) {
            Ok(path) => self.reveal(&path, tx),
            Err(err) => self.report(&format!("show {rel}"), &err),
        }
    }

    /// Selects `path` in the system's file manager.
    pub fn reveal(&mut self, path: &Path, tx: &mut Tx) {
        if let Err(err) = tx.reveal_path(path) {
            self.error = Some(format!("Couldn’t show {}. {err:?}", path.display()));
        }
    }

    fn notes_under<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = (usize, &'a Note)> + 'a {
        self.notes
            .iter()
            .enumerate()
            .filter(move |(_, note)| matches!(&note.origin, Origin::File(p) if p.starts_with(path)))
    }

    pub fn has_unsaved_under(&self, rel: &str) -> bool {
        self.root().is_some_and(|root| {
            self.notes_under(&root.join(rel))
                .any(|(_, note)| note.changed())
        })
    }

    /// Moves an entry to the system trash and closes its notes. A note with unsaved edits stays
    /// open, marked as missing, so its text is never lost.
    fn try_trash(&mut self, rel: &str, tx: &mut Tx) -> io::Result<()> {
        let Some(root) = self.root() else {
            return Ok(());
        };
        let path = ops::locate(&root, rel)?;
        (self.trash)(&path)?;
        self.history.trashed(path.clone());
        let closing: Vec<Tab> = self
            .notes_under(&path)
            .filter(|(_, note)| !note.changed())
            .map(|(i, _)| Tab::Note(i))
            .collect();
        let gone = |i: &usize| self.others[*i].starts_with(&path);
        let others: Vec<Tab> = (0..self.others.len())
            .filter(gone)
            .map(Tab::Other)
            .collect();
        let gone: Vec<Tab> = closing.into_iter().chain(others).collect();
        for tab in &gone {
            self.close_tab(&tab.key(), tx);
        }
        self.forget_closed_tabs(&gone);
        self.rescan();
        self.focus_active(tx);
        Ok(())
    }
}
