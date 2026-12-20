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

impl State {
    /// Moves every entry of `paths` into `folder`, as dropping them does. An entry already there
    /// stays. It stops at the first failure and says how far it got.
    pub fn move_into(&mut self, paths: &[String], folder: &str) {
        let moves: Vec<(String, String)> = selected_roots(paths)
            .into_iter()
            .filter_map(|from| {
                let to = join(folder, leaf(&from));
                (to != from).then_some((from, to))
            })
            .collect();
        let total = moves.len();
        for (done, (from, to)) in moves.into_iter().enumerate() {
            if let Err(err) = self.move_entry(&from, &to) {
                self.error = Some(if done == 0 {
                    format!("Couldn’t move {from}. {err}")
                } else {
                    format!("Hibi moved {done} of {total} items, then stopped. {err}")
                });
                return;
            }
        }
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
