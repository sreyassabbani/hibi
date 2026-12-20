//! Moving workspace entries: the "Move to…" dialog and dragging rows both come here.
//! The filesystem checks, which never replace anything, are in `hibi_workspace::ops`.

use std::io;

use hibi_workspace::ops;

use crate::session::State;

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

/// A group action that failed part way (`runEach`).
pub struct Stopped {
    pub done: usize,
    pub message: String,
}

/// Runs `step` on each path and stops at the first failure, saying how far it got.
pub fn run_each(
    paths: &[String],
    verb: &str,
    mut step: impl FnMut(&str) -> io::Result<()>,
) -> Result<(), Stopped> {
    for (done, path) in paths.iter().enumerate() {
        if let Err(err) = step(path) {
            let message = if done == 0 {
                format!("Couldn’t {} {path}. {err}", imperative(verb))
            } else {
                format!(
                    "Hibi {verb} {done} of {} items, then stopped. {err}",
                    paths.len()
                )
            };
            return Err(Stopped { done, message });
        }
    }
    Ok(())
}

fn imperative(verb: &str) -> &str {
    match verb {
        "moved" => "move",
        "copied" => "copy",
        "duplicated" => "duplicate",
        _ => "move to trash",
    }
}

impl State {
    /// Moves every entry of `paths` into `folder`, as dropping them or "Move to…" does. An entry
    /// already there stays.
    pub fn move_into(&mut self, paths: &[String], folder: &str) -> Result<(), Stopped> {
        let moves: Vec<String> = selected_roots(paths)
            .into_iter()
            .filter(|from| join(folder, leaf(from)) != *from)
            .collect();
        run_each(&moves, "moved", |from| {
            self.move_entry(from, &join(folder, leaf(from)))
        })
    }

    /// Moves `from` to `to`, a path within the workspace with the new name, and follows it with
    /// open notes and the tree.
    pub fn move_entry(&mut self, from: &str, to: &str) -> io::Result<()> {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            return Ok(());
        };
        if from != to && self.is_open(&root.join(to)) {
            return Err(io::Error::other(
                "A document is open at that location. Choose another name or location.",
            ));
        }
        let to = ops::move_to(&root, from, to)?;
        self.moved(&root, from, &to);
        Ok(())
    }
}
