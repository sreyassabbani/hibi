//! Comparing any two rows of the timeline: `selected` is where it started, `second` the far end,
//! which Shift-click places and Shift with an arrow moves.

use rune::Tx;

use super::{Panel, Target, pick, preview::refresh};
use crate::State;
use crate::history_list::{self as list, LIST};
use crate::history_timeline::Key;

/// The row that stands for `key` in the list as it is now: itself, the day row hiding it, or in
/// a filtered list the moment it restores. `None` when the list has none of these.
pub(super) fn resolve(panel: &Panel, key: Key<Target>) -> Option<Key<Target>> {
    let listed = |key| panel.items.iter().any(|item| item.key == key);
    if listed(key) {
        return Some(key);
    }
    let found = if panel.all_steps {
        None
    } else if panel.query.text.trim().is_empty() {
        // A rebuild can give a day another name, or merge the moment into another.
        let at = panel.timeline.find(&panel.rows, key);
        at.map(|at| panel.rows[at].key)
    } else {
        // The filtered list has no day rows.
        panel.timeline.restore(key).map(Key::Moment)
    };
    found.filter(|&key| listed(key))
}

/// Moves whichever end is inside `day`, which is closing, to the day row.
pub(super) fn close_day(panel: &mut Panel, day: Key<Target>) {
    let inside = |key: Option<Key<Target>>| key.and_then(|key| panel.timeline.parent(key));
    if inside(panel.selected) == Some(day) {
        panel.selected = Some(day);
        panel.pinned = Some(day);
    }
    if inside(panel.second) == Some(day) {
        panel.second = Some(day);
    }
    if panel.second == panel.selected {
        panel.second = None;
    }
}

/// Makes `key` the far end of a comparison, as Shift-click does.
pub(crate) fn pick_second(s: &mut State, key: Key<Target>, tx: Option<&mut Tx>) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    if panel.selected.is_none() {
        return pick(s, key, tx);
    }
    if !panel.items.iter().any(|item| item.key == key) {
        return;
    }
    panel.second = Some(key).filter(|&key| panel.selected != Some(key));
    panel.pinned = panel.selected;
    panel.against_backup = false;
    let compared = panel.second.is_some();
    refresh(s, tx);
    if compared && !s.ui.prefs.history_compared {
        s.ui.prefs.history_compared = true;
        if let Err(err) = s.ui.prefs.save() {
            s.ui.error = Some(format!("Couldn’t save that. {err}"));
        }
    }
}

/// Moves the far end to row `at`, as Shift with an arrow does.
pub(super) fn extend(s: &mut State, at: usize, tx: &mut Tx) {
    let Some(key) = super::items(s).get(at).map(|item| item.key) else {
        return;
    };
    pick_second(s, key, Some(tx));
    if at == 0 {
        tx.scroll_to_instant(LIST, 0.0, 0.0);
    } else {
        tx.scroll_into_view_in(LIST, list::element_key(key));
    }
}

/// Ends a comparison, leaving its far end selected, as a plain arrow does.
pub(super) fn end(s: &mut State, tx: &mut Tx) {
    if let Some(key) = s.history.panel.as_ref().and_then(|panel| panel.second) {
        pick(s, key, Some(tx));
    }
}
