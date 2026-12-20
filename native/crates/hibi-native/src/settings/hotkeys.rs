//! The Hotkeys page (`HotkeySettings.tsx`, `HotkeyRow.tsx`): every command, its shortcut, and a
//! recorder to change it.
//!
//! Choices are saved in preferences as overrides of the defaults in the `COMMANDS` table, under
//! Electron's command ids. Changing one rebuilds the keymap, which the window key handler, the
//! native menu and the command palette all read.

use std::rc::Rc;

use hibi_theme::{Colors, metrics, type_scale};
use rune::{El, Icon, Shortcut, ShortcutError, TextStyle, Tx, col, row, text};
use rune_kit::{
    Button, IconButton, Kit, ShortcutRecorder, ShortcutRecorderState, TextInput, glyphs,
    shortcut_error_message,
};

use super::{group, save};
use crate::commands::{self, Keymap};
use crate::session::State;
use crate::{SANS, color};

static RESET: Icon = Icon {
    name: "hibi-rotate-ccw",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/></g>"#,
};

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
    commands::rebind(&mut s.ui.prefs.hotkeys, command, shortcut);
    changed(s);
    Ok(())
}

/// After the saved shortcuts changed: rebuild the keymap, forget recorders that went stale and save.
fn changed(s: &mut State) {
    s.ui.hotkey_error = None;
    s.ui.rekey();
    let keymap = &s.ui.keymap;
    s.ui.recorders
        .retain(|&i, r| r.is_recording() || r.shortcut() == keymap.shortcut(i));
    save(s);
}

fn recording(s: &State) -> bool {
    s.ui.recorders.values().any(ShortcutRecorderState::is_recording)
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
            let owner = taken.map_or("another command", |i| {
                commands::info(&commands::all()[i]).label
            });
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
    s.ui.prefs.hotkeys.clear();
    s.ui.recorders.clear();
    changed(s);
}

fn icon_button(k: &Kit, icon: &'static Icon, key: String, label: String, disabled: bool) -> El {
    IconButton::new(icon)
        .label(label.clone())
        .disabled(disabled)
        .build(k)
        .key(key)
        .help(label)
}

pub fn page(s: &State, theme: &Colors, k: &Kit) -> El {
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
            .filter_map(|(i, c)| Some((s.ui.keymap.shortcut(i)?.clone(), commands::info(c).label)))
            .collect(),
    );

    let filter = TextInput::new(&s.ui.hotkey_filter)
        .label("Filter hotkeys")
        .placeholder("Filter commands…")
        .width(None)
        .on_edit(|s: &mut State| &mut s.ui.hotkey_filter)
        .build(k)
        .key("hotkey-filter")
        .grow(1.0);
    let all_default = (0..commands::all().len()).all(|i| s.ui.keymap.is_default(i));
    let reset_all = Button::new("Reset all")
        .disabled(capturing || all_default)
        .on_press(reset_all)
        .build(k)
        .key("hotkey-reset-all");

    let mut rows = Vec::new();
    for i in commands::listed() {
        let info = commands::info(&commands::all()[i]);
        let haystack = format!("{} {}", info.category, info.label).to_lowercase();
        if !haystack.contains(query) {
            continue;
        }
        let state = s.ui.recorders.get(&i).cloned().unwrap_or_else(|| {
            ShortcutRecorderState::new(s.ui.keymap.shortcut(i).cloned())
        });
        let owners = owners.clone();
        let recorder = ShortcutRecorder::new(
            format!("hotkey-{}", info.id),
            &state,
            move |s: &mut State| recorder(s, i),
        )
        .label(info.label)
        .width(260.0)
        .on_change(move |s: &mut State, shortcut, _: &mut Tx| apply(s, i, shortcut))
        .error_message(move |error, shortcut| match (error, shortcut) {
            (ShortcutError::Conflict, Some(shortcut)) => {
                let owner = owners.iter().find(|(s, _)| s == shortcut);
                format!("Already used by {}.", owner.map_or("another command", |o| o.1))
            }
            _ => commands::refusal_message(error)
                .map_or_else(|| shortcut_error_message(error, shortcut), str::to_owned),
        })
        .build(k);
        let copy = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(metrics::SPACE_1)
            .child(
                text(info.label)
                    .font(TextStyle::new(type_scale::UI, 400.0).family(SANS).lh(18.0))
                    .color(ink),
            )
            .child(
                text(info.category.to_lowercase())
                    .font(TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(16.0))
                    .color(muted),
            );
        let at_default = s.ui.keymap.is_default(i);
        let unassigned = s.ui.keymap.shortcut(i).is_none();
        rows.push(
            row()
                .key(format!("hotkey-row-{}", info.id))
                .w_full()
                .min_h(60.0)
                .py(10.0)
                .gap(metrics::SPACE_3)
                .center_y()
                .child(copy)
                .child(recorder)
                .child(
                    icon_button(
                        k,
                        &RESET,
                        format!("hotkey-reset-{}", info.id),
                        format!("Reset shortcut for {}", info.label),
                        capturing || at_default,
                    )
                    .on_press(move |s: &mut State, _: &mut Tx| reset(s, i)),
                )
                .child(
                    icon_button(
                        k,
                        &glyphs::CLOSE,
                        format!("hotkey-clear-{}", info.id),
                        format!("Clear shortcut for {}", info.label),
                        capturing || unassigned,
                    )
                    .on_press(move |s: &mut State, _: &mut Tx| clear(s, i)),
                ),
        );
    }

    let mut page = col()
        .key("hotkeys")
        .w_full()
        .gap(metrics::SPACE_3)
        .child(
            text("Select a shortcut and press the keys you want to use. Changes apply on this device.")
                .font(small)
                .color(muted)
                .wrap(),
        )
        .child(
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
            text("No matching commands")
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
    page.child(
        text("Standard editing and window shortcuts cannot be changed.")
            .font(small)
            .color(muted)
            .mt(metrics::SPACE_3),
    )
}
