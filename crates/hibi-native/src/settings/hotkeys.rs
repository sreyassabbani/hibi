//! The Hotkeys page (`HotkeySettings.tsx`, `HotkeyRow.tsx`): every command, its shortcut, and a
//! recorder to change it.
//!
//! Choices are saved in preferences as overrides of the defaults in the `COMMANDS` table, under
//! Electron's command ids. Changing one rebuilds the keymap, which the window key handler, the
//! native menu and the command palette all read.

use std::collections::BTreeMap;
use std::rc::Rc;

use hibi_theme::{Colors, metrics, type_scale};
use hibi_workspace::settings::Place;
use rune::{El, Icon, Shortcut, ShortcutError, TextStyle, Tx, col, row, text};
use rune_kit::{
    Button, ControlSize, Dialog, IconButton, IconButtonVariant, Kit, Link, ShortcutRecorder,
    ShortcutRecorderState, TextInput, shortcut_error_message,
};

use super::{change, detail_text, group, workspaces};
use crate::commands::{self, Keymap};
use crate::session::State;
use crate::workspace::folder_name;
use crate::{SANS, color, icons, ui};

/// Gives command `command` the shortcut `shortcut` (or none), if Electron's rules allow it, and
/// saves the choice. The native menu and every other reader follow on the next frame.
pub fn apply(
    s: &mut State,
    command: usize,
    shortcut: Option<&Shortcut>,
) -> Result<(), ShortcutError> {
    if let Some(shortcut) = shortcut {
        if let Some(error) = commands::refusal(command, shortcut) {
            return Err(error);
        }
        if s.ui.keymap.owner(shortcut, command).is_some() {
            return Err(ShortcutError::Conflict);
        }
    }
    let id = commands::all()[command].id;
    let stated = s.ui.prefs.config().hotkeys.get(id).cloned();
    rebind(s, |hotkeys| {
        commands::rebind(hotkeys, command, shortcut);
        // Landing on what the config file says, however it spells it, is going back to it.
        if let Some(stated) = stated
            && stated.parse::<Shortcut>().ok().as_ref() == shortcut
        {
            hotkeys.insert(id.into(), stated);
        }
    });
    Ok(())
}

/// Saves changed shortcuts. The keymap and the recorders follow.
fn rebind(s: &mut State, edit: impl FnOnce(&mut BTreeMap<String, String>)) {
    s.ui.hotkey_error = None;
    change(s, |prefs| edit(&mut prefs.hotkeys));
}

fn recording(s: &State) -> bool {
    s.ui.recorders
        .values()
        .any(ShortcutRecorderState::is_recording)
}

/// The command's recorder, made on first use from the shortcut it has now.
fn recorder(s: &mut State, command: usize) -> &mut ShortcutRecorderState {
    let current = s.ui.keymap.shortcut(command).cloned();
    s.ui.recorders
        .entry(command)
        .or_insert_with(|| ShortcutRecorderState::new(current))
}

fn reset(s: &mut State, command: usize) {
    let default = Keymap::default_shortcut(command);
    match apply(s, command, default.as_ref()) {
        Ok(()) => {
            s.ui.recorders.remove(&command);
        }
        Err(_) => {
            let taken = default.and_then(|d| s.ui.keymap.owner(&d, command));
            let owner = taken.map_or("another command", |i| commands::all()[i].name);
            s.ui.hotkey_error = Some(format!("Already used by {owner}."));
        }
    }
}

fn clear(s: &mut State, command: usize) {
    if apply(s, command, None).is_ok() {
        s.ui.recorders.remove(&command);
    }
}

fn reset_all(s: &mut State, _: &mut Tx) {
    s.ui.confirm_hotkey_reset = false;
    s.ui.recorders.clear();
    let stated = s.ui.prefs.config().hotkeys.clone();
    // Back to the defaults, and to what the config file says over them.
    rebind(s, |hotkeys| *hotkeys = stated);
}

