//! Putting back one change of the diff in the preview, as one edit that leaves the panel open.

use std::sync::Arc;
use std::time::Duration;

use rune::Tx;

use super::{PREVIEW, Panel, STALE, Target, local_moments, rebuild, refresh, relist};
use crate::history_timeline::Key;
use crate::{State, editing};

/// The text of the undo point or step `key` names, which its place alone may stop naming once
/// the tree is trimmed.
fn named(panel: &Panel, key: Key<Target>) -> Option<(u64, Arc<str>)> {
    let Key::Moment(id @ Target::Point(_)) = key else {
        return None;
    };
    let moment = panel.timeline.moment(id)?;
    Some((moment.time, moment.text.clone()?))
}

/// Puts back change `at` of the line diff.
pub(super) fn apply(s: &mut State, at: usize, tx: &mut Tx) {
    put_back(s, at, false, tx);
}

/// Puts back change `at` of the formatted page.
pub(super) fn apply_page(s: &mut State, at: usize, tx: &mut Tx) {
    put_back(s, at, true, tx);
}

fn put_back(s: &mut State, at: usize, page: bool, tx: &mut Tx) {
    let now = s.history.now();
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    // A button that can't be used has been asked about, so it shows as off.
    let changes = if page {
        &mut panel.page
    } else {
        &mut panel.diff
    };
    let Some((block, (range, with))) = changes.point_at(at) else {
        return;
    };
    let index = panel.note;
    let note = &mut s.notes[index];
    // In the passage of a selection, offsets are from where it starts.
    let scope = panel.scope.as_ref().filter(|_| !panel.all_steps);
    let from = scope.map_or(0, |scope| scope.range().start);
    // Offsets read before an edit made from outside would change other text.
    if panel.revision != note.tree.revision || note.edit.text != *panel.now {
        panel.error = Some(STALE.into());
        return;
    }
    // The steps chosen, by their texts: their places may not survive the edit.
    let steps = [panel.selected, panel.second].map(|key| match key {
        Some(Key::Moment(Target::Step(step))) => note.tree.text_of(step).map(|t| t.to_string()),
        _ => None,
    });
    note.edit
        .undo_group(|edit| editing::replace(edit, range.start + from..range.end + from, &with));
    if let Some(scope) = panel.scope.as_mut().filter(|_| !panel.all_steps) {
        scope.edited(panel.now.clone(), &range, &with);
    }
    s.edited(index, tx);

    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let open = panel.diff.visible();
    let held = [panel.selected, panel.second, panel.pinned]
        .map(|key| key.and_then(|key| named(panel, key)));
    let note = &s.notes[index];
    panel.revision = note.tree.revision;
    panel.now = note.edit.text.as_str().into();
    (panel.points, panel.shown) = local_moments(&panel.versions, &note.tree, now);
    // The list is drawn from this at once: offsets from before the edit would be wrong.
    rebuild(panel, now, Duration::from_secs(10), None);
    // The person's row stays theirs from here on.
    panel.pinned = panel.pinned.or(panel.selected);
    let timeline = &panel.timeline;
    for (key, held) in [&mut panel.selected, &mut panel.second, &mut panel.pinned]
        .into_iter()
        .zip(held)
    {
        let Some((time, text)) = held else { continue };
        let is = |id| {
            timeline
                .moment(id)
                .is_some_and(|m| m.time == time && m.text.as_ref() == Some(&text))
        };
        if let Some(Key::Moment(id)) = *key
            && !is(id)
            && let Some(moment) = timeline
                .moments()
                .find(|m| matches!(m.id, Target::Point(_)) && is(m.id))
        {
            *key = Some(Key::Moment(moment.id));
        }
    }
    for (key, step) in [&mut panel.selected, &mut panel.second]
        .into_iter()
        .zip(steps)
    {
        if let Some(step) = step
            && let Some(Key::Moment(Target::Step(at))) = *key
            && note.tree.text_of(at).is_none_or(|t| *t != *step)
        {
            let found = (0..note.tree.steps.len())
                .find(|&i| note.tree.text_of(Some(i)).is_some_and(|t| *t == *step));
            *key = found.map(|i| Key::Moment(Target::Step(Some(i))));
        }
    }
    panel.pinned = panel.selected;
    relist(s);
    refresh(s, Some(tx));
    if let Some(panel) = &mut s.history.panel {
        panel.diff.keep_visible(open);
        // A button that went with its change takes the keyboard with it. The preview keeps
        // it, so that another Return doesn't restore the version.
        if !panel.diff.has(&block) && tx.focus_within(PREVIEW) {
            tx.focus(PREVIEW, false);
        }
    }
}
