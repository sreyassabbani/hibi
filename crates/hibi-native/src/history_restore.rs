//! The footer's Restore, or the undo tree's Jump here: what it would take the note to, and
//! doing it.

use rune::{El, Tx, row};
use rune_kit::{Button, ButtonVariant};

use super::{BUTTON_PADDING, DATED_WIDTH, Panel, STALE, Target, WAKE, selection};
use crate::history_timeline::{self as timeline, At};
use crate::undo_tree::Change;
use crate::{State, editing, ui};

/// What the action button would take the note to.
pub(super) fn destination(panel: &Panel) -> Option<Target> {
    let key = panel.selected?;
    if panel.all_steps {
        match key {
            timeline::Key::Moment(target) => Some(target),
            _ => None,
        }
    } else {
        panel.timeline.restore(key)
    }
}

/// Restore, naming the version it puts back, or the undo tree's Jump here. Its room is that of
/// the longest name in the list, so the controls before it stay put as the selection moves.
pub(super) fn button(s: &State, panel: &Panel, usable: bool, width: f32, k: &rune_kit::Kit) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    let button = |label: String| {
        Button::new(label)
            .variant(ButtonVariant::Submit)
            .control_size(rune_kit::ControlSize::Regular)
            .disabled(!usable)
            .on_press(act)
            .build(k)
    };
    if panel.all_steps {
        return button(ui::case(lower, "Jump here").into()).key("history-jump");
    }
    let part = panel.scope.is_some();
    let named = |date: &str| {
        let words = match part {
            true => format!("Restore passage · {date}"),
            false => format!("Restore {date}"),
        };
        ui::case(lower, &words)
    };
    let full_name = |date: &str| match part {
        true => ui::case(lower, &format!("Restore passage from {date}")),
        false => named(date),
    };
    let dates = panel
        .selected
        .and_then(|key| panel.timeline.restore_dates(key));
    // A passage's button keeps the date however narrow: the caption gives up its room.
    let dated = part || width >= DATED_WIDTH;
    let label = match &dates {
        Some((date, _)) if usable && dated => named(date),
        _ if part => ui::case(lower, "Restore passage").into(),
        _ => ui::case(lower, "Restore").into(),
    };
    let mut restore = button(label).key("history-restore");
    if let Some((_, full)) = &dates {
        restore = restore.label(full_name(full));
        if part {
            restore = restore.help(full_name(full));
        }
    }
    if !dated {
        return restore;
    }
    let room = panel
        .timeline
        .restore_date_shapes()
        .map(|date| rune::text::measure(&named(&date), &[], crate::UI, None).0)
        .fold(0.0, f32::max);
    row()
        .key("history-restore-room")
        .min_w((room + BUTTON_PADDING).ceil())
        .justify_end()
        .shrink_by(0.0)
        .child(restore)
}

pub(super) fn usable(s: &State, panel: &Panel) -> bool {
    // A comparison is on screen, not one version to bring back.
    if panel.second.is_some() || panel.compared {
        return false;
    }
    match destination(panel) {
        None => false,
        Some(Target::Step(step)) => step != s.notes[panel.note].tree.current,
        // Unread and unreadable texts have nothing to put back.
        Some(id) => panel
            .timeline
            .text(At::Moment(id))
            .is_some_and(|text| Some(text) != panel.timeline.text(At::Now)),
    }
}

/// Takes the note, or the passage History is narrowed to, back to the chosen entry.
pub(super) fn act(s: &mut State, tx: &mut Tx) {
    let Some(panel) = &s.history.panel else {
        return;
    };
    if !usable(s, panel) {
        return;
    }
    let Some(target) = destination(panel) else {
        return;
    };
    let index = panel.note;
    let note = &mut s.notes[index];
    // Offsets and steps read before an edit made since would change other text.
    let stale = panel.revision != note.tree.revision;
    let part = panel.scope.as_ref().filter(|_| !panel.all_steps);
    let done = !stale
        && match target {
            _ if part.is_some() => {
                let range = part.map(selection::Scope::range).unwrap_or_default();
                let Some(older) = panel.timeline.text(At::Moment(target)) else {
                    return;
                };
                let read = note.edit.text == *panel.now;
                if read {
                    selection::restore(note, range, older);
                }
                read
            }
            Target::Step(step) => note.tree.go(&mut note.edit, step),
            Target::Point(step) => {
                let mut hunks = note.tree.hunks(note.tree.current, step);
                hunks.retain(|h| note.edit.text.get(h.from..h.to) != Some(&h.insert));
                // Later changes first, so earlier offsets stay as they are.
                note.edit.undo_group(|edit| {
                    for h in hunks.iter().rev() {
                        editing::replace(edit, h.from..h.to, &h.insert);
                    }
                });
                true
            }
            Target::Version(_) | Target::Git(_) => {
                let Some(source) = panel.timeline.text(At::Moment(target)) else {
                    return;
                };
                if let Some(c) = Change::between(&note.edit.text, source) {
                    editing::replace(&mut note.edit, c.at..c.at + c.removed.len(), &c.inserted);
                }
                true
            }
        };
    if !done {
        if let Some(panel) = &mut s.history.panel {
            panel.error = Some(STALE.into());
        }
        return;
    }
    s.history.panel = None;
    tx.cancel_wake(WAKE);
    s.edited(index, tx);
    s.focus_active(tx);
}
