//! Daily notes in the app: `@` links to them and Open today's note.

pub mod menu;
#[cfg(test)]
mod tests;

use std::path::Path;

use hibi_workspace::daily::{Date, Layout, Zoned};
use hibi_workspace::write_atomic_if_unchanged;
use rune::Tx;

use crate::session::State;

#[derive(Default)]
pub struct Daily {
    /// Replaces the computer's clock, for tests and scenes.
    pub clock: Option<Zoned>,
}

impl Daily {
    fn now(&self) -> Zoned {
        self.clock.clone().unwrap_or_else(Zoned::now)
    }

    pub fn today(&self) -> Date {
        self.now().date()
    }
}

fn prefs(s: &State) -> Option<(&Path, &crate::prefs::WorkspacePrefs)> {
    let root = s.workspace.as_ref()?.root.as_path();
    Some((root, s.ui.prefs.canonical_workspace_prefs(root)?))
}

/// Whether the open workspace has daily notes.
pub fn enabled(s: &State) -> bool {
    prefs(s).is_some_and(|(_, prefs)| prefs.daily_notes)
}

/// Where the workspace keeps its daily notes.
pub fn layout(s: &State) -> Layout {
    Layout::detect(s.workspace_files().iter().map(String::as_str))
}

/// Opens today's note, creating it empty if there is none.
pub fn open_today(s: &mut State, tx: &mut Tx) {
    if !enabled(s) {
        return;
    }
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        return;
    };
    let rel = layout(s).path(s.daily.today());
    let path = root.join(&rel);
    if !path.exists() {
        let created = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| write_atomic_if_unchanged(&path, "", None));
        if let Err(err) = created {
            s.error = Some(format!("Couldn’t create {rel}. {err}"));
            return;
        }
        s.rescan();
    }
    s.open_workspace_file(&rel, tx);
}

/// Note `index` was just edited.
pub fn edited(s: &mut State, index: usize) {
    let edit = &s.notes[index].edit;
    s.suggest.typed = Some((edit.model_id(), edit.content_revision(), edit.focus));
}

/// A note with its lists, and the `@` menu open below them, for the `daily` scene.
pub fn scene(s: &mut State) {
    let dir = std::env::temp_dir().join("hibi-native-scene-daily");
    let _ = std::fs::remove_dir_all(&dir);
    let note = "# Sunday\n\nGym, then write up the lab.\n\n%% LIST CREATED %%\n- [[Lab report]]\n- [[Reading list]]\n%% END %%\n%% LIST MODIFIED %%\n- [[Roadmap]]\n%% END %%\n%% LIST DELETED %%\n%% END %%\n\nCall the lab @";
    for (path, text) in [
        ("2026/12/18.md", "Friday\n"),
        ("2026/12/19.md", "Saturday\n"),
        ("2026/12/20.md", note),
        ("Lab report.md", "# Lab report\n"),
        ("Reading list.md", "# Reading list\n"),
        ("Roadmap.md", "# Roadmap\n"),
    ] {
        let file = dir.join(path);
        let _ = std::fs::create_dir_all(file.parent().expect("parent"));
        let _ = std::fs::write(file, text);
    }
    if let Err(err) = s.open_workspace(&dir) {
        s.error = Some(err.to_string());
        return;
    }
    let root = dir.canonicalize().unwrap_or(dir);
    s.ui.prefs.edit_workspace(&root, |w| w.daily_notes = true);
    s.daily.clock = "2026-12-20T10:00[UTC]".parse().ok();
    if let Some(ws) = &mut s.workspace {
        ws.name = "Notes".into();
        for folder in ["2026", "2026/12"] {
            ws.tree.set_expanded(folder, true);
        }
    }
    if s.open_file(&root.join("2026/12/20.md")).is_ok()
        && let Some(i) = s.active_note()
    {
        let edit = &mut s.notes[i].edit;
        edit.set_caret(edit.text.len());
        edit.focused = true;
        edited(s, i);
    }
}