fn confirm_reset(s: &State, k: &Kit, overlays: &mut Vec<El>) {
    let low = s.ui.prefs.lowercase_ui;
    let description = if s.ui.prefs.config().hotkeys.is_empty() {
        "Custom shortcuts will be replaced with the defaults."
    } else {
        "Custom shortcuts will be replaced with your config file’s and the defaults."
    };
    let cancel = |s: &mut State, _: &mut Tx| s.ui.confirm_hotkey_reset = false;
    let actions = row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new(ui::case_names(low, "Cancel"))
                .on_press(cancel)
                .build(k)
                .key("hotkey-keep"),
        )
        .child(
            ui::danger_button(k, &ui::case_names(low, "Reset all"))
                .on_press(reset_all)
                .build(k)
                .key("hotkey-confirm-reset"),
        );
    Dialog::alert("reset-hotkeys", ui::case_names(low, "Reset all shortcuts?"))
        .description(ui::case_names(low, description))
        .open(true)
        .width(400.0)
        .fit()
        .close_button(false)
        .on_close_tx(cancel)
        .child(actions)
        .build(k, overlays);
}

fn icon_button(
    k: &Kit,
    icon: &'static Icon,
    key: String,
    label: String,
    disabled: bool,
    variant: IconButtonVariant,
) -> El {
    let mut button = IconButton::new(icon)
        .variant(variant)
        .label(label.clone())
        .disabled(disabled);
    if variant == IconButtonVariant::GhostDanger {
        let ink = k.c.danger.fg;
        button = button.skin_with(move |skin| skin.icon(ink));
    }
    button.build(k).key(key).help(label)
}

/// Under a command that needs daily notes while the open workspace has none: where to turn them
/// on. The shortcut itself is the same in every workspace.
fn needs_daily_notes(s: &State, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        return detail_text(
            theme,
            ui::case_names(low, "Needs a workspace with daily notes."),
        );
    };
    Link::new(format!(
        "{} {}",
        ui::case_names(low, "Turn on daily notes in"),
        folder_name(&root)
    ))
    .control_size(ControlSize::Small)
    .truncate()
    .on_press(move |s: &mut State, tx: &mut Tx| workspaces::open_daily(s, root.clone(), tx))
    .build(k)
    .key("hotkey-turn-on-daily")
}

