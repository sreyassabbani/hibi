//! The Backups row of a folder's settings page: whether it is backed up, and in its sentence how
//! often, to where and as whom.

use std::path::{Path, PathBuf};

use hibi_theme::{Colors, metrics};
use hibi_workspace::backup::{Identity, Summary};
use hibi_workspace::settings::{Committer, Place};
use rune::{El, TextEdit, Tx, col};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, Switch, TextInput};

use super::words::{self, Level};
use crate::prefs::workspace_key;
use crate::session::State;
use crate::settings::sentence::{Choice, Sentence, Word};
use crate::settings::{change, detail_text, points_at, setting_with_detail};
use crate::{color, menus, ui};

const INTERVALS: [u32; 3] = [15, 30, 60];
const HOW_OFTEN: &str = "How often";

/// What is being typed about a folder's backups.
#[derive(Default)]
pub struct Fields {
    folder: Option<PathBuf>,
    name: TextEdit,
    email: TextEdit,
    /// The dialog that gives the repository a name and email is open.
    naming: bool,
}

/// Fills the fields for the folder whose page is showing.
pub(super) fn sync(s: &mut State) {
    let path = s.ui.selected_workspace.as_ref().filter(|_| s.ui.open);
    let Some(path) = path else {
        if s.backups.fields.folder.take().is_some() {
            s.backups.fields.naming = false;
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
        naming: false,
    };
}

/// Opens Settings at this folder's Backups switch.
pub fn open(s: &mut State, root: PathBuf, tx: &mut Tx) {
    s.backups.popover = false;
    crate::settings::open_workspace(s, root, tx);
    tx.scroll_into_view_in("settings-content", "ws-setting-backups");
    tx.focus("ws-backups", tx.by_keys());
}

/// The folder's page with the dialog that asks who commits.
pub fn open_identity(s: &mut State, root: PathBuf, tx: &mut Tx) {
    open(s, root, tx);
    // Filled for this folder now, so the next frame doesn't close what is asked here.
    sync(s);
    name_committer(s, tx);
}

fn name_committer(s: &mut State, tx: &mut Tx) {
    s.backups.fields.naming = true;
    tx.focus_when_shown("ws-backup-name", false);
}

fn switch(s: &State, path: &Path, on: bool, k: &Kit) -> El {
    let target = path.to_path_buf();
    let switch = Switch::new(on)
        .label(ui::case_names(s.ui.prefs.lowercase_ui, "Backups"))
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

fn summary<'a>(s: &'a State, path: &Path) -> Option<&'a Summary> {
    s.backups.known(path)?.summary.as_ref()
}

fn every(minutes: u64) -> String {
    match minutes {
        1 => "minute".to_owned(),
        60 => "hour".to_owned(),
        m if m % 60 == 0 => format!("{} hours", m / 60),
        m => format!("{m} minutes"),
    }
}

fn choose_interval(s: &mut State, target: &Path, minutes: u32) {
    // The default is left unsaid, unless the config file says a value to set again.
    let key = workspace_key(target);
    let stated = (s.ui.prefs.workspaces)
        .config_value(&key, "backupMinutes")
        .is_some();
    let minutes = Some(minutes).filter(|&m| m != 30 || stated);
    if change(s, |prefs| {
        prefs.edit_workspace(target, |w| w.backup_minutes = minutes);
    }) {
        super::chose_interval(s, target);
    }
}

fn interval(s: &State, path: &Path) -> Word {
    let chosen = super::minutes(s, path);
    // One the menu doesn't offer, as a config file may say, is still shown and marked.
    let odd = (!INTERVALS.iter().any(|&m| u64::from(m) == chosen))
        .then(|| u32::try_from(chosen).ok())
        .flatten();
    let choices = odd.into_iter().chain(INTERVALS).map(|minutes| {
        let target = path.to_path_buf();
        Choice::new(
            every(u64::from(minutes)),
            u64::from(minutes) == chosen,
            move |s: &mut State, _: &mut Tx| choose_interval(s, &target, minutes),
        )
    });
    word(s, path, "backupMinutes", HOW_OFTEN, every(chosen)).choices(choices)
}

