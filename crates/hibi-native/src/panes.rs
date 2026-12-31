//! The editors a page shows. A note's Side-by-side view has two, its source and its formatted
//! text, over the same buffer. A split has two pages. Every editor and the column it scrolls in
//! keep fixed keys, so moving between them keeps their caret and scroll position.

use std::cell::Cell;
use std::time::Duration;

use hibi_theme::{Colors, metrics, motion};
use rune::{
    CaretStyle, Cx, El, Key, Live, PointerEvent, ScrollPos, ScrollSource, ScrollSpec, Spring,
    TextHighlight, TextStyle, Tx, WakeKey, col, el, row, text_input,
};
use rune_kit::Kit;

use crate::preview::{self, Preview};
use crate::session::{State, Tab};
use crate::{BODY, MONO, SANS, color, commands, editor_find, other_file, shell, ui, workspace};

/// How a note shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Normal,
    /// The source and the formatted text next to each other.
    Beside,
    Source,
}

impl View {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Beside, Self::Source];

    /// Electron's name for the view, kept in `settings.json` and used as its command's id.
    pub fn id(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Beside => "side-by-side",
            Self::Source => "markdown",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|view| view.id() == id)
    }
}

/// A page of a split. Without one, the only page is the left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Left,
    Right,
}

/// An editor of a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    /// The formatted text, or the page's only editor.
    #[default]
    Main,
    /// The source in Side-by-side view.
    Source,
}

impl Part {
    fn other(self) -> Self {
        match self {
            Self::Main => Self::Source,
            Self::Source => Self::Main,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pane {
    pub side: Side,
    pub part: Part,
}

impl Pane {
    /// The key of its text field.
    pub fn editor(self) -> &'static str {
        match (self.side, self.part) {
            (Side::Left, Part::Main) => "note-editor",
            (Side::Left, Part::Source) => "note-source",
            (Side::Right, Part::Main) => "note-editor-right",
            (Side::Right, Part::Source) => "note-source-right",
        }
    }

    fn title_key(self) -> &'static str {
        match (self.side, self.part) {
            (Side::Left, Part::Main) => "note-title",
            (Side::Left, Part::Source) => "note-title-source",
            (Side::Right, Part::Main) => "note-title-right",
            (Side::Right, Part::Source) => "note-title-source-right",
        }
    }

    /// The key of the column the field scrolls in.
    pub fn scroller(self) -> &'static str {
        match (self.side, self.part) {
            (Side::Left, Part::Main) => "document",
            (Side::Left, Part::Source) => "document-source",
            (Side::Right, Part::Main) => "document-right",
            (Side::Right, Part::Source) => "document-source-right",
        }
    }

    fn index(self) -> usize {
        self.side as usize * 2 + self.part as usize
    }

    fn other(self) -> Self {
        Self {
            part: self.part.other(),
            ..self
        }
    }
}

/// Two tabs shown at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Split {
    pub tabs: [Tab; 2],
    pub side: Side,
    /// Left-hand share in thousandths.
    pub ratio: u16,
}

/// Where a pane is drawn and scrolled to, which lining up its neighbor needs.
#[derive(Clone)]
struct Place {
    rect: Live<[f32; 4]>,
    scroll: Cell<ScrollPos>,
    /// The note the column was last set up for, whose place it records.
    shown: Cell<Option<usize>>,
}

const SPLIT_WAKE: WakeKey = WakeKey::new(0x4849_5350);

/// A split half collapsing smoothly after a split ends or one of its tabs closes.
pub struct ClosingSplit {
    /// The side collapsing away. Keeps its original pane key during the animation.
    side: Side,
    /// The side staying open. Keeps its original pane key during the animation.
    keep_side: Side,
    tab: Tab,
    view: View,
    part: Part,
    lead: Part,
    width: f32,
    /// Set once `pages()` has actually rendered the mount frame at `width`, so `poll()` never
    /// jumps straight to `0.0` before the initial `animated_width` binding exists.
    shown: Cell<bool>,
    collapsing: bool,
    until: Option<f64>,
}

struct SideRects([Live<[f32; 4]>; 2]);

impl Default for SideRects {
    fn default() -> Self {
        Self([Live::new([0.0; 4]), Live::new([0.0; 4])])
    }
}

#[derive(Default)]
pub struct Panes {
    pub split: Option<Split>,
    /// Split pairs whose tabs are currently inactive, preserved so switching away doesn't pin one
    /// pane or destroy the pair.
    parked: Vec<Split>,
    closing: Option<ClosingSplit>,
    pub(crate) resizing: bool,
    resize_hovered: bool,
    resize_focused: bool,
    /// Last drawn rect of each split side column, covering Normal, Source, and Side-by-side views.
    side_rects: SideRects,
    /// The view of each side.
    views: [View; 2],
    /// Which editor of each side was last used.
    parts: [Part; 2],
    /// Which pane of each side the other one follows: the last one scrolled or used.
    leads: [Part; 2],
    places: [Place; 4],
    pub drag: crate::split_drag::SplitDrag,
    /// Whether the window had the keyboard when it was last drawn.
    window_focused: Cell<bool>,
    motion: crate::view_motion::ViewMotion,
    /// Set for the frame after a view change, which leaves each column where it was scrolled.
    keeps_place: Cell<bool>,
    /// Set while going to a place in a note, so where it was left doesn't win over the caret.
    jumping: bool,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            rect: Live::new([0.0; 4]),
            scroll: Cell::default(),
            shown: Cell::default(),
        }
    }
}

impl Panes {
    /// Every pair of tabs shown side by side, on screen or not.
    pub fn splits(&self) -> impl Iterator<Item = Split> {
        self.split.iter().chain(&self.parked).copied()
    }

    pub fn views(&self) -> [View; 2] {
        self.views
    }

    /// Takes on saved views and pairs. `State::settle_split` shows the pair in use.
    pub fn restore(&mut self, views: [Option<View>; 2], splits: Vec<Split>) {
        for (kept, view) in self.views.iter_mut().zip(views) {
            *kept = view.unwrap_or(*kept);
        }
        for split in splits {
            let shared = |other: &Split| other.tabs.iter().any(|tab| split.tabs.contains(tab));
            if !self.splits().any(|other| shared(&other)) {
                self.parked.push(split);
            }
        }
    }
}

impl State {
    /// The side in use.
    pub fn side(&self) -> Side {
        if let Some(split) = self.panes.split {
            split.side
        } else if let Some(closing) = &self.panes.closing {
            closing.keep_side
        } else {
            Side::Left
        }
    }

