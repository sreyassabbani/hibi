//! The rows of a folder's settings page: whether it is backed up, how often, and as whom.

use std::path::{Path, PathBuf};

use hibi_theme::{Colors, metrics};
use hibi_workspace::backup::{Identity, Status, StatusResult, Summary};
use rune::{El, TextEdit, Tx, col, row};
use rune_kit::{Button, Kit, SegmentedControl, Switch, TextInput};

use super::words;
use crate::prefs::workspace_key;
use crate::session::State;
use crate::settings::nest::{child, child_with_detail, nested};
use crate::settings::{change, detail_text, setting};
use crate::{color, ui};

const INTERVALS: [u32; 3] = [15, 30, 60];

/// What is being typed on the settings page.
#[derive(Default)]
pub struct Fields {
    folder: Option<PathBuf>,
    name: TextEdit,
    email: TextEdit,
}

/// Fills the fields for the folder whose page is showing.
pub(super) fn sync(s: &mut State) {
    let path = s.ui.selected_workspace.as_ref().filter(|_| s.ui.open);
    let Some(path) = path else {
        if s.backups.fields.folder.take().is_some() {
            super::connect::forget_switch(s);
        }
        return;
    };
    if s.backups.fields.folder.as_ref() == Some(path) {
        return;
    }
    let path = path.clone();
    super::connect::forget_switch(s);
    let identity = super::suggested();
    s.backups.fields = Fields {
        name: TextEdit::new(&identity.name),
        email: TextEdit::new(&identity.email),
        folder: Some(path),
    };
}

/// Opens Settings at this folder's Backups switch.
pub fn open(s: &mut State, root: PathBuf, tx: &mut Tx) {
    s.backups.popover = false;
    crate::settings::open_workspace(s, root, tx);
    tx.scroll_into_view_in("settings-content", "ws-setting-backups");
    tx.focus("ws-backups", tx.by_keys());
}

fn switch(s: &State, path: &Path, on: bool, k: &Kit) -> El {
    let target = path.to_path_buf();
    let switch = Switch::new(on)
        .label(ui::case(s.ui.prefs.lowercase_ui, "Backups"))
        .hide_label()
        .on_toggle_tx(move |s: &mut State, _: &mut Tx| {
            let on = !super::enabled_for(s, &target);
            let saved = change(s, |prefs| {
                prefs.edit_workspace(&target, |w| w.backups = on);
            });
            if saved && on {
                super::turned_on(s, &target);
            }
        })
        .build(k)
        .key("ws-backups");
    crate::settings::workspace_mark(s, k, path, "backups", switch)
}

fn status_words(status: &Status) -> String {
    let at = words::when(status.finished);
    let went = match status.result {
        Some(StatusResult::NotPushed) => ", not pushed",
        Some(StatusResult::Conflict) => ", with a conflict",
        Some(StatusResult::Failed) => ", and failed",
        Some(StatusResult::Nothing) => ", with nothing new",
        _ => "",
    };
    format!("Last run {at}{went}.")
}

/// The one line under the switch.
fn about(s: &State, path: &Path, on: bool) -> String {
    if !on {
        return "Saves this folder with Git while Hibi is open.".to_owned();
    }
    let Some(known) = s.backups.known(path) else {
        return "Looking…".to_owned();
    };
    match &known.summary {
        None => "Looking…".to_owned(),
        Some(Summary::GitMissing) => "Git isn’t installed.".to_owned(),
        Some(Summary::Unusable(_)) => "Git can’t read this folder.".to_owned(),
        Some(Summary::NotARepository) => "Not a Git repository yet.".to_owned(),
        Some(Summary::Repository(_)) => match &known.status {
            Some(status) if status.finished > 0 => status_words(status),
            _ => "Not run yet.".to_owned(),
        },
    }
}

/// The Backups switch, and under it what only matters while it is on.
pub(crate) fn rows(s: &State, path: &Path, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let on = super::enabled_for(s, path);
    let parent = setting(
        theme,
        "ws-setting-backups",
        &ui::case(low, "Backups"),
        ui::case(low, about(s, path, on)),
        switch(s, path, on, k),
    );
    let mut rows = vec![interval(s, path, theme, k)];
    rows.extend(remote(s, path, theme, k));
    let unnamed = matches!(
        s.backups.known(path).and_then(|known| known.summary.as_ref()),
        Some(Summary::Repository(overview)) if overview.identity.is_none()
    );
    if unnamed {
        rows.push(identity(s, path, theme, k));
    }
    rows.push(super::closed::row(s, path, theme, k));
    if let Some(problem) = s
        .backups
        .known(path)
        .and_then(|known| known.problem.as_ref())
        .filter(|line| line.key == "backup-problem")
    {
        rows.push(
            row()
                .key("ws-backup-problem")
                .w_full()
                .py(metrics::SPACE_3)
                .child(detail_text(theme, problem.text.clone()).color(color(theme.status_danger))),
        );
    }
    nested(
        theme,
        "ws-group-backups",
        &ui::case(low, "Backups"),
        parent,
        on,
        rows,
    )
}

