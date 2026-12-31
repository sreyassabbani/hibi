//! What Settings and the config file say about one folder's backups. The app and `hibi-backup`
//! both set their engine up here, so they commit alike.

use std::path::Path;

use super::{Engine, Identity};
use crate::settings::{Committer, Settings, Source, workspace_key};

const DEFAULT_MINUTES: u32 = 30;

impl Engine {
    /// As `settings` have it for the workspace at `root`, whose own file they have read.
    pub fn configured(mut self, settings: &Settings, root: &Path) -> Self {
        let here = settings.workspace_prefs(root);
        let seconds = |minutes: u32| u64::from(minutes) * 60;
        if interval_is_fixed(settings, root) {
            self = self.fixed(seconds(here.backup_minutes.unwrap_or(DEFAULT_MINUTES)));
        } else if let Some(minutes) = here.backup_minutes {
            self = self.every(seconds(minutes));
        }
        if let Some(Committer { name, email }) =
            settings.committer.as_deref().and_then(Committer::parse)
        {
            self = self.committer(Identity { name, email });
        }
        self.daily_log(here.daily_notes && here.daily_log)
    }
}

/// Whether the config file states the interval, so that it goes before the status file's.
pub fn interval_is_fixed(settings: &Settings, root: &Path) -> bool {
    let source = settings
        .workspaces
        .source(&workspace_key(root), "backupMinutes");
    matches!(source, Source::Config | Source::Changed)
}

/// Whether someone said no backups for this folder, so that a timer's run does nothing. A folder
/// nothing is said about is left to whoever set the timer up.
pub fn turned_off(settings: &Settings, root: &Path) -> bool {
    let source = settings.workspaces.source(&workspace_key(root), "backups");
    source != Source::Default && !settings.workspace_prefs(root).backups
}