    /// The view chosen for the side in use.
    pub fn view_mode(&self) -> View {
        self.panes.views[self.side() as usize]
    }

    /// The views that apply to a note. Files that are only text have just their source.
    pub fn has_views(&self, index: usize) -> bool {
        self.notes[index].is_formatted() || self.notes[index].engine().is_some()
    }

    fn view_of(&self, side: Side, index: usize) -> View {
        if self.has_views(index) {
            self.panes.views[side as usize]
        } else {
            View::Source
        }
    }

    /// The pane in use.
    pub fn pane(&self) -> Pane {
        let side = self.side();
        let beside = self
            .active_note()
            .filter(|&i| self.view_of(side, i) == View::Beside);
        let part = match beside {
            // A typeset document's pages can't be typed in.
            Some(i) if self.notes[i].engine().is_some() => Part::Source,
            Some(_) => self.panes.parts[side as usize],
            None => Part::Main,
        };
        Pane { side, part }
    }

    /// The key of the text field in use.
    pub fn editor(&self) -> &'static str {
        self.pane().editor()
    }

    /// Whether the pane in use shows note `index` as source.
    pub fn in_source(&self, index: usize) -> bool {
        let pane = self.pane();
        pane.part == Part::Source || self.view_of(pane.side, index) == View::Source
    }

    pub fn formatted_pane(&self, pane: Pane, index: usize) -> bool {
        !self.ui.open
            && pane.part == Part::Main
            && (pane.side == Side::Left || self.panes.split.is_some())
            && self.active_note_of(pane.side) == Some(index)
            && self.notes[index].is_formatted()
            && self.view_of(pane.side, index) != View::Source
    }

    /// Sets the view of every page, as the Default view setting does.
    pub fn set_views(&mut self, view: View) {
        self.panes.views = [view; 2];
    }

    pub(crate) fn set_side_view(&mut self, view: View) {
        self.panes.views[0] = view;
    }

    pub(crate) fn has_closing_split(&self) -> bool {
        self.panes.closing.is_some()
    }

    /// Shows the active note in `view`.
    pub fn show_view(&mut self, view: View, tx: &mut Tx) {
        if !self.active_note().is_some_and(|i| self.has_views(i)) {
            return;
        }
        let index = self.active_note().unwrap_or_default();
        let from = self.view_of(self.side(), index);
        self.panes.motion.change(self.side(), from, view);
        self.panes.keeps_place.set(true);
        let side = self.side() as usize;
        self.panes.views[side] = view;
        self.panes.parts[side] = Part::Main;
        self.panes.leads[side] = self.pane().part;
        editor_find::view_changed(self, tx);
    }

    /// Makes `pane` the one commands act on.
    pub fn activate(&mut self, pane: Pane, tx: &mut Tx) {
        let side = pane.side as usize;
        if self.pane() == pane {
            self.panes.leads[side] = pane.part;
            return;
        }
        self.panes.parts[side] = pane.part;
        self.panes.leads[side] = pane.part;
        if let Some(split) = &mut self.panes.split
            && split.side != pane.side
        {
            split.side = pane.side;
            self.active = Some(split.tabs[side]);
            self.side_changed(tx);
        }
    }

    /// Gives the keyboard to the editor of the side in use, without scrolling to its caret.
    pub(crate) fn focus_side(&mut self, tx: &mut Tx) {
        if self.active_note().is_some() {
            self.panes.keeps_place.set(true);
            tx.focus(self.editor(), false);
        }
    }

    pub fn focus_split_side(&mut self, side: Side, tx: &mut Tx) {
        if self.panes.split.is_none() {
            return;
        }
        let part = self.panes.parts[side as usize];
        self.activate(Pane { side, part }, tx);
        self.panes.keeps_place.set(true);
        tx.focus_when_shown(self.editor(), false);
    }

    /// The split pair (active or parked) that contains `tab`, if any.
    pub fn split_of(&self, tab: Tab) -> Option<(Split, bool)> {
        if let Some(split) = self.panes.split
            && split.tabs.contains(&tab)
        {
            return Some((split, true));
        }
        self.panes
            .parked
            .iter()
            .copied()
            .find(|split| split.tabs.contains(&tab))
            .map(|split| (split, false))
    }

    /// Moves `right` right next to `left` in the tab strip so a split pair is contiguous.
    fn place_together(&mut self, left: Tab, right: Tab) {
        if left == right {
            return;
        }
        self.follow_group(right, left);
        let Some(from) = self.tabs.iter().position(|&tab| tab == right) else {
            return;
        };
        let Some(after) = self.tabs.iter().position(|&tab| tab == left) else {
            return;
        };
        if from == after + 1 {
            return;
        }
        let tab = self.tabs.remove(from);
        let target = self
            .tabs
            .iter()
            .position(|&item| item == left)
            .map_or(self.tabs.len(), |i| i + 1);
        self.tabs.insert(target, tab);
        self.order_pinned();
    }

    /// Keeps splits paired with their own tabs instead of pinning a pane behind unrelated tabs.
    /// Switching to an unrelated tab parks the active split; switching back to either half of a
    /// parked split restores it. Closing either tab ends the split.
    pub fn settle_split(&mut self) {
        self.settle_groups();
        let view = self.view_mode();
        let tabs = &self.tabs;
        self.panes
            .parked
            .retain(|split| split.tabs.iter().all(|tab| tabs.contains(tab)));
        let Some(active) = self.active else {
            self.panes.resizing = false;
            self.panes.split = None;
            return;
        };
        if let Some(mut split) = self.panes.split {
            let open = split.tabs.iter().all(|tab| self.tabs.contains(tab));
            if !open {
                self.panes.resizing = false;
                self.panes.split = None;
                self.panes.views[0] = view;
                return;
            }
            if split.tabs[split.side as usize] == active {
                return;
            }
            if split.tabs[0] == active {
                split.side = Side::Left;
                self.panes.split = Some(split);
                return;
            }
            if split.tabs[1] == active {
                split.side = Side::Right;
                self.panes.split = Some(split);
                return;
            }
            // Active moved to an unrelated tab: park this split cleanly.
            self.panes.resizing = false;
            self.panes.parked.push(split);
            self.panes.split = None;
        }
        if let Some(pos) = self
            .panes
            .parked
            .iter()
            .position(|split| split.tabs.contains(&active))
        {
            let mut split = self.panes.parked.remove(pos);
            split.side = if split.tabs[0] == active {
                Side::Left
            } else {
                Side::Right
            };
            self.panes.split = Some(split);
        }
    }

    /// Runs `open`, which makes a tab active, and shows that tab on the right, beside `left`.
    fn open_beside(
        &mut self,
        left: Option<Tab>,
        open: impl FnOnce(&mut Self, &mut Tx),
        tx: &mut Tx,
    ) {
        let split = self.panes.split;
        let view = self.view_mode();
        self.error = None;
        open(self, tx);
        let (Some(left), Some(right)) = (left, self.active) else {
            return;
        };
        // There is nothing to show a file beside on a new tab, and nothing to show if it
        // couldn't be opened.
        if self.error.is_some() || !self.tabs.contains(&left) || matches!(left, Tab::Blank(_)) {
            return;
        }
        // A side that keeps its tab keeps its view. A new one takes the view in use.
        if split.is_none_or(|s| s.side == Side::Left || s.tabs[0] != left) {
            self.panes.views[0] = view;
        }
        if split.is_none_or(|s| s.side == Side::Right || s.tabs[1] != right) {
            self.panes.views[1] = view;
        }
        self.panes
            .parked
            .retain(|s| !s.tabs.contains(&left) && !s.tabs.contains(&right));
        self.place_together(left, right);
        self.panes.closing = None;
        self.panes.resizing = false;
        self.panes.split = Some(Split {
            tabs: [left, right],
            side: Side::Right,
            ratio: split.map_or(500, |s| s.ratio),
        });
        self.focus_active(tx);
    }

    /// Whether there is something on screen to show another file beside.
    pub fn can_split(&self) -> bool {
        self.panes.split.is_some() || matches!(self.active, Some(Tab::Note(_) | Tab::Other(_)))
    }

    /// Shows `tab` beside the tab in use, which takes the left side, as Split right and dropping
    /// a tab on the page do. The tab in use can show beside itself.
    pub fn split_right(&mut self, tab: Tab, tx: &mut Tx) {
        let left = self.active;
        self.open_beside(
            left,
            |s, tx| {
                s.open_tab(tab);
                s.focus_active(tx);
            },
            tx,
        );
    }

    /// The tab that stays on the left when something opens to the right.
    fn left_tab(&self) -> Option<Tab> {
        self.panes
            .split
            .map_or(self.active, |split| Some(split.tabs[0]))
    }

    /// Runs `open`, which makes a tab active, and shows that tab on the right, beside the left
    /// side as it is, as Open to the right does.
    pub fn open_right(&mut self, open: impl FnOnce(&mut Self, &mut Tx), tx: &mut Tx) {
        let left = self.left_tab();
        self.open_beside(left, open, tx);
    }

    pub fn open_tab_right(&mut self, tab: Tab, tx: &mut Tx) {
        self.open_right(
            |s, tx| {
                s.open_tab(tab);
                s.focus_active(tx);
            },
            tx,
        );
    }

    pub fn open_file_right(&mut self, path: &str, tx: &mut Tx) {
        self.open_right(|s, tx| s.open_workspace_file(path, tx), tx);
    }

    /// Records the collapsing side of a split so it animates out smoothly instead of cutting.
    /// Both sides keep their original `"left"`/`"right"` keys until the animation finishes.
    pub(crate) fn start_closing_split(&mut self, side: Side, tab: Tab, tx: &mut Tx) {
        if self.panes.motion.reduced.get() {
            return;
        }
        let width = self.panes.side_rects.0[side as usize].get()[2];
        let width = if width > 0.0 {
            width
        } else {
            self.panes.places[side as usize * 2].rect.get()[2]
        };
        if width <= 0.0 {
            return;
        }
        let keep_side = if side == Side::Left {
            Side::Right
        } else {
            Side::Left
        };
        self.panes.closing = Some(ClosingSplit {
            side,
            keep_side,
            tab,
            view: self.panes.views[side as usize],
            part: self.panes.parts[keep_side as usize],
            lead: self.panes.leads[keep_side as usize],
            width,
            shown: Cell::new(false),
            collapsing: false,
            until: None,
        });
        tx.animated();
        tx.wake_at_key(SPLIT_WAKE, 0.0);
    }

    /// Ends the split on screen and leaves the side in use, in its own view.
    pub fn close_split(&mut self, tx: &mut Tx) {
        self.panes.resizing = false;
        if let Some(split) = self.panes.split {
            let keep = split.side;
            let drop_side = if keep == Side::Left {
                Side::Right
            } else {
                Side::Left
            };
            let drop_tab = split.tabs[drop_side as usize];
            let view = self.panes.views[keep as usize];
            let part = self.panes.parts[keep as usize];
            let lead = self.panes.leads[keep as usize];
            self.start_closing_split(drop_side, drop_tab, tx);
            self.panes.split = None;
            if self.panes.closing.is_none() {
                self.panes.views[0] = view;
                self.panes.parts[0] = part;
                self.panes.leads[0] = lead;
            }
            self.focus_active(tx);
        }
    }

    /// Ends the split `tab` is half of, on screen or not.
    pub fn end_split(&mut self, tab: Tab, tx: &mut Tx) {
        match self.split_of(tab) {
            Some((_, true)) => self.close_split(tx),
            Some(_) => self.panes.parked.retain(|split| !split.tabs.contains(&tab)),
            None => {}
        }
    }

    /// The side the tab at `index` of the strip has in a split whose tabs stand together there,
    /// and whether that split is on screen.
    pub fn split_half(&self, index: usize) -> Option<(Side, bool)> {
        let tab = *self.tabs.get(index)?;
        let (split, shown) = self.split_of(tab)?;
        let [left, right] = split.tabs;
        if left == right {
            return None;
        }
        if tab == left {
            (self.tabs.get(index + 1) == Some(&right)).then_some((Side::Left, shown))
        } else {
            (index > 0 && self.tabs[index - 1] == left).then_some((Side::Right, shown))
        }
    }

    /// After the strip moved a tab, puts the halves of every split back together. The dragged one
    /// brings its other half, unless `swapped` says it only traded places with it: then the pages
    /// trade sides too.
    pub fn rejoin_splits(&mut self, dragged: Tab, swapped: bool, tx: &mut Tx) {
        if swapped && let Some((split, shown)) = self.split_of(dragged) {
            if shown {
                self.swap_sides(tx);
            } else if let Some(parked) =
                (self.panes.parked.iter_mut()).find(|parked| parked.tabs == split.tabs)
            {
                parked.tabs.swap(0, 1);
            }
        }
        let splits: Vec<Split> = self.panes.splits().collect();
        for Split {
            tabs: [left, right],
            ..
        } in splits
        {
            // Pinned tabs come first, so a pair with one pinned can't stand together.
            if left == right || self.is_pinned(left) != self.is_pinned(right) {
                continue;
            }
            if dragged == right {
                self.tabs.retain(|&tab| tab != left);
                if let Some(at) = self.tabs.iter().position(|&tab| tab == right) {
                    self.tabs.insert(at, left);
                }
                self.follow_group(left, right);
                self.settle_groups();
            } else {
                self.place_together(left, right);
            }
        }
    }

    fn swap_sides(&mut self, tx: &mut Tx) {
        let Some(split) = &mut self.panes.split else {
            return;
        };
        split.tabs.swap(0, 1);
        split.side = match split.side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
        self.panes.views.swap(0, 1);
        self.panes.parts.swap(0, 1);
        self.panes.leads.swap(0, 1);
        self.focus_side(tx);
    }

    fn scrolled(&mut self, pane: Pane, linked: bool, pos: ScrollPos, tx: &mut Tx) {
        let before = self.panes.places[pane.index()].scroll.replace(pos);
        if let Some(i) = self.panes.places[pane.index()].shown.get()
            && self.active_note_of(pane.side) == Some(i)
        {
            self.notes[i].scroll[pane.part as usize] = pos.offset[1];
        }
        let lead = &mut self.panes.leads[pane.side as usize];
        if matches!(
            pos.source,
            ScrollSource::Direct | ScrollSource::Momentum | ScrollSource::EdgeReturn
        ) {
            *lead = pane.part;
        }
        let lead = Pane {
            part: *lead,
            ..pane
        };
        tx.live_only();
        // The follower's own scrolling is this function's work, so only a change in its height
        // lines it up again: an image that arrived, or an edit.
        let moved = if pane == lead {
            before.offset != pos.offset || before.max != pos.max
        } else {
            before.max != pos.max
        };
        if linked && moved && self.ui.prefs.editor.sync_scroll {
            line_up(self, lead, tx);
        }
    }
}

