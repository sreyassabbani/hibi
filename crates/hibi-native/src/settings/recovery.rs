//! The recovery copy rows of the Editor page (`RecoverySettings.tsx`).

use hibi_theme::{Colors, metrics};
use hibi_workspace::settings::Place;
use rune::{El, Tx, row};
use rune_kit::{Button, Dialog, Kit, Switch};

use super::points_at;
use super::sentence::{Choice, Sentence, Word};
use super::{change, setting_with_detail};
use crate::recovery::{DAYS, MEGABYTES, Settings};
use crate::session::State;
use crate::ui;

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

const DELETE_AFTER: &str = "Delete unclaimed copies after";
const SIZE_LIMIT: &str = "Recovery copies size limit";
const AT_LAUNCH: &str = "Open unsaved text at launch";
const LABEL: &str = "Recover unsaved text";

fn kept_for(days: u64) -> String {
    match days {
        0 => "until you discard it".to_owned(),
        days => format!("for {days} days"),
    }
}

fn size(megabytes: u64) -> String {
    if megabytes < 1024 {
        format!("{megabytes} MB")
    } else {
        format!("{} GB", megabytes / 1024)
    }
}

/// Keeping unsaved text, and in its sentence how long, how much and what happens at launch.
pub(super) fn setting_row(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let settings = s.ui.prefs.recovery;
    let low = s.ui.prefs.lowercase_ui;
    let [days, megabytes, at_launch] = [
        "recovery.days",
        "recovery.megabytes",
        "recovery.openAtLaunch",
    ];
    let word = |id: &'static str, name: &str, value: String| {
        let place = Place::General(id);
        Word::new(id, name, value).help(super::word_help(s, &place))
    };
    let pointed = [days, megabytes, at_launch]
        .iter()
        .any(|id| points_at(s, id));
    let says = Sentence::new("recovery-says", low);
    let says = if settings.keep || pointed {
        let days_word = word(days, DELETE_AFTER, kept_for(settings.days)).choices(DAYS.map(|n| {
            Choice::new(
                kept_for(n),
                n == settings.days,
                move |s: &mut State, tx: &mut Tx| choose(s, |next| next.days = n, tx),
            )
            .note(if n == DAYS[0] {
                "Counted from when Hibi first offers a copy"
            } else {
                ""
            })
        }));
        let size_word = word(megabytes, SIZE_LIMIT, size(settings.megabytes))
            .as_written()
            .choices(MEGABYTES.map(|n| {
                Choice::new(
                    size(n),
                    n == settings.megabytes,
                    move |s: &mut State, tx: &mut Tx| choose(s, |next| next.megabytes = n, tx),
                )
                .as_written()
                .note(if n == MEGABYTES[0] {
                    "Past it, the oldest unclaimed copies go first"
                } else {
                    ""
                })
            }));
        let opens = |on: bool| {
            if on {
                "opens it at launch"
            } else {
                "asks at launch"
            }
        };
        let launch_word = word(
            at_launch,
            AT_LAUNCH,
            opens(settings.open_at_launch).to_owned(),
        )
        .choices([true, false].map(|on| {
            Choice::new(
                opens(on),
                on == settings.open_at_launch,
                move |s: &mut State, tx: &mut Tx| choose(s, |next| next.open_at_launch = on, tx),
            )
            .note(if on {
                "Autosave can then save it, if its file hasn’t changed"
            } else {
                ""
            })
        }));
        says.say(if settings.keep {
            "Keeps it "
        } else {
            "When on, keeps it "
        })
        .word(days_word)
        .say(", up to ")
        .word(size_word)
        .say(", and ")
        .word(launch_word)
    } else {
        says.say("Nothing is kept if Hibi stops suddenly")
    };
    let says = says.build(s, theme, k, overlays);
    let keep = super::from_config::control(
        s,
        k,
        Place::General("recovery.keep"),
        Switch::new(settings.keep)
            .label(ui::case_names(low, LABEL))
            .hide_label()
            .on_toggle_tx(|s: &mut State, tx: &mut Tx| {
                choose(s, |next| next.keep = !next.keep, tx);
            })
            .build(k)
            .key("keep-recovery")
            .help(ui::case_names(
                low,
                "Unsaved text is kept as plain text in Hibi’s app data until you save or discard \
                 it, and backups of your user folder can include it.",
            )),
    );
    let control = [
        (at_launch, AT_LAUNCH),
        (megabytes, SIZE_LIMIT),
        (days, DELETE_AFTER),
    ]
    .into_iter()
    .fold(keep, |control, (id, name)| {
        super::from_config::beside_word(s, k, Place::General(id), id, name, control)
    });
    setting_with_detail(
        theme,
        "setting-keep-recovery",
        &ui::case_names(low, LABEL),
        Some(says),
        control,
    )
}

pub fn confirm(s: &State, k: &Kit, overlays: &mut Vec<El>) {
    let Some(next) = s.recovery.confirm else {
        return;
    };
    let low = s.ui.prefs.lowercase_ui;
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
            Button::new(ui::case_names(low, "Cancel"))
                .on_press(cancel)
                .build(k)
                .key("cancel-delete-copies"),
        )
        .child(
            ui::danger_button(k, &ui::case_names(low, "Delete"))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.recovery.confirm = None;
                    apply(s, next, tx);
                })
                .build(k)
                .key("confirm-delete-copies"),
        );
    Dialog::alert("delete-copies", ui::case_names(low, title))
        .description(format!(
            "{} {}.",
            ui::case_names(low, "This removes unsaved text you can't get back:"),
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
