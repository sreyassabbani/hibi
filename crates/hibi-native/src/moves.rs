//! Renaming and moving workspace entries: the rename field, the "Move to…" dialog and dragging
//! rows all come here.
//!
//! In an Obsidian vault the links that pointed at the moved files are updated with them, as
//! Electron does, including in notes that are open with unsaved edits: their buffers take the
//! same change as one undoable edit. The filesystem checks, which never replace anything, and the
//! all-or-nothing writes are in `hibi_workspace::{ops, relink}`.

use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use hibi_workspace::{ops, relink, vault, vault_files};
use rune::Tx;
use unicode_normalization::UnicodeNormalization;

use crate::link_updates::{Edit, Relink, apply};
use crate::session::{Note, Origin, State};
use crate::{editing, menus};

/// Drops paths inside another listed folder, which already carries them (`selectedRoots`).
pub fn selected_roots(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|path| {
            !paths.iter().any(|other| {
                path.strip_prefix(other.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            })
        })
        .cloned()
        .collect()
}

/// The last component of a workspace path.
pub fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `name` inside the folder `folder`, where an empty folder is the workspace root.
pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// An action on several entries, or a move, that didn't finish.
pub struct Stopped {
    /// How many entries it did before failing.
    pub done: usize,
    pub message: String,
}

impl Stopped {
    fn new(verb: &str, past: &str, path: &str, done: usize, total: usize, err: &io::Error) -> Self {
        let message = if done == 0 {
            format!("Couldn’t {verb} {path}. {err}")
        } else {
            format!("Hibi {past} {done} of {total} items, then stopped. {err}")
        };
        Self { done, message }
    }
}

/// Runs `step` on each path and stops at the first failure, saying how far it got (`runEach`).
pub fn run_each(
    paths: &[String],
    past: &str,
    mut step: impl FnMut(&str) -> io::Result<()>,
) -> Result<(), Stopped> {
    let verb = match past {
        "copied" => "copy",
        "duplicated" => "duplicate",
        _ => "move to trash",
    };
    for (done, path) in paths.iter().enumerate() {
        if let Err(err) = step(path) {
            return Err(Stopped::new(verb, past, path, done, paths.len(), &err));
        }
    }
    Ok(())
}

/// Moves still to run. It waits while the app asks about a vault's links.
pub struct Queue {
    root: PathBuf,
    /// Each entry's path and new path.
    moves: Vec<(String, String)>,
    done: usize,
    renaming: bool,
}

impl Queue {
    fn stopped(&self, err: &io::Error) -> Stopped {
        let path = self.moves.get(self.done).map_or("", |(from, _)| from);
        let verb = if self.renaming { "rename" } else { "move" };
        Stopped::new(verb, "moved", path, self.done, self.moves.len(), err)
    }
}

/// The new contents a move gives to files and to open notes.
struct Plan {
    files: Vec<relink::Rewrite>,
    /// Edits to open notes' buffers, by index.
    buffers: Vec<(usize, Vec<Edit>)>,
}

fn holds_links(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".canvas")
}

/// `text` with its `%20`-style escapes and backslashes undone, folded for comparing names.
fn searchable(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|&b| char::from(b).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (b'\\', ..) => at += 1,
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out)
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

/// Makes `edits` as one undo step, keeping the selection where it was in the text.
fn edit_buffer(note: &mut Note, edits: &[Edit]) {
    let follow = |at: usize| {
        let mut shift = 0isize;
        for (Range { start, end }, insert) in edits {
            if *end <= at {
                shift += insert.len() as isize - (end - start) as isize;
            } else if *start < at {
                return start.saturating_add_signed(shift) + insert.len();
            }
        }
        at.saturating_add_signed(shift)
    };
    let (anchor, focus) = (follow(note.edit.anchor), follow(note.edit.focus));
    note.edit.undo_group(|edit| {
        for (range, insert) in edits.iter().rev() {
            editing::replace(edit, range.clone(), insert);
        }
        edit.set_selection(anchor, focus);
    });
}

