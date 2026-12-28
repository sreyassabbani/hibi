//! Back and Forward remember departures. A tab switch records a stop automatically.
//! An explicit jump inside the same note records one just before moving the caret.

use rune::Tx;

use crate::panes::{Pane, Part};
use crate::session::{State, Tab};

#[derive(Clone, Copy, PartialEq)]
struct Place {
    anchor: usize,
    focus: usize,
    scroll: [f32; 2],
}

#[derive(Clone, Copy)]
struct Visit {
    tab: Tab,
    place: Option<Place>,
}

#[derive(Default)]
pub struct Navigation {
    stops: Vec<Visit>,
    here: usize,
}

impl Navigation {
    fn push(&mut self, tab: Tab) {
        self.stops.truncate(self.here + 1);
        // Keep only small snapshots of coordinates. Never retain text or a parked editor.
        if self.stops.len() >= 512 {
            self.stops.remove(0);
        }
        self.here = self.stops.len();
        self.stops.push(Visit { tab, place: None });
    }
}

impl State {
    /// Run an open in the background, without losing the current tab or Forward history.
    pub fn quietly(&mut self, tx: &mut Tx, open: impl FnOnce(&mut Self, &mut Tx)) {
        let active = self.active;
        let navigation = std::mem::take(&mut self.navigation);
        open(self, tx);
        self.active = active;
        self.navigation = navigation;
        self.focus_active(tx);
    }

    fn remember_place(&mut self) {
        if let Some(Visit {
            tab: Tab::Note(i),
            place,
        }) = self.navigation.stops.get_mut(self.navigation.here)
        {
            let note = &self.notes[*i];
            if let Some(edit) = note.edit.resident() {
                *place = Some(Place {
                    anchor: edit.anchor,
                    focus: edit.focus,
                    scroll: note.scroll,
                });
            }
        }
    }

    pub(crate) fn visit(&mut self) {
        let Some(tab) = self.active else { return };
        self.touch_tab(tab);
        if self
            .navigation
            .stops
            .get(self.navigation.here)
            .is_some_and(|v| v.tab == tab)
        {
            return;
        }
        self.remember_place();
        self.navigation.push(tab);
    }

    pub(crate) fn mark_location(&mut self) {
        let Some(tab) = self.active else { return };
        self.visit();
        self.remember_place();
        self.navigation.push(tab);
    }

    pub fn travel(&mut self, step: isize, tx: &mut Tx) {
        self.remember_place();
        let history = &self.navigation;
        let mut at = history.here;
        while let Some(next) = at.checked_add_signed(step) {
            let Some(&Visit { tab, place }) = history.stops.get(next) else {
                return;
            };
            at = next;
            if !self.tabs.contains(&tab)
                || (self.active == Some(tab) && place == history.stops[history.here].place)
            {
                continue;
            }
            self.navigation.here = at;
            self.active = Some(tab);
            if let (Tab::Note(i), Some(place)) = (tab, place) {
                let note = &mut self.notes[i];
                let text = &note.edit.text;
                let floor = |at: usize| text.floor_char_boundary(at.min(text.len()));
                let selection = (floor(place.anchor), floor(place.focus));
                note.edit.set_selection(selection.0, selection.1);
                note.scroll = place.scroll;
            }
            self.focus_active(tx);
            if let Some(place) = place {
                self.focus_side(tx);
                for part in [Part::Main, Part::Source] {
                    let pane = Pane {
                        side: self.side(),
                        part,
                    };
                    tx.scroll_to_instant(pane.scroller(), 0.0, place.scroll[part as usize]);
                }
            }
            return;
        }
    }
}