/// Scrolls the neighbor of `lead` to show the same text at the same height.
///
/// The text compared moves from the top of the pane to its bottom as the note scrolls from start
/// to end, so both panes reach their ends together. Between two lines the position is
/// interpolated, so a picture that is one line of source scrolls by smoothly.
fn line_up(s: &State, lead: Pane, tx: &mut Tx) {
    let place = &s.panes.places[lead.index()];
    let ([x, y, w, h], at) = (place.rect.get(), place.scroll.get());
    let part = if at.max[1] > 0.0 {
        (at.offset[1] / at.max[1]).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let follower = lead.other();
    // Typeset pages have no text to compare.
    let pages = s
        .active_note_of(lead.side)
        .is_some_and(|i| s.notes[i].engine().is_some());
    if pages || part == 0.0 || part == 1.0 {
        let max = s.panes.places[follower.index()].scroll.get().max[1];
        tx.scroll_to_instant(follower.scroller(), 0.0, part * max);
        return;
    }
    let probe = y + part * h;
    tx.text_offset_at(
        lead.editor(),
        x + w / 2.0,
        probe,
        move |_: &mut State, at, tx| {
            let Some(at) = at else { return };
            tx.text_line(lead.editor(), at, move |_: &mut State, line, tx| {
                let Some(line) = line else { return };
                let next = line.next.unwrap_or(line.start);
                tx.text_line(lead.editor(), next, move |_: &mut State, below, tx| {
                    let top = line.rect[1];
                    // The last line has only its own height to go by.
                    let end = match below {
                        Some(below) if next != line.start => below.rect[1],
                        _ => top + line.rect[3],
                    };
                    let within = (probe - top) / (end - top).max(1.0);
                    follow(follower, probe, (line.start, next), within, tx);
                });
            });
        },
    );
}

/// Brings the point `within` of the way from line `from` to line `to` to window height `probe`.
/// Past the first or last line, in the space around the text, that is less than 0 or more than 1.
fn follow(pane: Pane, probe: f32, (from, to): (usize, usize), within: f32, tx: &mut Tx) {
    tx.text_line(pane.editor(), from, move |_: &mut State, first, tx| {
        let Some(first) = first else { return };
        tx.text_line(pane.editor(), to, move |s: &mut State, last, tx| {
            let top = first.rect[1];
            let end = match last {
                Some(last) if from != to => last.rect[1],
                _ => top + first.rect[3],
            };
            let scroll = s.panes.places[pane.index()].scroll.get();
            // Outside the window of a long note, gaps are added up away from their lines.
            let view = s.viewports.get(pane.index());
            let (top, end) = match pane.part {
                Part::Main => (top + view.shift(from), end + view.shift(to)),
                Part::Source => (top, end),
            };
            let to = scroll.offset[1] + top + (end - top) * within - probe;
            let to = to.clamp(0.0, scroll.max[1].max(0.0));
            if (to - scroll.offset[1]).abs() >= 0.5 {
                tx.scroll_to_instant(pane.scroller(), 0.0, to);
            }
        });
    });
}

/// Brings the caret's line into view in the neighbor of `pane`, level with it, after a click or
/// a keystroke. It stays put if the line already shows.
fn show_caret(s: &State, pane: Pane, tx: &mut Tx) {
    let Some(at) = s.active_note_of(pane.side).map(|i| s.notes[i].edit.focus) else {
        return;
    };
    let follower = pane.other();
    tx.text_line(pane.editor(), at, move |_: &mut State, own, tx| {
        let Some(own) = own else { return };
        tx.text_line(follower.editor(), at, move |s: &mut State, line, tx| {
            let Some(line) = line else { return };
            let place = &s.panes.places[follower.index()];
            let ([_, y, _, h], scroll) = (place.rect.get(), place.scroll.get());
            let middle = line.rect[1] + line.rect[3] / 2.0;
            if h > 0.0 && !(y..y + h).contains(&middle) {
                let to = scroll.offset[1] + line.rect[1] - own.rect[1];
                tx.scroll_to_instant(follower.scroller(), 0.0, to.clamp(0.0, scroll.max[1]));
            }
        });
    });
}

impl State {
    /// The columns are shared by every note they show, so one that now shows another note goes
    /// back to where that note was left.
    pub fn sync_scroll(&mut self, tx: &mut Tx) {
        for side in [Side::Left, Side::Right] {
            let shown = (side == Side::Left || self.panes.split.is_some())
                .then(|| self.active_note_of(side))
                .flatten();
            for part in [Part::Main, Part::Source] {
                let pane = Pane { side, part };
                let place = &self.panes.places[pane.index()];
                if place.shown.replace(shown) == shown {
                    continue;
                }
                let sent = shown.is_some_and(|i| std::mem::take(&mut self.notes[i].to_caret));
                if let Some(i) = shown.filter(|_| !sent && !self.panes.jumping) {
                    let at = self.notes[i].scroll[part as usize];
                    tx.scroll_to_instant(pane.scroller(), 0.0, at);
                }
            }
        }
    }

    /// When the same editor key keeps focus through a jump, Rune gets no new
    /// focus event to reveal the caret. A nested read waits for the next layout,
    /// so the line belongs to the new note even when we just switched tabs.
    pub(crate) fn reveal_destination(&self, at: usize, tx: &mut Tx) {
        let pane = self.pane();
        let tab = self.active;
        tx.read_layout(pane.scroller(), move |_: &mut State, _, tx| {
            tx.text_line(pane.editor(), at, move |s: &mut State, line, tx| {
                let Some(line) = line else { return };
                if s.active != tab
                    || s.pane() != pane
                    || s.active_note().is_none_or(|i| s.notes[i].edit.focus != at)
                {
                    return;
                }
                let place = &s.panes.places[pane.index()];
                let ([_, y, _, height], scroll) = (place.rect.get(), place.scroll.get());
                let shift = if pane.part == Part::Main {
                    s.viewports.get(pane.index()).shift(at)
                } else {
                    0.0
                };
                let top = line.rect[1] + shift - y;
                if top < 0.0 || top + line.rect[3] > height {
                    let to = scroll.offset[1] + top - height * 0.25;
                    tx.scroll_to_instant(
                        pane.scroller(),
                        0.0,
                        to.clamp(0.0, scroll.max[1].max(0.0)),
                    );
                }
            });
        });
    }

    /// Runs `open`, which goes on to put the caret somewhere in the note it shows.
    pub fn jump(&mut self, open: impl FnOnce(&mut State)) {
        self.panes.jumping = true;
        open(self);
        self.panes.jumping = false;
    }

    /// Whether the window had the keyboard when it was last drawn.
    pub fn window_in_front(&self) -> bool {
        self.panes.window_focused.get()
    }

    /// Where the pane in use was last drawn, in window points.
    pub fn view_rect(&self) -> [f32; 4] {
        self.panes.places[self.pane().index()].rect.get()
    }

    /// How far down the pane in use is scrolled.
    pub fn scrolled_to(&self) -> f32 {
        self.panes.places[self.pane().index()].scroll.get().offset[1]
    }

    fn tab_of(&self, side: Side) -> Option<Tab> {
        match self.panes.split {
            Some(split) => Some(split.tabs[side as usize]),
            None => self.active,
        }
    }

    fn active_note_of(&self, side: Side) -> Option<usize> {
        match self.tab_of(side) {
            Some(Tab::Note(i)) => Some(i),
            _ => None,
        }
    }
}

/// Advances a collapsing split animation and clears it once closed.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(closing) = &mut s.panes.closing else {
        return false;
    };
    if !closing.collapsing {
        // Wait until `pages()` has actually mounted the element at `closing.width`.
        if !closing.shown.get() {
            tx.wake_at_key(SPLIT_WAKE, now + 0.01);
            return false;
        }
        closing.collapsing = true;
        let until = now + motion::PANE_MS as f64 / 1000.0 + 0.08;
        closing.until = Some(until);
        tx.animated();
        tx.wake_at_key(SPLIT_WAKE, until);
        return true;
    }
    if closing.until.is_some_and(|until| now >= until) {
        let closing = s.panes.closing.take().unwrap();
        let keep = closing.keep_side as usize;
        if keep != 0 {
            s.panes.views[0] = s.panes.views[keep];
            s.panes.parts[0] = closing.part;
            s.panes.leads[0] = closing.lead;
            s.focus_active(tx);
        }
        return true;
    }
    if let Some(until) = closing.until {
        tx.wake_at_key(SPLIT_WAKE, until);
    }
    false
}

