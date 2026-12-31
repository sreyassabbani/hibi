//! The recovery copy rows of the Editor page (`RecoverySettings.tsx`).

use hibi_theme::{Colors, metrics};
use hibi_workspace::settings::Place;
use rune::{El, Tx, row};
use rune_kit::{Button, Dialog, Kit, Select, SelectAppearance, SelectOption, Switch};

use super::nest::{child, nested};
use super::{change, setting};
use crate::recovery::{DAYS, MEGABYTES, Settings};
use crate::session::State;

fn apply(s: &mut State, next: Settings, tx: &mut Tx) {
    if change(s, |prefs| prefs.recovery = next) {
        let now = s.history.now();
        s.recovery.apply(next, now);
        s.recovery.changed(tx);
    }
}

/// A choice that removes waiting copies asks first.
fn choose(s: &mut State, edit: impl FnOnce(&mut Settings), tx: &mut Tx) {
    let mut next = s.ui.prefs.recovery;
    edit(&mut next);
    if s.recovery.going_with(next, s.history.now()).is_empty() {
        apply(s, next, tx);
    } else {
        s.recovery.confirm = Some(next);
    }
}

/// Keeping unsaved text, and under it how long and how much.
pub fn rows(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let settings = s.ui.prefs.recovery;
    let days = Select::options(
        "recovery-days",
        DAYS.map(|days| {
            let label = match days {
                0 => "Never".to_owned(),
                days => format!("{days} days"),
            };
            SelectOption::new(days.to_string(), label)
        }),
    )
    .label("Delete unclaimed copies after")
    .current(Some(&settings.days.to_string()))
    .appearance(SelectAppearance::Field)
    .width(160.0)
    .open_state(&s.recovery.days_select, |s: &mut State| {
        &mut s.recovery.days_select
    })
    .on_choose(|s: &mut State, id: &str, tx: &mut Tx| {
        if let Ok(days) = id.parse() {
            choose(s, |next| next.days = days, tx);
        }
    });
    let days = mark(s, k, "recovery.days", crate::ui::select(days, k, overlays));
    let megabytes = Select::options(
        "recovery-megabytes",
        MEGABYTES.map(|size| {
            let label = if size < 1024 {
                format!("{size} MB")
            } else {
                format!("{} GB", size / 1024)
            };
            SelectOption::new(size.to_string(), label)
        }),
    )
    .label("Recovery copies size limit")
    .current(Some(&settings.megabytes.to_string()))
    .appearance(SelectAppearance::Field)
    .width(160.0)
    .open_state(&s.recovery.size_select, |s: &mut State| {
        &mut s.recovery.size_select
    })
    .on_choose(|s: &mut State, id: &str, tx: &mut Tx| {
        if let Ok(size) = id.parse() {
            choose(s, |next| next.megabytes = size, tx);
        }
    });
    let megabytes = mark(
        s,
        k,
        "recovery.megabytes",
        crate::ui::select(megabytes, k, overlays),
    );
    let parent = setting(
        theme,
        "setting-keep-recovery",
        "Keep unsaved text for recovery",
        "If Hibi or your computer stops suddenly, you can get unsaved text back. Hibi keeps \
             it as plain text in its app data until you save or discard it, and backups of your \
             user folder can include it. Turning this off deletes these copies."
            .into(),
        mark(
            s,
            k,
            "recovery.keep",
            Switch::new(settings.keep)
                .label("Keep unsaved text for recovery")
                .hide_label()
                .on_toggle_tx(|s: &mut State, tx: &mut Tx| {
                    choose(s, |next| next.keep = !next.keep, tx);
                })
                .build(k)
                .key("keep-recovery"),
        ),
    );
    let children = vec![
        child(
            theme,
            "setting-recovery-days",
            "Delete unclaimed copies after",
            "Counted from the first time Hibi offers a copy.".into(),
            days,
        ),
        child(
            theme,
            "setting-recovery-megabytes",
            "Recovery copies size limit",
            "Past this, the oldest unclaimed copies go first. Copies of open notes stay, and a \
             note too large to fit gets no copy."
                .into(),
            megabytes,
        ),
        child(
            theme,
            "setting-recovery-open",
            "Open unsaved text at launch",
            "Opens recovered notes without asking. Autosave can save them if their files have \
             not changed."
                .into(),
            mark(
                s,
                k,
                "recovery.openAtLaunch",
                Switch::new(settings.open_at_launch)
                    .label("Open unsaved text at launch")
                    .hide_label()
                    .on_toggle_tx(|s: &mut State, tx: &mut Tx| {
                        choose(s, |next| next.open_at_launch = !next.open_at_launch, tx);
                    })
                    .build(k)
                    .key("recovery-open"),
            ),
        ),
    ];
    nested(
        theme,
        "group-recovery",
        "Keep unsaved text for recovery",
        parent,
        settings.keep,
        children,
    )
}

fn mark(s: &State, k: &Kit, key: &'static str, control: El) -> El {
    super::from_config::control(s, k, Place::General(key), control)
}

pub fn confirm(s: &State, k: &Kit, overlays: &mut Vec<El>) {
    let Some(next) = s.recovery.confirm else {
        return;
    };
    let going = s.recovery.going_with(next, s.history.now());
    let names: Vec<&str> = going
        .iter()
        .map(|&i| s.recovery.waiting[i].name.as_str())
        .collect();
    let title = if going.len() == 1 {
        "Delete a waiting recovery copy?".to_owned()
    } else {
        format!("Delete {} waiting recovery copies?", going.len())
    };
    let cancel = |s: &mut State, _: &mut Tx| s.recovery.confirm = None;
    let actions = row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new("Cancel")
                .on_press(cancel)
                .build(k)
                .key("cancel-delete-copies"),
        )
        .child(
            crate::ui::danger_button(k, "Delete")
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.recovery.confirm = None;
                    apply(s, next, tx);
                })
                .build(k)
                .key("confirm-delete-copies"),
        );
    Dialog::alert("delete-copies", title)
        .description(format!(
            "This removes unsaved text you can't get back: {}.",
            names.join(", ")
        ))
        .open(true)
        .width(400.0)
        .fit()
        .close_button(false)
        .on_close_tx(cancel)
        .child(actions)
        .build(k, overlays);
}
