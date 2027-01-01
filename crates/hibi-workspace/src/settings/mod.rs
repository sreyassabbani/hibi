//! Every setting Hibi has, the files that hold them and which value wins.
//!
//! - `config.json` is the person's (or Nix's). Hibi only reads it: [`Config`]. A change made in
//!   Settings over it holds until the file says something else: see [`Difference`].
//! - `preferences.json` holds what was chosen in Settings, and only what isn't a default.
//! - `state.json` holds what Hibi remembers by itself, such as sidebar widths.
//! - `<workspace>/.hibi/workspace.json` holds what travels with a folder.
//!
//! [`table`] declares each setting once. [`Settings`] reads the files, gives the value in effect
//! with where it came from, and writes back only what changed. There is no UI here, so
//! `hibi-backup` resolves settings the same way the app does.

mod config;
mod export;
mod folder;
mod over;
mod store;
pub mod table;
mod values;
mod workspaces;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

pub use config::Config;
pub use export::{Wanted, json as export_json, nix as export_nix};
pub use over::{Difference, Place};
pub use store::{BEFORE_SPLIT, Settings, Source};
pub use table::{GENERAL, Kind, Setting, Travel, WORKSPACE, WorkspacePrefs, general, workspace};
pub use values::{
    Autosave, Committer, DEFAULT_DARK, Editor, Indent, Keybindings, Recovery, Values, View,
};
pub use workspaces::Store;

/// `HIBI_PREFS`, or `preferences.json` in the folder of Hibi's own data.
pub fn preferences_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("HIBI_PREFS") {
        return Some(path.into());
    }
    crate::Recents::default_directory().map(|dir| dir.join("preferences.json"))
}

/// The name a workspace's settings are kept under.
pub fn workspace_key(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// `~/notes` as the folder it names.
pub fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.into(),
    }
}