/// The page, or both pages of a split.
pub fn pages(s: &State, cx: &mut Cx<State>, theme: &Colors, kit: &Kit) -> El {
    s.panes.window_focused.set(cx.window_focused());
    s.panes.motion.reduced.set(cx.system_reduced_motion());
    // A restored column is where the note was left, even with the caret elsewhere.
    let keeps_place = s.panes.keeps_place.take() || s.open_tabs.as_left;
    s.typeset.begin();
    let mut images = s.images.begin();
    let mut shown = row().key("pages").w_full().grow(1.0).min_h(0.0);
    if s.panes.split.is_none()
        && let Some(closing) = &s.panes.closing
    {
        closing.shown.set(true);
        let keep = closing.keep_side;
        let drop = closing.side;
        let keep_key = if keep == Side::Left { "left" } else { "right" };
        let drop_key = if drop == Side::Left { "left" } else { "right" };
        let active_page = match s.tab_of(keep) {
            Some(Tab::Note(i)) => note(s, keep, i, keeps_place, &mut images, theme, kit),
            Some(Tab::Other(i)) => other_file::page(s, i, theme, kit),
            Some(Tab::Blank(_)) | None => shell::welcome(s, theme, kit),
        };
        let active_col = col()
            .key(keep_key)
            .motion(Spring::NONE)
            .drawn_rect_into(&s.panes.side_rects.0[keep as usize])
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .h_full()
            .child(active_page);
        let dead_inner = match closing.tab {
            Tab::Note(i) if i < s.notes.len() => {
                note_with_view(s, drop, i, closing.view, true, &mut images, theme, kit)
            }
            Tab::Other(i) if i < s.others.len() => other_file::page(s, i, theme, kit),
            _ => shell::welcome(s, theme, kit),
        };
        let dead_box = col()
            .key("closing-inner")
            .w(closing.width)
            .h_full()
            .child(dead_inner);
        let dead_wrap = el()
            .key(drop_key)
            .motion(Spring::NONE)
            .h_full()
            .clip_x()
            .inert();
        let dead_wrap = if closing.collapsing {
            dead_wrap.animated_width(0.0, ui::ease_out(motion::PANE_MS))
        } else {
            dead_wrap.animated_width(closing.width, rune::Anim::INSTANT)
        }
        .child(dead_box);
        let divider = line(theme).key("split-divider").motion(Spring::NONE);
        return match drop {
            Side::Left => shown.child(dead_wrap).child(divider).child(active_col),
            Side::Right => shown.child(active_col).child(divider).child(dead_wrap),
        };
    }
    let sides: &[Side] = match s.panes.split {
        // A narrow window has room for one side, as in Electron.
        Some(split) if cx.window_size().0 <= NARROW => match split.side {
            Side::Left => &[Side::Left],
            Side::Right => &[Side::Right],
        },
        Some(_) => &[Side::Left, Side::Right],
        None => &[Side::Left],
    };
    for &side in sides {
        let page = match s.tab_of(side) {
            Some(Tab::Note(i)) => note(s, side, i, keeps_place, &mut images, theme, kit),
            Some(Tab::Other(i)) => other_file::page(s, i, theme, kit),
            Some(Tab::Blank(_)) | None => shell::welcome(s, theme, kit),
        };
        let mut column = col()
            .key(if side == Side::Left { "left" } else { "right" })
            .motion(Spring::NONE)
            .drawn_rect_into(&s.panes.side_rects.0[side as usize])
            .grow(if sides.len() == 2 {
                let ratio = s.panes.split.unwrap().ratio as f32 / 1000.0;
                let width = cx.layout("pages").map_or(0.0, |[_, _, w, _]| w - 1.0);
                let ratio = if width > 0.0 {
                    let (min, max) = resize::bounds(width);
                    ratio.clamp(min, max)
                } else {
                    ratio
                };
                if side == Side::Left {
                    ratio
                } else {
                    1.0 - ratio
                }
            } else {
                1.0
            })
            .flex_basis(0.0)
            .min_w(0.0)
            .h_full();
        if s.panes.split.is_some() {
            if side == Side::Right && sides.len() > 1 {
                shown = shown.child(resize::handle(s, theme));
            }
            column = column.on_any_press(move |s: &mut State, _, point, tx: &mut Tx| {
                if inside(&point) && s.side() != side && !s.modal() {
                    let part = s.panes.parts[side as usize];
                    s.activate(Pane { side, part }, tx);
                    // A press on text gives it the keyboard itself. This one missed.
                    s.focus_side(tx);
                }
            });
        }
        shown = shown.child(column.child(page));
    }
    shown
}

