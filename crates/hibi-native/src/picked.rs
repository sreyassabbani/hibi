//! Shift- and Cmd-click selection over a flat list, for lists that aren't a tree. The workspace
//! tree has the same clicks from Rune's `TreeState`. Rune's tables do them for rows with
//! `apply_row_click`, which this keeps the state for.
//!
//! The item in use (the tab or note on screen) always belongs to the selection, so a selection of
//! that one item is no selection at all.

use std::collections::HashSet;

use rune::Mods;
use rune_headless::table::apply_row_click;

#[derive(Default)]
pub struct Picked {
    selected: HashSet<String>,
    /// The far end of the last range, which the keyboard moves.
    cursor: Option<String>,
    /// Where a range starts.
    anchor: Option<String>,
}

impl Picked {
    /// Applies a click on `ids[index]` while `current` is in use. Returns whether it was a plain
    /// click, which drops the selection and leaves the caller to show the item.
    ///
    /// Cmd toggles one item, Shift selects from the last Cmd-clicked item (or `current`), and
    /// both add that range to what is selected. Toggling `current` itself out of a selection is
    /// up to the caller, which has to choose what to show instead: see [`Self::without`].
    pub fn click<T: AsRef<str>>(
        &mut self,
        ids: &[T],
        index: usize,
        current: Option<&str>,
        mods: Mods,
    ) -> bool {
        if !mods.cmd && !mods.shift {
            self.clear();
            return true;
        }
        if index >= ids.len() {
            return false;
        }
        if self.selected.is_empty()
            && let Some(current) = current
        {
            self.selected.insert(current.to_owned());
            self.anchor = Some(current.to_owned());
        }
        let added_to = if mods.cmd && mods.shift {
            self.selected.clone()
        } else {
            HashSet::new()
        };
        let toggled_out = mods.cmd
            && !mods.shift
            && current == Some(ids[index].as_ref())
            && self.contains(ids[index].as_ref());
        let anchor = self
            .anchor
            .as_deref()
            .and_then(|anchor| ids.iter().position(|id| id.as_ref() == anchor));
        apply_row_click(
            &mut self.selected,
            &mut self.cursor,
            &mut self.anchor,
            anchor,
            index,
            true,
            mods,
            |i| ids[i].as_ref().to_owned(),
        );
        self.selected.extend(added_to);
        if let Some(current) = current
            && !toggled_out
        {
            self.selected.insert(current.to_owned());
        }
        self.settle(current);
        false
    }

    fn settle(&mut self, current: Option<&str>) {
        if self.selected.len() == 1 && current.is_some_and(|current| self.contains(current)) {
            self.clear();
        }
    }

    /// Moves the far end of the range by `step` items, as Shift with an arrow does in a list.
    pub fn extend<T: AsRef<str>>(&mut self, ids: &[T], current: Option<&str>, step: isize) {
        let end = self.cursor.as_deref().or(current);
        let Some(end) = ids.iter().position(|id| Some(id.as_ref()) == end) else {
            return;
        };
        let next = end.saturating_add_signed(step).min(ids.len() - 1);
        self.click(ids, next, current, Mods::SHIFT);
    }

    pub fn contains(&self, id: &str) -> bool {
        self.selected.contains(id)
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    /// The selected ids in the order `ids` lists them.
    #[cfg(test)]
    pub fn of<'a, T: AsRef<str>>(&self, ids: &'a [T]) -> Vec<&'a T> {
        ids.iter().filter(|id| self.contains(id.as_ref())).collect()
    }

    /// Takes `id` out, and returns the selected item of `ids` nearest to it.
    pub fn without<'a, T: AsRef<str>>(&mut self, ids: &'a [T], id: &str) -> Option<&'a T> {
        let at = ids.iter().position(|other| other.as_ref() == id)?;
        let next = ids[at + 1..]
            .iter()
            .chain(ids[..at].iter().rev())
            .find(|other| self.contains(other.as_ref()))?;
        self.selected.remove(id);
        self.settle(Some(next.as_ref()));
        Some(next)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: [&str; 5] = ["a", "b", "c", "d", "e"];

    fn picked(p: &Picked) -> Vec<&str> {
        p.of(&IDS).into_iter().copied().collect()
    }

    #[test]
    fn ranges_toggles_and_their_union() {
        let mut p = Picked::default();
        assert!(!p.click(&IDS, 2, Some("a"), Mods::SHIFT));
        assert_eq!(picked(&p), ["a", "b", "c"]);
        // A second range runs from the same anchor.
        p.click(&IDS, 1, Some("a"), Mods::SHIFT);
        assert_eq!(picked(&p), ["a", "b"]);
        p.click(&IDS, 3, Some("a"), Mods::CMD);
        assert_eq!(picked(&p), ["a", "b", "d"]);
        // Cmd+Shift adds the range from the last toggle.
        p.click(&IDS, 4, Some("a"), Mods::CMD | Mods::SHIFT);
        assert_eq!(picked(&p), ["a", "b", "d", "e"]);
        p.click(&IDS, 1, Some("a"), Mods::CMD);
        assert_eq!(picked(&p), ["a", "d", "e"]);
        assert!(p.click(&IDS, 1, Some("a"), Mods::NONE));
        assert!(p.is_empty());
    }

    #[test]
    fn the_item_in_use_alone_is_no_selection() {
        let mut p = Picked::default();
        p.click(&IDS, 0, Some("a"), Mods::CMD);
        assert!(p.is_empty());
        p.click(&IDS, 2, Some("a"), Mods::CMD);
        p.click(&IDS, 2, Some("a"), Mods::CMD);
        assert!(p.is_empty());
        p.extend(&IDS, Some("b"), 1);
        p.extend(&IDS, Some("b"), 1);
        assert_eq!(picked(&p), ["b", "c", "d"]);
        p.extend(&IDS, Some("b"), -1);
        p.extend(&IDS, Some("b"), -1);
        assert!(p.is_empty());
    }

    #[test]
    fn taking_the_item_in_use_out_names_its_neighbor() {
        let mut p = Picked::default();
        p.click(&IDS, 3, Some("b"), Mods::CMD);
        p.click(&IDS, 1, Some("b"), Mods::CMD);
        assert_eq!(p.without(&IDS, "b"), Some(&"d"));
        assert!(p.is_empty(), "only the new item in use was left");
    }
}
