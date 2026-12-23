//! Acting on several tabs at once: Shift- and Cmd-clicks, closing and moving a group, and
//! reopening what was closed. Also the same clicks on the session notes in the sidebar.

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
    /// Tabs closed together, with where each was. The newest close is last.
    closed: Vec<Vec<(usize, Tab)>>,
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
        let closed: Vec<(usize, Tab)> = (self.tabs.iter().copied().enumerate())
            .filter(|(_, tab)| tabs.contains(tab))
            .collect();
        if closed.is_empty() {
            return;
        }
        // The tab on screen gives way to the next one that stays, or the one before.
        let next = at.and_then(|at| {
            let stays = |tab: &&Tab| !tabs.contains(tab);
            let after = self.tabs[at..].iter().find(stays);
            after.or_else(|| self.tabs[..at].iter().rev().find(stays))
        });
        let next = next.copied();
        self.tabs.retain(|tab| !tabs.contains(tab));
        if self.active.is_some_and(|active| tabs.contains(&active)) {
            self.active = next;
        }
        self.remember_closed(closed);
        self.focus_active(tx);
    }

    fn remember_closed(&mut self, mut closed: Vec<(usize, Tab)>) {
        // There is nothing to bring back on a new tab.
        closed.retain(|(_, tab)| !matches!(tab, Tab::Blank(_)));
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
            .any(|(_, tab)| !self.tabs.contains(tab))
    }

    /// Puts the tabs of the last close back where they were.
    pub fn reopen_closed(&mut self, tx: &mut Tx) {
        while let Some(mut closed) = self.multi.closed.pop() {
            closed.retain(|(_, tab)| !self.tabs.contains(tab));
            let Some(&(_, first)) = closed.first() else {
                continue;
            };
            for (at, tab) in closed {
                self.tabs.insert(at.min(self.tabs.len()), tab);
            }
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
    pub fn reorder(&mut self, change: TabReorder, _: &mut Tx) {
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
            return;
        }
        let before = self.tabs[..change.to]
            .iter()
            .filter(|tab| !group.contains(tab))
            .count();
        self.tabs.retain(|tab| !group.contains(tab));
        self.tabs.splice(before..before, group);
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
