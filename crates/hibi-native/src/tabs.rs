//! Acting on several tabs at once: Shift- and Cmd-clicks, closing and moving a group, and
//! reopening what was closed. Also the same clicks on the session notes in the sidebar.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use rune::{Mods, Tx};
use rune_kit::shell::TabReorder;

use crate::picked::Picked;
use crate::session::{Origin, State, Tab};

/// How many closes can be taken back.
const CLOSED_LIMIT: usize = 50;

#[derive(Default)]
pub struct Tabs {
    picked: Picked,
    /// The session notes selected in the sidebar.
    notes: Picked,
    /// Tabs closed together. The newest close is last.
    closed: Vec<Vec<Closed>>,
    /// Kept in front, showing as a letter, and spared by every close of more than itself.
    pinned: Vec<Tab>,
    /// Tabs by when they were last used, the latest last.
    used: Vec<Tab>,
}

#[derive(Clone, Copy)]
struct Closed {
    at: usize,
    tab: Tab,
    pinned: bool,
}

fn note_ids(s: &State) -> Vec<String> {
    (0..s.notes.len()).map(|i| format!("file-{i}")).collect()
}

impl State {
    fn tab_keys(&self) -> Vec<String> {
        self.tabs.iter().map(|tab| tab.key()).collect()
    }

    /// The file a tab shows. A new tab and a note never saved have none.
    pub fn tab_path(&self, tab: Tab) -> Option<PathBuf> {
        match tab {
            Tab::Note(i) => match &self.notes[i].origin {
                Origin::File(path) => Some(path.clone()),
                Origin::Sample | Origin::Draft => None,
            },
            Tab::Other(i) => Some(self.others[i].clone()),
            Tab::Blank(_) => None,
        }
    }

    pub fn is_pinned(&self, tab: Tab) -> bool {
        self.multi.pinned.contains(&tab)
    }

    /// `tabs` without the pinned ones.
    pub fn unpinned(&self, tabs: &[Tab]) -> Vec<Tab> {
        let tabs = tabs.iter().copied();
        tabs.filter(|&tab| !self.is_pinned(tab)).collect()
    }

    /// Pins or unpins `tabs`. A new tab has nothing to keep, so it stays as it is.
    pub fn set_pinned(&mut self, tabs: &[Tab], pinned: bool) {
        for &tab in tabs {
            if matches!(tab, Tab::Blank(_)) || self.is_pinned(tab) == pinned {
                continue;
            }
            if pinned {
                self.multi.pinned.push(tab);
            } else {
                self.multi.pinned.retain(|&other| other != tab);
                // It goes to the front of the others, beside where it was.
                if let Some(at) = self.tabs.iter().position(|&other| other == tab) {
                    self.tabs.remove(at);
                    let front = self.tabs.iter().filter(|&&t| self.is_pinned(t)).count();
                    self.tabs.insert(front, tab);
                }
            }
        }
        self.order_pinned();
    }

    /// Pins the selection, or the tab on screen, and unpins it if it all already is.
    pub fn toggle_pinned(&mut self, _: &mut Tx) {
        let mut tabs = self.picked_tabs();
        if tabs.is_empty() {
            tabs.extend(self.active);
        }
        let pinned = !tabs.iter().all(|&tab| self.is_pinned(tab));
        self.set_pinned(&tabs, pinned);
    }

    /// Keeps pinned tabs ahead of the rest.
    pub fn order_pinned(&mut self) {
        let pinned = &self.multi.pinned;
        self.tabs.sort_by_key(|tab| !pinned.contains(tab));
    }

    /// Notes that `tab` was just opened or shown.
    pub fn touch_tab(&mut self, tab: Tab) {
        self.multi.used.retain(|&other| other != tab);
        self.multi.used.push(tab);
    }

    /// Tabs in the order they were last used, the latest last.
    pub fn use_order(&self) -> &[Tab] {
        &self.multi.used
    }

    /// Puts an earlier run's use order back.
    pub fn restore_use_order(&mut self, order: &[Tab]) {
        for &tab in order {
            self.touch_tab(tab);
        }
    }

    /// Forgets that `tabs` were closed, so they aren't offered back.
    pub fn forget_closed_tabs(&mut self, tabs: &[Tab]) {
        for batch in &mut self.multi.closed {
            batch.retain(|closed| !tabs.contains(&closed.tab));
        }
        self.multi.closed.retain(|batch| !batch.is_empty());
    }

    /// How long ago each open tab was used, 0 being the latest. A tab never used has no rank.
    pub fn used_ranks(&self) -> HashMap<Tab, usize> {
        let open: HashSet<Tab> = self.tabs.iter().copied().collect();
        let latest_first = self.multi.used.iter().rev();
        latest_first
            .filter(|tab| open.contains(tab))
            .enumerate()
            .map(|(rank, &tab)| (tab, rank))
            .collect()
    }

