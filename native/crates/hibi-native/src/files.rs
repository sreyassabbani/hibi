//! What the file menus do: create, rename, move, copy and trash workspace entries, keeping open
//! notes pointed at their files. The filesystem work is `hibi_workspace::ops`.

use std::io;
use std::path::{Path, PathBuf};

use hibi_workspace::ops;
use rune::Tx;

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

    pub fn commit_rename(&mut self, rel: &str, name: &str, _: &mut Tx) {
        let Some(root) = self.root() else { return };
        let name = name.trim();
        if name.is_empty() || rel.rsplit('/').next() == Some(name) {
            return;
        }
        match ops::rename(&root, rel, name) {
            Ok(to) => self.moved(&root, rel, &to),
            Err(err) => self.report(&format!("rename {rel}"), &err),
        }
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
    pub fn place_entry(&mut self, rel: &str, destination: &str, copy: bool) -> io::Result<()> {
        let Some(root) = self.root() else {
            return Ok(());
        };
        if self.is_open(&root.join(destination)) {
            return Err(io::Error::other(
                "A document is open at that location. Choose another name or location.",
            ));
        }
        if copy {
            ops::copy_to(&root, rel, destination)?;
            self.rescan();
        } else {
            let to = ops::move_to(&root, rel, destination)?;
            self.moved(&root, rel, &to);
        }
        Ok(())
    }

    fn is_open(&self, path: &Path) -> bool {
        self.notes
            .iter()
            .any(|note| matches!(&note.origin, Origin::File(p) if p == path))
    }

    /// Follows an entry that moved from `from` to `to`: open notes keep their text, history and
    /// unsaved edits under the new path, and open folders stay open.
    fn moved(&mut self, root: &Path, from: &str, to: &str) {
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
        self.rescan();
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
    pub fn trash_entry(&mut self, rel: &str, tx: &mut Tx) {
        let Some(root) = self.root() else { return };
        let path = match ops::locate(&root, rel) {
            Ok(path) => path,
            Err(err) => return self.report(&format!("move {rel} to trash"), &err),
        };
        if let Err(err) = (self.trash)(&path) {
            return self.report(&format!("move {rel} to trash"), &err);
        }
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
        for tab in closing.into_iter().chain(others) {
            self.close_tab(&tab.key(), tx);
        }
        self.rescan();
        self.focus_active(tx);
    }
}