/// The line between two panes.
fn line(theme: &Colors) -> El {
    el().w(1.0).h_full().child(
        el().key("pane-line")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(color(theme.border))
            .inert(),
    )
}

/// The window width at which a split shows only the side in use (`max-width: 700px`).
const NARROW: f32 = 700.0;

fn inside(point: &PointerEvent) -> bool {
    (0.0..=point.w).contains(&point.x) && (0.0..=point.h).contains(&point.y)
}

fn note(
    s: &State,
    side: Side,
    index: usize,
    keeps_place: bool,
    images: &mut preview::ImageView<'_>,
    theme: &Colors,
    kit: &Kit,
) -> El {
    let view = s.view_of(side, index);
    note_with_view(s, side, index, view, keeps_place, images, theme, kit)
}

#[allow(clippy::too_many_arguments)]
fn note_with_view(
    s: &State,
    side: Side,
    index: usize,
    view: View,
    keeps_place: bool,
    images: &mut preview::ImageView<'_>,
    theme: &Colors,
    kit: &Kit,
) -> El {
    let engine = s.notes[index].engine();
    let main = Pane {
        side,
        part: Part::Main,
    };
    let source = main.other();
    let formatted = |images: &mut preview::ImageView<'_>| {
        let content = if let Some(engine) = engine {
            col()
                .w_full()
                .px(s.ui.prefs.editor.padding as f32)
                .child(preview::typeset::pages(s, index, engine, theme))
        } else {
            editor(s, main, index, keeps_place, Some(images), theme, kit)
        };
        scroller(s, main, index, view == View::Beside, content, theme, kit)
    };
    let beside = (view == View::Beside).then(|| {
        scroller(
            s,
            source,
            index,
            true,
            editor(s, source, index, keeps_place, None, theme, kit),
            theme,
            kit,
        )
    });
    let divider = beside
        .is_some()
        .then(|| line(theme).key("divider").motion(Spring::NONE));
    let shown = match view {
        View::Source => scroller(
            s,
            main,
            index,
            false,
            editor(s, main, index, keeps_place, None, theme, kit),
            theme,
            kit,
        ),
        View::Normal | View::Beside => formatted(images),
    };
    // The same boxes hold the panes in every view, so a column keeps its scroll position and can
    // slide as it arrives.
    let body = row()
        .key("view")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(s.panes.motion.source_slot(side, beside))
        .children(divider)
        .child(s.panes.motion.pane(main, shown));
    col()
        .key("note")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .children(
            (s.side() == side)
                .then(|| editor_find::bar(s, index, kit))
                .flatten(),
        )
        .child(s.panes.motion.page(side, body))
}

