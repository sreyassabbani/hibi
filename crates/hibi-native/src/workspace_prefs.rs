//! The workspace settings the app shows. `hibi_workspace::settings` declares them and keeps
//! them: shared ones in `<workspace>/.hibi/workspace.json`, so they travel with the folder, and
//! what is about this Mac in `preferences.json`, so a cloned folder never chooses a program.

use std::path::Path;

use crate::prefs::workspace_key;
use crate::session::State;

impl State {
    /// Reads a workspace's settings. Returns why its file couldn't be read.
    pub(crate) fn read_workspace_prefs(&mut self, root: &Path) -> Option<String> {
        self.ui.prefs.read_workspace(root).err()
    }

    /// Reads the settings of the open workspace and every recent one.
    pub(crate) fn read_known_workspace_prefs(&mut self) {
        let open = self.workspace.as_ref().map(|ws| ws.root.clone());
        for root in open.iter().chain(&self.recent) {
            // The one that is shown reports its own problem.
            let _ = self.ui.prefs.read_workspace(root);
        }
    }

    /// Picks up outside changes as Settings shows the workspaces, or one of them.
    pub(crate) fn workspace_settings_shown(&mut self, selected: Option<&Path>) {
        self.read_known_workspace_prefs();
        self.ui.error = selected
            .filter(|path| self.ui.prefs.workspaces.is_broken(&workspace_key(path)))
            .and_then(|path| self.read_workspace_prefs(path));
    }
}

#[cfg(test)]
use crate::prefs::{Keybindings, WorkspacePrefs};
#[cfg(test)]
use serde_json::Value;
#[cfg(test)]
use std::{fs, io, path::PathBuf};

#[cfg(test)]
#[path = "workspace_prefs_tests.rs"]
mod tests;