pub fn page(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    if s.ui.confirm_hotkey_reset {
        confirm_reset(s, k, overlays);
    }
    let ink = color(theme.ink);
    let muted = color(theme.muted);
    let small = TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8);
    let capturing = recording(s);
    let query = s.ui.hotkey_filter.text.to_lowercase();
    let query = query.trim();

    // What a refused shortcut collides with, named the way Electron names it.
    let owners: Rc<Vec<(Shortcut, &'static str)>> = Rc::new(
        commands::all()
            .iter()
            .enumerate()
            .filter_map(|(i, c)| Some((s.ui.keymap.shortcut(i)?.clone(), c.name)))
            .collect(),
    );

    let control_height = k.text_size(32.0);
    let filter = TextInput::new(&s.ui.hotkey_filter)
        .label(ui::case_names(low, "Filter hotkeys"))
        .placeholder(ui::case_names(low, "Filter commands…"))
        .width(None)
        .height(control_height)
        .on_edit(|s: &mut State| &mut s.ui.hotkey_filter)
        .build(k)
        .key("hotkey-filter")
        .grow(1.0);
    let untouched = Keymap::new(&s.ui.prefs.config().hotkeys);
    let all_default =
        (0..commands::all().len()).all(|i| s.ui.keymap.shortcut(i) == untouched.shortcut(i));
    let reset_all = ui::danger_button(k, &ui::case_names(low, "Reset all"))
        .disabled(capturing || all_default)
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.ui.confirm_hotkey_reset = true;
            tx.focus_when_shown("hotkey-keep", false);
        })
        .build(k)
        .h(control_height)
        .key("hotkey-reset-all");

    let daily_notes = crate::daily::enabled(s);
    let mut rows = Vec::new();
    for (i, info) in commands::all().iter().enumerate() {
        let haystack = format!("{} {}", info.category, info.name).to_lowercase();
        if !haystack.contains(query) {
            continue;
        }
        let state =
            s.ui.recorders
                .get(&i)
                .cloned()
                .unwrap_or_else(|| ShortcutRecorderState::new(s.ui.keymap.shortcut(i).cloned()));
        let owners = owners.clone();
        let available = info.available(daily_notes);
        let recorder = ShortcutRecorder::new(
            format!("hotkey-{}", info.id),
            &state,
            move |s: &mut State| recorder(s, i),
        )
        .label(ui::case_names(low, info.name))
        .width(260.0)
        .disabled(!available)
        .on_change(move |s: &mut State, shortcut, _: &mut Tx| apply(s, i, shortcut))
        .error_message(move |error, shortcut| match (error, shortcut) {
            (ShortcutError::Conflict, Some(shortcut)) => {
                let owner = owners.iter().find(|(s, _)| s == shortcut);
                ui::case_names(
                    low,
                    format!(
                        "Already used by {}.",
                        owner.map_or("another command", |o| o.1)
                    ),
                )
            }
            _ => commands::refusal_message(error).map_or_else(
                || ui::case_names(low, shortcut_error_message(error, shortcut)),
                |text| ui::case_names(low, text),
            ),
        })
        .build(k);
        let name = text(ui::case_names(low, info.name))
            .font(TextStyle::new(type_scale::UI, 400.0).family(SANS).lh(18.0))
            .color(if available { ink } else { muted.alpha(0.6) })
            .wrap();
        let copy = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(3.0)
            .child(name)
            .children((!available).then(|| needs_daily_notes(s, theme, k)));
        let at_default = s.ui.keymap.is_default(i);
        let unassigned = s.ui.keymap.shortcut(i).is_none();
        // Rune Kit draws a disabled recorder like any other.
        let recorder = if available {
            recorder
        } else {
            recorder.opacity(0.5)
        };
        let place = Place::Hotkey(info.id.into());
        let recorder = super::from_config::control(s, k, place, recorder);
        rows.push(
            row()
                .key(format!("hotkey-row-{}", info.id))
                .w_full()
                .min_h(48.0)
                .py(8.0)
                .gap(metrics::SPACE_3)
                .center_y()
                .child(copy)
                .child(recorder)
                .child(
                    icon_button(
                        k,
                        &icons::RESET,
                        format!("hotkey-reset-{}", info.id),
                        ui::case_names(low, format!("Reset shortcut for {}", info.name)),
                        capturing || at_default,
                        IconButtonVariant::GhostMuted,
                    )
                    .on_press(move |s: &mut State, _: &mut Tx| reset(s, i)),
                )
                .child(
                    icon_button(
                        k,
                        &icons::CLOSE,
                        format!("hotkey-clear-{}", info.id),
                        ui::case_names(low, format!("Clear shortcut for {}", info.name)),
                        capturing || unassigned,
                        IconButtonVariant::GhostDanger,
                    )
                    .on_press(move |s: &mut State, _: &mut Tx| clear(s, i)),
                ),
        );
    }

    let mut page = col().key("hotkeys").w_full().gap(metrics::SPACE_3).child(
        row()
            .key("hotkey-filter-bar")
            .w_full()
            .gap(metrics::SPACE_2)
            .center_y()
            .child(filter)
            .child(reset_all),
    );
    if rows.is_empty() {
        page = page.child(
            text(ui::case_names(low, "No matching commands"))
                .key("hotkey-empty")
                .font(small)
                .color(muted),
        );
    } else {
        page = page.child(group(theme, "hotkey-list", rows));
    }
    if let Some(error) = &s.ui.hotkey_error {
        page = page.child(
            text(error.clone())
                .key("hotkey-error")
                .font(small)
                .color(k.c.danger.fg)
                .wrap(),
        );
    }
    page
}