/// A text field over the note: formatted if it can load `images`, or its source.
fn editor(
    s: &State,
    pane: Pane,
    index: usize,
    keeps_place: bool,
    images: Option<&mut preview::ImageView<'_>>,
    theme: &Colors,
    kit: &Kit,
) -> El {
    let note = &s.notes[index];
    let in_use = s.pane() == pane;
    let formatted = images.is_some();
    let preview = match images {
        // Syntax shows around the caret only where the caret is being used.
        Some(images) => {
            let window = s.viewports.window(s, pane.index(), index);
            Preview::within(s, index, in_use, window, images, theme)
        }
        None if note.engine().is_none() => {
            let window = s.viewports.window(s, pane.index(), index);
            Preview::source(s, index, window, theme)
        }
        None => Preview::default(),
    };
    let syntax_lang = (!formatted)
        .then(|| {
            note.engine()
                .and_then(preview::typeset::Engine::syntax_lang)
        })
        .flatten();
    let style = if syntax_lang.is_some() { MONO } else { BODY };
    let field = shared_field(&note.edit, style, in_use)
        .key(pane.editor())
        .label(if pane.part == Part::Source {
            "Source"
        } else {
            "Note"
        })
        .reveal_caret_on_focus(!keeps_place)
        .spellcheck(s.ui.prefs.editor.spell_check && formatted)
        .w_full()
        .color(color(theme.ink))
        .caret_color(color(theme.caret))
        .selection_color(color(theme.selection))
        .caret_style(if s.ui.prefs.editor.smooth_cursor {
            CaretStyle::new().pulse(Duration::from_millis(1200))
        } else {
            CaretStyle::new()
        })
        .return_inserts_newline(true)
        .on_edit(move |s: &mut State| &mut s.notes[index].edit)
        .on_input_change(move |s: &mut State, tx: &mut Tx| {
            s.edited(index, tx);
        })
        .on_input_selection(move |s: &mut State, tx: &mut Tx| {
            crate::suggest::changed(s);
            crate::editing::leave_quote_mark(s, pane, index);
            if s.view_of(pane.side, index) == View::Beside && s.notes[index].engine().is_none() {
                show_caret(s, pane, tx);
            }
        })
        .on_focus_change(move |s: &mut State, focused, tx: &mut Tx| {
            if focused {
                s.activate(pane, tx);
                // The field that lost the keyboard may have cleared this last.
                s.notes[index].edit.focused = true;
            } else {
                s.notes[index].frozen_reveal = None;
            }
        })
        .on_any_press(move |s: &mut State, button, point, tx: &mut Tx| {
            if inside(&point) && !s.modal() {
                s.block_drag.deselect();
                s.clear_picked();
                if formatted && button == rune::PointerButton::Primary {
                    let active = s.notes[index].active_lines();
                    s.notes[index].frozen_reveal.get_or_insert(active);
                }
                s.activate(pane, tx);
            }
            preview::press(pane.editor(), index, button, point, tx);
        })
        .on_pressing_change(move |s: &mut State, pressing, _| {
            if !pressing && s.notes[index].frozen_reveal.is_some() {
                s.notes[index].frozen_reveal = None;
            }
        });
    let field = crate::history::selection_menu(field);
    let mut field = if formatted {
        let view = Some((pane.index(), s.viewports.pane(pane.index())));
        preview.decorate_in(field, theme, view)
    } else if let Some(spans) =
        syntax_lang.and_then(|lang| preview::code::source_spans(lang, &note.edit.text, theme, kit))
    {
        field.color_spans_shared(spans)
    } else {
        preview.decorate_in(field, theme, None)
    };
    if note.engine().is_none() && preview::long(note.edit.text.len()) {
        // What shows decides how much of a long note is drawn in full.
        let column = s.panes.places[pane.index()].rect.clone();
        field = field.on_layout_tx(move |_: &mut State, rect, tx: &mut Tx| {
            preview::track(pane.editor(), pane.index(), rect, column.get(), tx);
        });
    }
    let field = if in_use {
        crate::helix::decorate(s, index, field, theme)
    } else {
        field
    };
    let field = if in_use {
        field.text_highlights(editor_find::highlights(s, index, pane.index(), kit))
    } else {
        field.text_highlights(mirrored_caret(s, pane, index, theme))
    };
    crate::block_drag::gutter(s, pane, index, field, theme, kit)
}