fn interval(s: &State, path: &Path, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let chosen = super::minutes(s, path);
    let target = path.to_path_buf();
    let choice = SegmentedControl::new(
        &["15 min", "30 min", "60 min"],
        INTERVALS.iter().position(|&m| u64::from(m) == chosen),
    )
    .label(ui::case(low, "How often"))
    .fit()
    .on_pick(move |s: &mut State, i: usize, _: &mut Tx| {
        // The default is left unsaid, unless the config file says a value to set again.
        let key = workspace_key(&target);
        let workspaces = &s.ui.prefs.workspaces;
        let stated = workspaces.config_value(&key, "backupMinutes").is_some();
        let minutes = INTERVALS.get(i).copied().filter(|&m| m != 30 || stated);
        if change(s, |prefs| {
            prefs.edit_workspace(&target, |w| w.backup_minutes = minutes);
        }) {
            super::chose_interval(s, &target);
        }
    })
    .build(k)
    .key("ws-backup-every");
    child(
        theme,
        "ws-setting-backup-every",
        &ui::case(low, "How often"),
        String::new(),
        crate::settings::workspace_mark(s, k, path, "backupMinutes", choice),
    )
}

/// Who the backups are committed by, for a repository that doesn't say.
fn identity(s: &State, path: &Path, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let field = |edit: &TextEdit, label: &str, key: &str, lens: fn(&mut State) -> &mut TextEdit| {
        TextInput::new(edit)
            .label(ui::case(low, label))
            .width(None)
            .on_edit(lens)
            .build(k)
            .key(key.to_owned())
    };
    let target = path.to_path_buf();
    let save = Button::new(ui::case(low, "Save"))
        .on_press(move |s: &mut State, _: &mut Tx| {
            let identity = Identity {
                name: s.backups.fields.name.text.clone(),
                email: s.backups.fields.email.text.clone(),
            };
            super::set_identity(s, target.clone(), identity);
        })
        .build(k)
        .key("ws-backup-identity-save");
    let inputs = col()
        .w_full()
        .gap(metrics::SPACE_2)
        .child(field(
            &s.backups.fields.name,
            "Name",
            "ws-backup-name",
            |s| &mut s.backups.fields.name,
        ))
        .child(field(
            &s.backups.fields.email,
            "Email",
            "ws-backup-email",
            |s| &mut s.backups.fields.email,
        ));
    col()
        .key("ws-setting-backup-identity")
        .w_full()
        .gap(metrics::SPACE_2)
        .pb(14.0)
        .child(child_with_detail(
            theme,
            "ws-backup-identity-row",
            &ui::case(low, "Committed as"),
            Some(detail_text(
                theme,
                ui::case(low, "This repository has no name and email of its own."),
            )),
            save,
        ))
        .child(inputs)
}

/// Where the backups go, and how.
fn remote(s: &State, path: &Path, theme: &Colors, k: &Kit) -> Option<El> {
    let low = s.ui.prefs.lowercase_ui;
    let Some(Summary::Repository(overview)) = s.backups.known(path)?.summary.as_ref() else {
        return None;
    };
    let link = &overview.link;
    let switching = s.backups.switching.as_ref().filter(|w| w.root == path);
    let (detail, control) = match (&overview.upstream, &link.to) {
        (None, _) => {
            let target = path.to_path_buf();
            let connect = Button::new(ui::case(low, "Connect…"))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    super::connect::open(s, target.clone(), tx)
                })
                .build(k)
                .key("ws-remote-connect");
            let only = detail_text(theme, ui::case(low, "Saved on this Mac only."));
            (only, Some(connect))
        }
        (Some(upstream), to) => {
            let name = to.as_ref().map_or(upstream.as_str(), |(name, _)| name);
            let how = to.as_ref().and_then(|(_, how)| super::connect::via(*how));
            let said = how.map_or_else(
                || name.to_owned(),
                |how| format!("{name} {} {how}", ui::case(low, "via")),
            );
            let mut detail = ui::path(
                detail_text(theme, said).wrap_anywhere(),
                0..name.len(),
                theme,
            );
            if let Some(failed) = switching.and_then(|w| w.failed.as_ref()) {
                detail = col().gap(3.0).child(detail).child(super::connect::line(
                    "ws-remote-failed",
                    &ui::case(low, failed),
                    color(theme.status_warning),
                    theme,
                ));
            }
            (
                detail,
                super::connect::switch_button(s, path, link.other, k),
            )
        }
    };
    Some(child_with_detail(
        theme,
        "ws-setting-remote",
        &ui::case(low, "Remote"),
        Some(detail.key("ws-remote")),
        control.unwrap_or_else(row),
    ))
}
