//! The rows of a folder's settings page: whether it is backed up, how often and who does it.

use std::path::{Path, PathBuf};

use hibi_theme::{Colors, metrics};
use hibi_workspace::backup::{Identity, Status, StatusResult, Summary, now, parse_command};
use rune::{El, TextEdit, Tx, col, row};
use rune_kit::{Button, Kit, SegmentedControl, Switch, TextInput};

use super::words;
use crate::session::State;
use crate::settings::{change, detail_text, setting, setting_with_detail};
use crate::{color, ui};

const COMMAND: &str = "ws-backup-command";
const INTERVALS: [u32; 3] = [15, 30, 60];

/// What is being typed on the settings page.
#[derive(Default)]
pub struct Fields {
    pub(super) folder: Option<PathBuf>,
    pub(super) command: TextEdit,
    name: TextEdit,
    email: TextEdit,
}

/// Fills the fields for the folder whose page is showing.
pub(super) fn sync(s: &mut State) {
    let path = s.ui.selected_workspace.as_ref().filter(|_| s.ui.open);
    let Some(path) = path else {
        s.backups.fields.folder = None;
        return;
    };
    if s.backups.fields.folder.as_ref() == Some(path) {
        return;
    }
    let path = path.clone();
    let identity = super::suggested();
    s.backups.fields = Fields {
        command: TextEdit::new(&super::command_text(s, &path)),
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

const COMMAND_WIDTH: f32 = 240.0;

fn switch(s: &State, path: &Path, on: bool, k: &Kit) -> El {
    let target = path.to_path_buf();
    Switch::new(on)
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
        .key("ws-backups")
}

fn status_words(status: &Status) -> String {
    let at = words::when(status.finished);
    let by = if status.by == hibi_workspace::backup::HIBI {
        String::new()
    } else {
        format!(" by {}", status.by)
    };
    let went = match status.result {
        Some(StatusResult::NotPushed) => ", not pushed",
        Some(StatusResult::Conflict) => ", with a conflict",
        Some(StatusResult::Failed) => ", and failed",
        Some(StatusResult::Nothing) => ", with nothing new",
        _ => "",
    };
    format!("Last run {at}{by}{went}.")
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

/// Another tool's name, when it is looking after this repository's backups.
fn other_tool<'a>(s: &'a State, path: &Path) -> Option<&'a str> {
    s.backups.known(path)?.status.as_ref()?.other_tool(now())
}

pub(crate) fn rows(s: &State, path: &Path, theme: &Colors, k: &Kit) -> Vec<El> {
    let low = s.ui.prefs.lowercase_ui;
    let on = super::enabled_for(s, path);
    let mut rows = vec![setting(
        theme,
        "ws-setting-backups",
        &ui::case(low, "Backups"),
        ui::case(low, about(s, path, on)),
        switch(s, path, on, k),
    )];
    if !on {
        return rows;
    }
    let by_command = super::by_command(s, path);
    rows.push(runner(s, path, by_command, theme, k));
    if by_command {
        rows.push(command(s, path, theme, k));
    } else {
        rows.push(interval(s, path, theme, k));
        let unnamed = matches!(
            s.backups.known(path).and_then(|known| known.summary.as_ref()),
            Some(Summary::Repository(overview)) if overview.identity.is_none()
        );
        if unnamed {
            rows.push(identity(s, path, theme, k));
        }
    }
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
    rows
}

fn runner(s: &State, path: &Path, by_command: bool, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let target = path.to_path_buf();
    let choice = SegmentedControl::new(
        &[&ui::case(low, "Hibi"), &ui::case(low, "Command")],
        Some(usize::from(by_command)),
    )
    .label(ui::case(low, "Run by"))
    .fit()
    .on_pick(move |s: &mut State, i: usize, _: &mut Tx| {
        choose(s, &target, i == 1);
    })
    .build(k)
    .key("ws-backup-by");
    let tool = other_tool(s, path).map(str::to_owned);
    let detail = match &tool {
        Some(tool) if !by_command => Some(format!(
            "{tool} is backing this up, so Hibi isn’t scheduling."
        )),
        Some(tool) => Some(format!("{tool} is backing this up.")),
        None => None,
    };
    let offer = tool.filter(|_| !by_command).map(|_| {
        let target = path.to_path_buf();
        Button::new(ui::case(low, "Use it"))
            .on_press(move |s: &mut State, _: &mut Tx| choose(s, &target, true))
            .build(k)
            .key("ws-backup-use")
    });
    setting(
        theme,
        "ws-setting-backup-by",
        &ui::case(low, "Run by"),
        detail.map_or_else(String::new, |detail| ui::case(low, detail)),
        row()
            .gap(metrics::SPACE_2)
            .center_y()
            .children(offer)
            .child(choice),
    )
}

fn choose(s: &mut State, path: &Path, by_command: bool) {
    change(s, |prefs| {
        prefs.edit_workspace(path, |w| w.backup_by_command = by_command);
    });
    super::first_run_later(s, path);
    s.backups.changed();
}

fn interval(s: &State, path: &Path, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let chosen = super::minutes(super::prefs(s, path));
    let target = path.to_path_buf();
    let choice = SegmentedControl::new(
        &["15 min", "30 min", "60 min"],
        INTERVALS.iter().position(|&m| u64::from(m) == chosen),
    )
    .label(ui::case(low, "How often"))
    .fit()
    .on_pick(move |s: &mut State, i: usize, _: &mut Tx| {
        let minutes = INTERVALS.get(i).copied().filter(|&m| m != 30);
        change(s, |prefs| {
            prefs.edit_workspace(&target, |w| w.backup_minutes = minutes);
        });
        s.backups.changed();
    })
    .build(k)
    .key("ws-backup-every");
    setting(
        theme,
        "ws-setting-backup-every",
        &ui::case(low, "How often"),
        String::new(),
        choice,
    )
}

/// The command, which only this Mac's preferences hold.
fn command(s: &State, path: &Path, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let ours = s.backups.fields.folder.as_deref() == Some(path);
    let empty = TextEdit::default();
    let edit = if ours {
        &s.backups.fields.command
    } else {
        &empty
    };
    let target = path.to_path_buf();
    let field = TextInput::new(edit)
        .label(ui::case(low, "Command"))
        .placeholder("weft sync")
        .width(None)
        .on_edit(|s: &mut State| &mut s.backups.fields.command)
        .on_change(move |s: &mut State, _: &mut Tx| {
            let text = s.backups.fields.command.text.clone();
            change(s, |prefs| {
                prefs.edit_workspace(&target, |w| {
                    w.backup_command = (!text.trim().is_empty()).then_some(text);
                });
            });
        })
        .build(k)
        .key(COMMAND);
    let text = super::command_text(s, path);
    let wrong = (!text.trim().is_empty())
        .then(|| parse_command(&text).err())
        .flatten();
    let detail = match wrong {
        Some(err) => {
            detail_text(theme, ui::case(low, err.to_string())).color(color(theme.status_danger))
        }
        None => detail_text(
            theme,
            ui::case(
                low,
                "Hibi will run this program when you press Back up now.",
            ),
        ),
    };
    setting_with_detail(
        theme,
        "ws-setting-backup-command",
        &ui::case(low, "Command"),
        Some(detail.key("ws-backup-command-detail")),
        row()
            .w(COMMAND_WIDTH)
            .shrink_by(1.0)
            .min_w(0.0)
            .child(field),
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
        .child(setting_with_detail(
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