/// A word for one of the folder's settings.
pub(super) fn word(
    s: &State,
    path: &Path,
    id: &'static str,
    name: &str,
    value: impl Into<String>,
) -> Word {
    let place = Place::Workspace(workspace_key(path), id);
    Word::new(id, name, value).help(crate::settings::word_help(s, &place))
}

/// The backups' sentence: how often, to where, as whom and whether Hibi has to be open.
fn says(s: &State, path: &Path, on: bool, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let pointed = ["backupMinutes", "backupsWhenClosed", "remote"]
        .iter()
        .any(|id| points_at(s, id));
    let sentence = Sentence::new("ws-backups-says", low);
    if !on && !pointed {
        return sentence
            .say("Saves this folder with Git")
            .build(s, theme, k, overlays);
    }
    let mut sentence = sentence
        .say(if on { "Every " } else { "When on, every " })
        .word(interval(s, path));
    let repository = match summary(s, path) {
        Some(Summary::Repository(overview)) => Some(overview),
        _ => None,
    };
    let remote = repository.and_then(|overview| {
        let upstream = overview.upstream.as_ref()?;
        let to = overview.link.to.as_ref();
        Some((to.map_or(upstream, |(name, _)| name).clone(), to.is_some()))
    });
    if let Some((name, looked)) = &remote {
        let target = path.to_path_buf();
        let looked = *looked;
        sentence = sentence.say(" to ").word(
            Word::new("remote", "Remote", name.clone())
                .as_written()
                .does(move |s: &mut State, tx: &mut Tx| {
                    if looked {
                        super::connect::show(s, target.clone(), tx);
                    } else {
                        super::connect::open(s, target.clone(), tx);
                    }
                }),
        );
    }
    let committer = s.ui.prefs.committer.as_deref().and_then(Committer::parse);
    if let Some(committer) = committer {
        sentence = sentence.say(" as ").word(
            Word::new("backups.committer", "Committed as", committer.name)
                .as_written()
                .help(committer.email)
                .does(crate::settings::ask_committer),
        );
    }
    sentence = sentence.say(if remote.is_some() { ", " } else { " " });
    sentence = sentence.word(super::closed::word(s, path));
    if repository.is_some() && remote.is_none() {
        let target = path.to_path_buf();
        sentence = sentence.say(", on this Mac only. ").word(
            Word::new("remote", "Remote", ui::case_names(low, "Connect…"))
                .as_written()
                .does(move |s: &mut State, tx: &mut Tx| {
                    super::connect::open(s, target.clone(), tx)
                }),
        );
    }
    sentence.build(s, theme, k, overlays)
}