    /// Closes the tabs used longest ago once there are more than the limit. Only saved files that
    /// nothing is holding on screen go, so nothing is lost and ⌘⇧T brings them back.
    pub fn trim_tabs(&mut self) {
        let limit = self.ui.prefs.editor.tab_limit as usize;
        let unpinned = self.unpinned(&self.tabs);
        if limit == 0 || unpinned.len() <= limit {
            return;
        }
        let split = self.panes.split.map(|split| split.tabs);
        let mut spare: Vec<Tab> = unpinned
            .iter()
            .copied()
            .filter(|&tab| {
                Some(tab) != self.active
                    && !split.is_some_and(|tabs| tabs.contains(&tab))
                    && !self.is_tab_picked(tab)
                    && self.tab_path(tab).is_some()
                    && !matches!(tab, Tab::Note(i) if self.notes[i].changed())
            })
            .collect();
        let ranks = self.used_ranks();
        let never = self.tabs.len();
        spare.sort_by_key(|tab| std::cmp::Reverse(ranks.get(tab).copied().unwrap_or(never)));
        spare.truncate(unpinned.len() - limit);
        self.take_tabs(&spare);
        self.settle_split();
    }

    /// Opens a workspace file in a tab without leaving the one on screen.
    pub fn open_behind(&mut self, rel: &str) {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            return;
        };
        let before = self.active;
        // A new tab on screen would be replaced by what opens.
        self.active = None;
        match self.open_file(&root.join(rel)) {
            Ok(()) => self.error = None,
            Err(err) => self.error = Some(format!("Couldn’t open {rel}. {err}")),
        }
        self.active = before;
        self.trim_tabs();
    }

    /// Removes `tabs` from the strip as one close. The caller decides what shows next.
    pub fn take_tabs(&mut self, tabs: &[Tab]) {
        let closed: Vec<Closed> = (self.tabs.iter().copied().enumerate())
            .filter(|(_, tab)| tabs.contains(tab))
            .map(|(at, tab)| Closed {
                at,
                tab,
                pinned: self.is_pinned(tab),
            })
            .collect();
        self.tabs.retain(|tab| !tabs.contains(tab));
        self.multi.pinned.retain(|tab| !tabs.contains(tab));
        self.remember_closed(closed);
    }

    /// How many closes Reopen Closed Tab holds.
    pub fn closes(&self) -> usize {
        self.multi.closed.len()
    }

    pub fn forget_closes_after(&mut self, count: usize) {
        self.multi.closed.truncate(count);
    }

    pub fn set_pins(&mut self, pinned: Vec<Tab>) {
        self.multi.pinned = pinned;
    }

    /// Takes the pins off tabs that leave some other way.
    pub fn forget_pins(&mut self, tabs: &[Tab]) {
        self.multi.pinned.retain(|tab| !tabs.contains(tab));
    }

    /// Whether `tab` is one of several selected.
    pub fn is_tab_picked(&self, tab: Tab) -> bool {
        self.multi.picked.contains(&tab.key())
    }

    /// The selected tabs in strip order. Empty without a selection.
    pub fn picked_tabs(&self) -> Vec<Tab> {
        let tabs = self.tabs.iter().copied();
        tabs.filter(|&tab| self.is_tab_picked(tab)).collect()
    }

    pub fn is_note_picked(&self, i: usize) -> bool {
        self.multi.notes.contains(&format!("file-{i}"))
    }

    pub fn picked_notes(&self) -> Vec<usize> {
        (0..self.notes.len())
            .filter(|&i| self.is_note_picked(i))
            .collect()
    }

    pub fn clear_picked(&mut self) {
        self.multi.picked.clear();
        self.multi.notes.clear();
    }

    /// Escape drops a selection before anything else uses it.
    pub fn escape_picked(&mut self) -> bool {
        let any = !self.multi.picked.is_empty() || !self.multi.notes.is_empty();
        self.clear_picked();
        any
    }

    /// A click on a tab: plain shows it, Cmd and Shift select.
    pub fn select_tab(&mut self, key: &str, tx: &mut Tx) {
        let ids = self.tab_keys();
        let Some(index) = ids.iter().position(|id| id == key) else {
            return;
        };
        let current = self.active.map(Tab::key);
        let mods = tx.mods();
        self.multi.notes.clear();
        // Cmd on the tab on screen takes it out of the selection and shows its neighbor.
        if mods == Mods::CMD && current.as_deref() == Some(key) {
            if self.multi.picked.contains(key)
                && let Some(next) = self.multi.picked.without(&ids, key)
                && let Some(at) = ids.iter().position(|id| id == next)
            {
                self.show_keeping_picked(self.tabs[at], tx);
            }
            return;
        }
        if self
            .multi
            .picked
            .click(&ids, index, current.as_deref(), mods)
        {
            self.active = Some(self.tabs[index]);
            self.focus_active(tx);
        } else if !self.ui.open {
            // The press took the keyboard to the tab. Typing still belongs to the note.
            self.focus_side(tx);
        }
    }

    fn show_keeping_picked(&mut self, tab: Tab, tx: &mut Tx) {
        let picked = std::mem::take(&mut self.multi.picked);
        self.active = Some(tab);
        self.focus_active(tx);
        self.multi.picked = picked;
    }

    /// Grows or shrinks the selection from the tab on screen, without a mouse.
    pub fn extend_tabs(&mut self, step: isize, _: &mut Tx) {
        let ids = self.tab_keys();
        let current = self.active.map(Tab::key);
        self.multi.picked.extend(&ids, current.as_deref(), step);
    }

    /// Closes `tabs` as one step, which Reopen Closed Tab takes back.
    pub fn close_tabs(&mut self, tabs: &[Tab], tx: &mut Tx) {
        let at = self
            .active
            .and_then(|active| self.tabs.iter().position(|&t| t == active));
        if !self.tabs.iter().any(|tab| tabs.contains(tab)) {
            return;
        }
        // The tab on screen gives way to the next one that stays, or the one before.
        let next = at.and_then(|at| {
            let stays = |tab: &&Tab| !tabs.contains(tab);
            let after = self.tabs[at..].iter().find(stays);
            after.or_else(|| self.tabs[..at].iter().rev().find(stays))
        });
        let next = next.copied();
        self.take_tabs(tabs);
        if self.active.is_some_and(|active| tabs.contains(&active)) {
            self.active = next;
        }
        self.focus_active(tx);
    }

    fn remember_closed(&mut self, mut closed: Vec<Closed>) {
        // There is nothing to bring back on a new tab.
        closed.retain(|closed| !matches!(closed.tab, Tab::Blank(_)));
        if closed.is_empty() {
            return;
        }
        self.multi.closed.push(closed);
        if self.multi.closed.len() > CLOSED_LIMIT {
            self.multi.closed.remove(0);
        }
    }

    pub fn forget_closed(&mut self) {
        self.multi.closed.clear();
    }

    pub fn can_reopen(&self) -> bool {
        self.multi
            .closed
            .iter()
            .flatten()
            .any(|closed| !self.tabs.contains(&closed.tab))
    }

    /// Puts the tabs of the last close back where they were.
    pub fn reopen_closed(&mut self, tx: &mut Tx) {
        while let Some(mut closed) = self.multi.closed.pop() {
            closed.retain(|closed| !self.tabs.contains(&closed.tab));
            let Some(first) = closed.first().map(|closed| closed.tab) else {
                continue;
            };
            for Closed { at, tab, pinned } in closed {
                self.tabs.insert(at.min(self.tabs.len()), tab);
                if pinned {
                    self.multi.pinned.push(tab);
                }
                self.touch_tab(tab);
            }
            self.order_pinned();
            self.active = Some(first);
            self.focus_active(tx);
            return;
        }
    }

    /// Shows two tabs side by side, the earlier one on the left.
    pub fn split_pair(&mut self, left: Tab, right: Tab, tx: &mut Tx) {
        self.active = Some(left);
        self.focus_active(tx);
        self.split_right(right, tx);
    }

    /// A tab dragged along the strip brings the rest of its selection with it.
    pub fn reorder(&mut self, change: TabReorder, tx: &mut Tx) {
        if self
            .tabs
            .get(change.from)
            .is_none_or(|t| t.key() != change.id)
            || change.to >= self.tabs.len()
        {
            return;
        }
        // In strip order, before the dragged one moves.
        let group = self.picked_tabs();
        let dragged = self.tabs.remove(change.from);
        self.tabs.insert(change.to, dragged);
        if !group.contains(&dragged) {
            let past = self.tabs[change.from];
            let swapped = change.from.abs_diff(change.to) == 1
                && (self.split_of(dragged)).is_some_and(|(split, _)| split.tabs.contains(&past));
            self.rejoin_splits(dragged, swapped, tx);
            return;
        }
        let before = self.tabs[..change.to]
            .iter()
            .filter(|tab| !group.contains(tab))
            .count();
        self.tabs.retain(|tab| !group.contains(tab));
        self.tabs.splice(before..before, group);
        self.order_pinned();
        self.rejoin_splits(dragged, false, tx);
    }

    /// A click on a session note: plain opens it, Cmd and Shift select.
    pub fn select_note(&mut self, i: usize, tx: &mut Tx) {
        let ids = note_ids(self);
        let current = self.active_note().map(|i| format!("file-{i}"));
        let mods = tx.mods();
        self.multi.picked.clear();
        if self.multi.notes.click(&ids, i, current.as_deref(), mods) {
            self.open_note(i);
            self.focus_active(tx);
        }
    }

    pub fn open_notes(&mut self, notes: &[usize], tx: &mut Tx) {
        for &i in notes {
            self.open_note(i);
        }
        self.focus_active(tx);
    }
}

/// A capture of four tabs, three selected, one of those with unsaved changes.
pub fn scene(s: &mut State) {
    s.samples();
    for (name, text) in [
        ("Garden plan.md", "# Garden plan\n"),
        ("Recipes.md", "# Recipes\n"),
    ] {
        s.add(name.into(), Origin::Sample, text.into());
    }
    s.notes[2]
        .edit
        .replace_text("# Garden plan\n\nBeans by the fence.\n");
    s.active = Some(Tab::Note(0));
    let ids = s.tab_keys();
    for i in [2, 3] {
        s.multi.picked.click(&ids, i, Some("note-0"), Mods::CMD);
    }
}