impl State {
    /// Moves every entry of `paths` into `folder`, as dropping them or "Move to…" does. An entry
    /// already there stays.
    pub fn move_into(
        &mut self,
        paths: &[String],
        folder: &str,
        tx: &mut Tx,
    ) -> Result<(), Stopped> {
        let moves = selected_roots(paths)
            .into_iter()
            .map(|from| {
                let to = join(folder, leaf(&from));
                (from, to)
            })
            .filter(|(from, to)| from != to)
            .collect();
        self.queue_moves(moves, false, tx)
    }

    /// Moves `from` to `to`, a path within the workspace with the new name.
    pub fn move_entry(&mut self, from: &str, to: &str, tx: &mut Tx) -> Result<(), Stopped> {
        let moves = (from != to).then(|| (from.to_owned(), to.to_owned()));
        self.queue_moves(moves.into_iter().collect(), false, tx)
    }

    pub fn rename_entry(&mut self, rel: &str, name: &str, tx: &mut Tx) -> Result<(), Stopped> {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            return Ok(());
        };
        match ops::renamed(&root, rel, name) {
            Ok(to) if to == rel => Ok(()),
            Ok(to) => self.queue_moves(vec![(rel.to_owned(), to)], true, tx),
            Err(err) => Err(Stopped::new("rename", "moved", rel, 0, 1, &err)),
        }
    }

    fn queue_moves(
        &mut self,
        moves: Vec<(String, String)>,
        renaming: bool,
        tx: &mut Tx,
    ) -> Result<(), Stopped> {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            return Ok(());
        };
        let queue = Queue {
            root,
            moves,
            done: 0,
            renaming,
        };
        self.run_moves(queue, None, tx)
    }

    /// Runs the queued moves. `answer` says whether to update links for the next one, which a
    /// vault with automatic updates off asks about each time.
    pub fn run_moves(
        &mut self,
        mut queue: Queue,
        mut answer: Option<bool>,
        tx: &mut Tx,
    ) -> Result<(), Stopped> {
        while let Some((from, to)) = queue.moves.get(queue.done).cloned() {
            match self.move_step(&queue.root, &from, &to, &mut answer, tx) {
                Ok(true) => queue.done += 1,
                Ok(false) => {
                    menus::ask_about_links(self, queue, tx);
                    return Ok(());
                }
                Err(err) => return Err(queue.stopped(&err)),
            }
        }
        Ok(())
    }

    /// Runs one move, or returns `false` when it first needs an answer about links.
    fn move_step(
        &mut self,
        root: &Path,
        from: &str,
        to: &str,
        answer: &mut Option<bool>,
        tx: &mut Tx,
    ) -> io::Result<bool> {
        if self.workspace.as_ref().is_none_or(|ws| ws.root != root) {
            return Err(io::Error::other(
                "The workspace changed, so this file operation did not run.",
            ));
        }
        if self.is_open(&root.join(to)) {
            return Err(io::Error::other(
                "A document is open at that location. Choose another name or location.",
            ));
        }
        // Refuse before asking or reading anything.
        ops::check_move(root, from, to)?;
        let update = match vault(root) {
            None => false,
            Some(vault) if vault.always_update_links => true,
            Some(_) => match answer.take() {
                Some(update) => update,
                None => return Ok(false),
            },
        };
        if !update {
            let to = ops::move_to(root, from, to)?;
            self.moved(root, from, &to);
            return Ok(true);
        }
        // A file changed elsewhere reloads, or is marked, before its links are read.
        for i in 0..self.notes.len() {
            if matches!(&self.notes[i].origin, Origin::File(path) if path.starts_with(root)) {
                self.sync_from_disk(i);
            }
        }
        let plan = self.plan_links(root, from, to)?;
        let to = relink::move_rewriting(root, from, to, &plan.files)?;
        self.moved(root, from, &to);
        self.finish_links(root, from, &to, plan, tx);
        Ok(true)
    }

    fn plan_links(&self, root: &Path, from: &str, to: &str) -> io::Result<Plan> {
        let files = vault_files(root).map_err(|err| {
            io::Error::other(format!(
                "Could not list the vault before updating links. Check its permissions. {err}"
            ))
        })?;
        let moves: HashMap<String, String> = files
            .iter()
            .filter(|path| relink::relocated(path, from, to) != **path)
            .map(|path| (path.clone(), relink::relocated(path, from, to)))
            .collect();
        // Only a file that moves, or that names one that does, can have a link to change.
        let names: Vec<String> = moves
            .keys()
            .map(|path| {
                let name = leaf(path);
                searchable(name.rsplit_once('.').map_or(name, |(stem, _)| stem))
            })
            .collect();
        let mentions = |path: &str, text: &str| {
            moves.contains_key(path) || path.to_ascii_lowercase().ends_with(".canvas") || {
                let text = searchable(text);
                names.iter().any(|name| text.contains(name.as_str()))
            }
        };
        let links = Relink::new(files.clone(), moves.clone());
        let edits = |text: &str, path: &str| -> io::Result<Vec<Edit>> {
            if !mentions(path, text) {
                return Ok(Vec::new());
            }
            if path.to_ascii_lowercase().ends_with(".canvas") {
                links.canvas(&self.parser, text, path)
            } else {
                links.markdown(&self.parser, text, path)
            }
            .map_err(io::Error::other)
        };

        let mut plan = Plan {
            files: Vec::new(),
            buffers: Vec::new(),
        };
        for path in files.iter().filter(|path| holds_links(path)) {
            let bytes = std::fs::read(root.join(path)).map_err(|err| {
                io::Error::other(format!(
                    "Could not read {path} before updating links. Check its permissions. {err}"
                ))
            })?;
            let Ok(source) = std::str::from_utf8(&bytes) else {
                if !edits(&String::from_utf8_lossy(&bytes), path)?.is_empty() {
                    return Err(io::Error::other(format!(
                        "Could not update links in {path}: the file is not valid UTF-8."
                    )));
                }
                continue;
            };
            let changes = edits(source, path)?;
            if !changes.is_empty() {
                let after = apply(source, &changes).into_bytes();
                plan.files.push(relink::Rewrite {
                    path: path.clone(),
                    after,
                    before: bytes,
                });
            }
        }
        // Open notes, whose text may be ahead of their files.
        for (i, note) in self.notes.iter().enumerate() {
            let Origin::File(path) = &note.origin else {
                continue;
            };
            let Some(rel) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
                continue;
            };
            if holds_links(rel) {
                let changes = edits(&note.edit.text, rel)?;
                if !changes.is_empty() {
                    plan.buffers.push((i, changes));
                }
            }
        }
        Ok(plan)
    }

    /// Brings open notes and their history in step with the rewritten files.
    fn finish_links(&mut self, root: &Path, from: &str, to: &str, plan: Plan, tx: &mut Tx) {
        for (i, edits) in &plan.buffers {
            edit_buffer(&mut self.notes[*i], edits);
        }
        for rewrite in plan.files {
            let path = root.join(relink::relocated(&rewrite.path, from, to));
            let (Ok(before), Ok(after)) = (
                String::from_utf8(rewrite.before),
                String::from_utf8(rewrite.after),
            ) else {
                continue;
            };
            // The text from before the move stays restorable from version history.
            if let Err(err) = self.history.before(&path, &before) {
                eprintln!("Hibi: Couldn’t keep a version of {}. {err}", path.display());
            }
            for note in &mut self.notes {
                if matches!(&note.origin, Origin::File(p) if *p == path) && *note.original == before
                {
                    note.original = after.clone().into();
                }
            }
        }
        for (i, _) in plan.buffers {
            self.edited(i, tx);
        }
    }
}