/// The one thing wrong, if anything is. Everything else about a run is the panel's to say.
fn trouble(s: &State, path: &Path, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> Option<El> {
    let low = s.ui.prefs.lowercase_ui;
    let line = |level: Level| {
        Sentence::new("ws-backup-problem", low).tint(color(match level {
            Level::Danger => theme.status_danger,
            _ => theme.status_warning,
        }))
    };
    let sentence = match summary(s, path)? {
        Summary::GitMissing => line(Level::Danger).say("Git isn’t installed"),
        Summary::Unusable(_) => line(Level::Danger).say("Git can’t read this folder"),
        Summary::NotARepository => {
            let sentence = line(Level::Warn).say("Not a Git repository yet");
            if super::root(s).as_deref() == Some(path) {
                sentence.say(". ").word(
                    Word::new(
                        "repository",
                        "Repository",
                        ui::case_names(low, "Make it one"),
                    )
                    .as_written()
                    .does(super::create_repository),
                )
            } else {
                sentence
            }
        }
        Summary::Repository(overview) if overview.identity.is_none() => line(Level::Warn)
            .say("Backups need a name and email. ")
            .word(
                Word::new("identity", "Committed as", ui::case_names(low, "Set them…"))
                    .as_written()
                    .does(name_committer),
            ),
        Summary::Repository(overview) => {
            let known = s.backups.known(path)?;
            let wrong = known
                .problem
                .clone()
                .or_else(|| {
                    let status = known.status.as_ref()?;
                    words::left_wrong(status, Some(overview))
                })
                .filter(|wrong| wrong.level != Level::Muted);
            match (wrong, super::closed::trouble(s, path)) {
                (Some(wrong), _) => line(wrong.level).say(&wrong.text),
                (None, Some(closed)) => line(Level::Danger).say(&closed),
                (None, None) => return None,
            }
        }
    };
    Some(sentence.build(s, theme, k, overlays))
}

/// The Backups row: its switch, its sentence and what is wrong.
pub(crate) fn row(s: &State, path: &Path, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let on = super::enabled_for(s, path);
    let mut detail = col()
        .w_full()
        .gap(3.0)
        .child(says(s, path, on, theme, k, overlays));
    if on && let Some(trouble) = trouble(s, path, theme, k, overlays) {
        detail = detail.child(trouble);
    }
    let control = [
        ("backupsWhenClosed", "When Hibi is closed"),
        ("backupMinutes", HOW_OFTEN),
    ]
    .into_iter()
    .fold(switch(s, path, on, k), |control, (id, name)| {
        let place = Place::Workspace(workspace_key(path), id);
        crate::settings::beside_word(s, k, place, id, name, control)
    });
    let control = crate::settings::beside_word(
        s,
        k,
        Place::General("backups.committer"),
        "backups.committer",
        "Committed as",
        control,
    );
    if on && s.backups.fields.naming {
        identity(s, path, theme, k, overlays);
    }
    let target = path.to_path_buf();
    setting_with_detail(
        theme,
        "ws-setting-backups",
        &ui::case_names(low, "Backups"),
        Some(detail),
        control,
    )
    .on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
        menus::open(s, menus::Target::Backups(target.clone()), at);
    })
}

/// The dialog for a repository with no name and email of its own to commit with.
fn identity(s: &State, path: &Path, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    let low = s.ui.prefs.lowercase_ui;
    let field = |edit: &TextEdit, label: &str, key: &str, lens: fn(&mut State) -> &mut TextEdit| {
        TextInput::new(edit)
            .label(ui::case_names(low, label))
            .placeholder(ui::case_names(low, label))
            .width(None)
            .on_edit(lens)
            .build(k)
            .key(key.to_owned())
    };
    let target = path.to_path_buf();
    let close = |s: &mut State, _: &mut Tx| s.backups.fields.naming = false;
    let save = Button::new(ui::case_names(low, "Save"))
        .variant(ButtonVariant::Contrast)
        .on_press(move |s: &mut State, _: &mut Tx| {
            let identity = Identity {
                name: s.backups.fields.name.text.clone(),
                email: s.backups.fields.email.text.clone(),
            };
            s.backups.fields.naming = false;
            super::set_identity(s, target.clone(), identity);
        })
        .build(k)
        .key("ws-backup-identity-save");
    let content = col()
        .key("ws-backup-identity")
        .w_full()
        .px(metrics::SPACE_4)
        .pb(metrics::SPACE_4)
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
        ))
        .child(detail_text(
            theme,
            ui::case_names(low, "Written to this repository’s own Git settings."),
        ))
        .child(
            row_of_buttons()
                .child(
                    Button::new(ui::case_names(low, "Cancel"))
                        .on_press(close)
                        .build(k)
                        .key("ws-backup-identity-cancel"),
                )
                .child(save),
        );
    Dialog::new("identity-dialog", ui::case_names(low, "Commit backups as"))
        .open(true)
        .width(420.0)
        .fit()
        .close_button(true)
        .focus_return("identity")
        .on_close_tx(close)
        .child(content)
        .build(k, overlays);
}

fn row_of_buttons() -> El {
    rune::row()
        .w_full()
        .mt(metrics::SPACE_2)
        .gap(metrics::SPACE_2)
        .justify_end()
}