/// Where the caret is, drawn faintly in the other pane of Side-by-side view, as in
/// `MirrorCursor.tsx`. Only a caret shows there, not a selection.
fn mirrored_caret(s: &State, pane: Pane, index: usize, theme: &Colors) -> Option<TextHighlight> {
    let edit = &s.notes[index].edit;
    // The other side of a split has its own note and no caret.
    let shown = pane.side == s.side()
        && s.view_of(pane.side, index) == View::Beside
        && s.panes.window_focused.get()
        && edit.focused
        && edit.anchor == edit.focus
        && edit.preedit().is_none();
    shown.then(|| {
        TextHighlight::caret(edit.focus, color(theme.caret).alpha(0.35))
            .caret_width(2.0)
            .key(MIRROR)
    })
}

/// The key of the mirrored caret.
const MIRROR: &str = "mirror-caret";

/// The style of the editable page title above a note.
const PAGE_TITLE: TextStyle = TextStyle::new(28.0, 700.0).family(SANS).lh(35.0);

impl State {
    /// Applies a title still being typed, before a save or before Hibi closes.
    pub fn commit_typed_title(&mut self, tx: &mut Tx) {
        if let Some(index) = self.active_note()
            && self.notes[index].title_edit.focused
        {
            self.commit_title(index, false, tx);
        }
    }

    /// Saves the inline editable title buffer as the note's filename, restoring it on invalid input.
    /// The file is renamed and unsaved text written before this returns. In a workspace, naming a
    /// draft creates its file.
    pub fn commit_title(&mut self, index: usize, focus_body: bool, tx: &mut Tx) {
        if index >= self.notes.len() {
            return;
        }
        let raw = self.notes[index].title_edit.text.trim().to_owned();
        if raw.is_empty() {
            self.notes[index].sync_title_edit();
            if focus_body {
                self.enter_body(index, tx);
            }
            return;
        }
        let current = self.notes[index].title.clone();
        let next_name = if ui::is_md(&current) && !ui::is_md(&raw) {
            format!("{raw}{}", &current[current.len() - 3..])
        } else {
            raw
        };
        if next_name == current {
            self.notes[index].sync_title_edit();
            if focus_body {
                self.enter_body(index, tx);
            }
            return;
        }
        let origin = match &self.notes[index].origin {
            crate::session::Origin::File(path) => Some(path.clone()),
            crate::session::Origin::Sample | crate::session::Origin::Draft => None,
        };
        let creates = self.workspace.is_some()
            && matches!(self.notes[index].origin, crate::session::Origin::Draft);
        let result = match origin {
            Some(path) => {
                if let Some(rel) = self
                    .workspace
                    .as_ref()
                    .and_then(|ws| workspace::relative(&ws.root, &path))
                {
                    self.rename_entry(&rel, &next_name, tx)
                        .map_err(|stopped| stopped.message)
                } else {
                    hibi_workspace::ops::validate_name(&next_name)
                        .and_then(|()| {
                            let target = path.parent().expect("note parent").join(&next_name);
                            if target.exists() {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::AlreadyExists,
                                    "A file or folder exists at that location. Choose another name.",
                                ));
                            }
                            std::fs::rename(&path, &target)?;
                            Ok(target)
                        })
                        .map(|target| {
                            let note = &mut self.notes[index];
                            note.title = next_name.clone();
                            note.origin = crate::session::Origin::File(target);
                            note.sync_title_edit();
                        })
                        .map_err(|err| format!("Couldn’t rename {current}. {err}"))
                }
            }
            None if creates => self.save_draft(index, &next_name, tx),
            None => hibi_workspace::ops::validate_name(&next_name)
                .map(|()| {
                    let note = &mut self.notes[index];
                    note.title = next_name.clone();
                    note.sync_title_edit();
                })
                .map_err(|err| format!("Couldn’t rename {current}. {err}")),
        };
        match result {
            Ok(()) => {
                self.notes[index].sync_title_edit();
                self.save_now(index);
                if focus_body && !self.modal() {
                    self.enter_body(index, tx);
                }
            }
            Err(message) => {
                self.error = Some(message);
                // The click that left the title may go on to change tabs, which clears errors.
                self.keep_error = !focus_body;
                self.notes[index].sync_title_edit();
            }
        }
    }

    /// Gives the body the keyboard with the caret on an empty line at its start, below any
    /// properties, adding the line unless one is there.
    fn enter_body(&mut self, index: usize, tx: &mut Tx) {
        self.focus_side(tx);
        let note = &mut self.notes[index];
        let properties = crate::frontmatter::end(note.nodes());
        let text = &note.edit.text;
        let line_break = |at: usize| {
            ["\r\n", "\n", "\r"]
                .into_iter()
                .find(|&eol| text[at..].starts_with(eol))
        };
        let mut at = if properties > 0 {
            properties + line_break(properties).map_or(0, str::len)
        } else if text.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        // The blank line that sets the properties apart stays where it is.
        if properties > 0 {
            at += line_break(at).map_or(0, str::len);
        }
        if at == text.len() || line_break(at).is_some() {
            note.edit.set_caret(at);
            return;
        }
        crate::formatting::write(
            note,
            crate::formatting::Change {
                range: at..at,
                text: "\n".to_owned(),
                selection: 0..0,
            },
        );
        crate::formatting::finish(self, index, tx);
    }
}

/// Rune honors explicit focus when both fields mount together. A sibling mounted later
/// can still steal focus during a view change. Give it a display-only snapshot, without
/// copying the undo tree or asking Rune to copy the text again.
fn shared_field(edit: &rune::TextEdit, style: TextStyle, in_use: bool) -> El {
    if in_use || !edit.focused {
        return text_input(edit, style);
    }
    let mut snapshot = edit.view_snapshot();
    snapshot.focused = false;
    El::text_input_owned(snapshot, style)
}

/// Seamless, borderless single-line title buffer rendered above a note's body text.
fn inline_title(s: &State, pane: Pane, index: usize, theme: &Colors) -> El {
    let note = &s.notes[index];
    let field = shared_field(&note.title_edit, PAGE_TITLE, s.pane() == pane)
        .key(pane.title_key())
        .label("Page title")
        .placeholder("Untitled", color(theme.muted))
        .return_inserts_newline(false)
        .w_full()
        .px(s.ui.prefs.editor.padding as f32)
        .mb(metrics::SPACE_3)
        .color(color(theme.ink))
        .caret_color(color(theme.caret))
        .selection_color(color(theme.selection))
        .on_edit(move |s: &mut State| &mut s.notes[index].title_edit)
        .on_key_preview(move |s: &mut State, event, tx: &mut Tx| match event.key {
            Key::Enter => {
                s.commit_title(index, true, tx);
                true
            }
            Key::Escape => {
                s.notes[index].sync_title_edit();
                s.focus_side(tx);
                true
            }
            _ => false,
        })
        .on_focus_change(move |s: &mut State, focused, tx: &mut Tx| {
            if focused {
                s.activate(pane, tx);
            } else {
                s.commit_title(index, false, tx);
            }
        })
        // Before the split's own press handler, which would give the body the keyboard.
        .on_any_press(move |s: &mut State, _, point, tx: &mut Tx| {
            if inside(&point) && !s.modal() {
                s.activate(pane, tx);
            }
        })
        // Attach directly to the text input so it overrides Rune's default field context menu.
        .on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
            crate::menus::open(s, crate::menus::Target::Title(index), at);
        });
    // Rune reports a lost focus to whatever field is at the old path. Keyed by note, the field
    // goes away with its note, and the rename reaches the note that was typed in.
    col().key(format!("title-of-{index}")).w_full().child(field)
}

/// The scrolling column a note's content sits in. `linked` ones scroll with their neighbor.
fn scroller(
    s: &State,
    pane: Pane,
    index: usize,
    linked: bool,
    content: El,
    theme: &Colors,
    kit: &Kit,
) -> El {
    // One notice is enough in Side-by-side view.
    let notice = (!linked || pane.part == Part::Source)
        .then(|| workspace::notice(s, index, theme, kit))
        .flatten();
    let title = (s.ui.prefs.editor.inline_title
        && (!linked || pane.part == Part::Source)
        && s.notes[index].engine().is_none())
    .then(|| inline_title(s, pane, index, theme));
    let bottom = metrics::SPACE_6 + shell::bottom_inset(s);
    let place = &s.panes.places[pane.index()];
    col()
        .key(pane.scroller())
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .fill(color(theme.background))
        .drawn_rect_into(&place.rect)
        .on_scroll_offset_state(move |s: &mut State, pos, tx: &mut Tx| {
            s.scrolled(pane, linked, pos, tx)
        })
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .items_center()
        .child(
            col()
                .w_full()
                .max_w(800.0)
                .pt(metrics::SPACE_6)
                .pb(bottom)
                .children(notice.map(|notice| {
                    col()
                        .w_full()
                        .px(s.ui.prefs.editor.padding as f32)
                        .child(notice)
                }))
                .children(title)
                .child(content),
        )
}

/// The buttons that switch the active note's view.
pub fn view_buttons(s: &State, kit: &Kit) -> El {
    let applies = s.active_note().is_some_and(|i| s.has_views(i));
    let current = if applies { s.view_mode() } else { View::Source };
    let button = |key, label, glyph, view: View| {
        let label = commands::with_shortcut(s, label, view.id());
        let button = ui::tool(key, &label, glyph, current == view, kit);
        if applies {
            button.on_press(move |s: &mut State, tx: &mut Tx| s.show_view(view, tx))
        } else {
            button.disabled(true)
        }
    };
    use crate::icons;
    row()
        .key("views")
        .gap(2.0)
        .center_y()
        .child(button(
            "preview-toggle",
            "Normal view",
            &icons::FILE_TEXT,
            View::Normal,
        ))
        .child(button(
            "beside-toggle",
            "Side-by-side view",
            &icons::COLUMNS,
            View::Beside,
        ))
        .child(button(
            "source-toggle",
            "Source view",
            &icons::CODE,
            View::Source,
        ))
}

/// Every construct of the preview beside its source.
pub fn beside_scene(s: &mut State) {
    s.add(
        "Live preview.md".into(),
        crate::session::Origin::Sample,
        preview::SHOWCASE.into(),
    );
    s.set_views(View::Beside);
}

/// The second sample note beside the first.
pub fn split_scene(s: &mut State) {
    s.samples();
    s.panes.split = Some(Split {
        tabs: [Tab::Note(0), Tab::Note(1)],
        side: Side::Left,
        ratio: 500,
    });
}

/// A resized split for visual checks.
pub fn resized_scene(s: &mut State) {
    split_scene(s);
    if let Some(split) = &mut s.panes.split {
        split.ratio = 650;
    }
}

#[path = "panes/resize.rs"]
mod resize;

#[cfg(test)]
#[path = "panes_tests.rs"]
mod tests;
