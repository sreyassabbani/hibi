//! Tab groups: tabs kept together behind a small coloured header that folds them away.
//!
//! A group is a set of tabs, and [`State::settle_groups`] keeps each set together in the strip.
//! Folding a group never changes what is on screen: the tab in use stays beside the header.
//!
//! Rune Kit's strip has groups of its own, and they carry a whole group by its header. They also
//! hold each tab inside its group, so with the pointer on a tab the headers are laid out as plain
//! items of the strip instead, in the same places. A tab can then be dragged into, out of and
//! past groups, with the others stepping aside as usual.

use hibi_theme::{Colors, metrics, motion, type_scale};
use rune::{
    Color, Cx, El, Key, TextEdit, TextStyle, Transition, Tx, WakeKey, el, row, text, text_input,
};
use rune_kit::shell::{
    TabDragMode, TabDragPhase, TabGroup, TabGroupDragPhase, TabGroupReorder, TabItem, TabReorder,
};

use crate::menus::{self, Target};
use crate::session::{State, Tab};
use crate::{SANS, color, ui};

const LINE_HEIGHT: f32 = 2.0;
/// Breathing room between the shorter grouped header/tabs and the shared underline underneath.
const LINE_GAP: f32 = 2.0;
const BOTTOM_ROOM: f32 = LINE_GAP + LINE_HEIGHT;
/// Grouped headers and tabs are shorter so they sit cleanly above the shared underline while
/// aligning at both the top and bottom edges with ungrouped 28 pt tabs.
pub const GROUPED_HEIGHT: f32 = metrics::CONTROL_HEIGHT - BOTTOM_ROOM;
const CHIP_HEIGHT: f32 = GROUPED_HEIGHT;
/// Match split-tab spacing and inner corner radius so a group reads as one unit.
pub const JOIN_GAP: f32 = 2.0;
pub const JOIN_RADIUS: f32 = 2.0;
const DOT: f32 = 8.0;
/// The longest a name shows before it is cut off.
const MAX_NAME: f32 = 140.0;
const MIN_FIELD: f32 = 36.0;
pub const NAME_FIELD: &str = "group-name";

/// A group's colour, by what it is in every colorscheme. Red is left for what destroys things.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tint {
    #[default]
    Accent,
    Blue,
    Green,
    Amber,
    Grey,
}

impl Tint {
    pub const ALL: [Self; 5] = [
        Self::Accent,
        Self::Green,
        Self::Amber,
        Self::Blue,
        Self::Grey,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Accent => "accent",
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Amber => "amber",
            Self::Grey => "grey",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tint| tint.id() == id)
    }

    pub fn color(self, theme: &Colors) -> Color {
        color(match self {
            Self::Accent => theme.accent,
            Self::Blue => theme.status_info,
            Self::Green => theme.status_success,
            Self::Amber => theme.status_warning,
            Self::Grey => theme.muted,
        })
    }

    /// The tints that look different in `theme`: in some, the accent is the blue.
    pub fn distinct(theme: &Colors) -> Vec<Self> {
        let mut seen = Vec::new();
        for tint in Self::ALL {
            let ink = tint.color(theme);
            if !seen.iter().any(|other: &Self| other.color(theme) == ink) {
                seen.push(tint);
            }
        }
        seen
    }
}

/// What a group is apart from its tabs, kept with a closed tab so that it comes back to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub id: usize,
    pub name: String,
    pub tint: Tint,
    pub collapsed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub look: Look,
    /// Its tabs, in no order. The strip has the order.
    pub tabs: Vec<Tab>,
}

const GROUP_WAKE: WakeKey = WakeKey::new(0x4849_5447);
/// Delay between each tab appearing when expanding a folded group.
const STAGGER_SECONDS: f64 = 0.045;
/// Extra time after the last tab appears before switching from the single sweep bar to static lines.
const SWEEP_SETTLE_SECONDS: f64 = 0.28;

struct Expanding {
    id: usize,
    /// Tabs being revealed one at a time, in strip order.
    tabs: Vec<Tab>,
    /// Number of tabs from `tabs` currently shown.
    shown: usize,
    /// When the next tab should appear.
    next_at: Option<f64>,
    /// When the single uniform underline finishes drawing.
    until: Option<f64>,
}

#[derive(Default)]
pub struct Groups {
    list: Vec<Group>,
    next: usize,
    /// The group being named, and its field.
    naming: Option<(usize, TextEdit)>,
    /// The pointer was last on a tab, not a header, so the headers are plain items.
    loose: bool,
    /// A group currently expanding one tab at a time with one continuous underline draw.
    expanding: Option<Expanding>,
}

/// One item along the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Tab(Tab),
    /// A group's header.
    Group(usize),
}

impl Slot {
    pub fn key(self) -> String {
        match self {
            Self::Tab(tab) => tab.key(),
            Self::Group(id) => format!("group-{id}"),
        }
    }
}

fn parse(key: &str) -> Option<usize> {
    key.strip_prefix("group-")?.parse().ok()
}

/// Where a dragged tab would go.
struct Landing {
    /// What moves: the tab, or the selection it is in.
    moved: Vec<Tab>,
    group: Option<usize>,
    /// The tab they go in front of, or the end of the strip.
    before: Option<Tab>,
}

impl State {
    pub fn group(&self, id: usize) -> Option<&Group> {
        self.groups.list.iter().find(|group| group.look.id == id)
    }

    fn group_mut(&mut self, id: usize) -> Option<&mut Group> {
        (self.groups.list.iter_mut()).find(|group| group.look.id == id)
    }

    pub fn group_of(&self, tab: Tab) -> Option<usize> {
        let mut groups = self.groups.list.iter();
        let group = groups.find(|group| group.tabs.contains(&tab))?;
        Some(group.look.id)
    }

    /// The groups in strip order.
    pub fn tab_groups(&self) -> Vec<&Group> {
        let mut found: Vec<&Group> = Vec::new();
        for &tab in &self.tabs {
            let group = self.group_of(tab).and_then(|id| self.group(id));
            if let Some(group) = group.filter(|g| found.iter().all(|f| f.look.id != g.look.id)) {
                found.push(group);
            }
        }
        found
    }

    /// The tabs of group `id` in strip order.
    pub fn group_tabs(&self, id: usize) -> Vec<Tab> {
        let tabs = self.tabs.iter().copied();
        tabs.filter(|&tab| self.group_of(tab) == Some(id)).collect()
    }

    pub fn groups_snapshot(&self) -> Vec<Group> {
        self.groups.list.clone()
    }

    pub fn restore_groups(&mut self, groups: Vec<Group>) {
        self.groups.list = groups;
        self.settle_groups();
    }

    /// Whether `tab` is folded away. What is on screen never is.
    fn is_folded(&self, tab: Tab) -> bool {
        let shown = self.active == Some(tab)
            || (self.panes.split).is_some_and(|split| split.tabs.contains(&tab));
        if shown {
            return false;
        }
        if let Some(exp) = &self.groups.expanding
            && let Some(pos) = exp.tabs.iter().position(|&t| t == tab)
            && pos >= exp.shown
        {
            return true;
        }
        (self.group_of(tab).and_then(|id| self.group(id))).is_some_and(|group| group.look.collapsed)
    }

    /// Whether group `id` is currently playing its staggered expand and single underline sweep.
    pub fn is_expanding_group(&self, id: usize) -> bool {
        self.groups.expanding.as_ref().is_some_and(|e| e.id == id)
    }

    /// The tabs the strip shows.
    pub fn visible_tabs(&self) -> Vec<Tab> {
        let tabs = self.tabs.iter().copied();
        tabs.filter(|&tab| !self.is_folded(tab)).collect()
    }

    /// Everything along the strip, each header before its tabs.
    pub fn strip_slots(&self) -> Vec<Slot> {
        let mut slots = Vec::new();
        let mut last = None;
        for &tab in &self.tabs {
            let group = self.group_of(tab);
            if group != last {
                slots.extend(group.map(Slot::Group));
                last = group;
            }
            if !self.is_folded(tab) {
                slots.push(Slot::Tab(tab));
            }
        }
        slots
    }

    /// Drops closed and pinned tabs from groups, and groups left empty, then brings the tabs of
    /// each group together where its first one is.
    pub fn settle_groups(&mut self) {
        if self.groups.list.is_empty() {
            return;
        }
        let mut list = std::mem::take(&mut self.groups.list);
        let mut taken: Vec<Tab> = Vec::new();
        for group in &mut list {
            group.tabs.retain(|&tab| {
                let keep =
                    self.tabs.contains(&tab) && !self.is_pinned(tab) && !taken.contains(&tab);
                if keep {
                    taken.push(tab);
                }
                keep
            });
        }
        list.retain(|group| !group.tabs.is_empty());
        self.groups.list = list;
        if !taken.is_empty() {
            let mut order: Vec<Tab> = Vec::with_capacity(self.tabs.len());
            for &tab in &self.tabs {
                if order.contains(&tab) {
                    continue;
                }
                match self.group_of(tab) {
                    Some(id) => order.extend(self.group_tabs(id)),
                    None => order.push(tab),
                }
            }
            self.tabs = order;
        }
        if let Some((id, _)) = &self.groups.naming
            && self.group(*id).is_none()
        {
            self.groups.naming = None;
        }
    }

    /// `tabs` that can be in a group, with the other half of every split among them.
    fn groupable(&self, tabs: &[Tab]) -> Vec<Tab> {
        let halves = |tab: Tab| self.split_of(tab).map_or([tab; 2], |(split, _)| split.tabs);
        let wanted: Vec<Tab> = tabs.iter().flat_map(|&tab| halves(tab)).collect();
        let tabs = self.tabs.iter().copied();
        tabs.filter(|&tab| wanted.contains(&tab) && !self.is_pinned(tab))
            .collect()
    }

    fn set_group(&mut self, tabs: &[Tab], id: Option<usize>) {
        for group in &mut self.groups.list {
            group.tabs.retain(|tab| !tabs.contains(tab));
        }
        if let Some(group) = id.and_then(|id| self.group_mut(id)) {
            group.tabs.extend(tabs);
        }
    }

    /// Puts `tab` in the group `other` is in, or in none.
    pub fn follow_group(&mut self, tab: Tab, other: Tab) {
        let id = self.group_of(other);
        if self.group_of(tab) != id && !self.is_pinned(tab) {
            self.set_group(&[tab], id);
        }
    }

    /// The first tint no group has, or the one the fewest have.
    fn next_tint(&self) -> Tint {
        let used = |tint: &Tint| {
            let groups = self.groups.list.iter();
            groups.filter(|group| group.look.tint == *tint).count()
        };
        Tint::ALL.into_iter().min_by_key(used).unwrap_or_default()
    }

    /// The folder all of `tabs` are in, which is often what a group of them is about.
    fn shared_folder(&self, tabs: &[Tab]) -> Option<String> {
        let root = &self.workspace.as_ref()?.root;
        let folder = |tab: &Tab| self.tab_path(*tab)?.parent().map(ToOwned::to_owned);
        let first = folder(tabs.first()?)?;
        let same = tabs.iter().all(|tab| folder(tab).as_ref() == Some(&first));
        (same && first.starts_with(root) && first != *root)
            .then(|| Some(first.file_name()?.to_string_lossy().into_owned()))
            .flatten()
    }

    /// Adds a group as it was saved. Returns its id.
    pub fn add_group(&mut self, name: String, tint: Tint, collapsed: bool, tabs: &[Tab]) -> usize {
        let id = self.groups.next;
        self.groups.next += 1;
        self.set_group(tabs, None);
        self.groups.list.push(Group {
            look: Look {
                id,
                name,
                tint,
                collapsed,
            },
            tabs: tabs.to_vec(),
        });
        self.settle_groups();
        id
    }

    /// Makes a group of `tabs` and asks for its name.
    pub fn group_tabs_together(&mut self, tabs: &[Tab], tx: &mut Tx) {
        let tabs = self.groupable(tabs);
        if tabs.is_empty() {
            return;
        }
        let tint = self.next_tint();
        let name = self.shared_folder(&tabs).unwrap_or_default();
        let id = self.add_group(name, tint, false, &tabs);
        self.clear_picked();
        self.name_group(id, tx);
    }

    /// Groups the selection, or the tab on screen.
    pub fn group_picked(&mut self, tx: &mut Tx) {
        let mut tabs = self.picked_tabs();
        if tabs.is_empty() {
            tabs.extend(self.active);
        }
        self.group_tabs_together(&tabs, tx);
    }

    /// Moves `tabs` to the end of group `id`.
    pub fn add_to_group(&mut self, tabs: &[Tab], id: usize) {
        let mut tabs = self.groupable(tabs);
        tabs.retain(|&tab| self.group_of(tab) != Some(id));
        let Some(&last) = self.group_tabs(id).last() else {
            return;
        };
        self.tabs.retain(|tab| !tabs.contains(tab));
        let at = self.tabs.iter().position(|&tab| tab == last);
        let at = at.map_or(self.tabs.len(), |at| at + 1);
        self.tabs.splice(at..at, tabs.iter().copied());
        self.set_group(&tabs, Some(id));
        self.settle_groups();
        self.clear_picked();
    }

    /// Takes `tabs` out of their groups. They go after the ones that stay.
    pub fn remove_from_group(&mut self, tabs: &[Tab]) {
        let tabs = self.groupable(tabs);
        self.set_group(&tabs, None);
        self.settle_groups();
    }

    /// Dissolves group `id` and leaves its tabs where they are.
    pub fn ungroup(&mut self, id: usize) {
        self.groups.list.retain(|group| group.look.id != id);
        self.settle_groups();
    }

    pub fn toggle_group(&mut self, id: usize, tx: &mut Tx) {
        self.clear_picked();
        let expanding = self.group(id).is_some_and(|group| group.look.collapsed);
        if let Some(group) = self.group_mut(id) {
            group.look.collapsed = !group.look.collapsed;
            tx.animated();
        }
        if expanding {
            let tabs: Vec<Tab> = self
                .group_tabs(id)
                .into_iter()
                .filter(|&tab| {
                    self.active != Some(tab)
                        && !self
                            .panes
                            .split
                            .is_some_and(|split| split.tabs.contains(&tab))
                })
                .collect();
            if !tabs.is_empty() {
                crate::tab_motion::mark_arrived(self, &tabs);
                self.groups.expanding = Some(Expanding {
                    id,
                    tabs,
                    shown: 1,
                    next_at: None,
                    until: None,
                });
                tx.wake_at_key(GROUP_WAKE, 0.0);
            }
        } else if self.is_expanding_group(id) {
            self.groups.expanding = None;
        }
    }

    /// Folds or unfolds the group of the tab on screen.
    pub fn toggle_active_group(&mut self, tx: &mut Tx) {
        if let Some(id) = self.active.and_then(|tab| self.group_of(tab)) {
            self.toggle_group(id, tx);
        }
    }

    pub fn tint_group(&mut self, id: usize, tint: Tint) {
        if let Some(group) = self.group_mut(id) {
            group.look.tint = tint;
        }
    }

    pub fn new_tab_in_group(&mut self, id: usize, tx: &mut Tx) {
        if let Some(group) = self.group_mut(id) {
            group.look.collapsed = false;
        }
        self.new_tab(tx);
        if let Some(tab) = self.active {
            self.add_to_group(&[tab], id);
        }
    }

    /// Opens the field in the header of group `id`, with its name selected.
    pub fn name_group(&mut self, id: usize, tx: &mut Tx) {
        let Some(group) = self.group(id) else { return };
        let mut edit = TextEdit::new(&group.look.name);
        edit.set_selection(0, edit.text.len());
        self.groups.naming = Some((id, edit));
        tx.focus_when_shown(NAME_FIELD, false);
    }

    fn finish_naming(&mut self, keep: bool) {
        if let Some((id, edit)) = self.groups.naming.take()
            && keep
            && let Some(group) = self.group_mut(id)
        {
            group.look.name = edit.text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }

    /// What a group is called in menus: its name, or the tabs in it.
    pub fn group_label(&self, group: &Group) -> String {
        if !group.look.name.is_empty() {
            return group.look.name.clone();
        }
        let tabs = self.group_tabs(group.look.id);
        let hide = self.ui.prefs.hide_md_extensions;
        let first = tabs.first().map_or_else(String::new, |&tab| {
            ui::display_name(&self.tab_title(tab).0, hide).to_owned()
        });
        match tabs.len() {
            0 | 1 => first,
            count => format!("{first} and {} more", count - 1),
        }
    }

    /// The looks of closed tabs' groups, to give back with them.
    pub fn look_of(&self, tab: Tab) -> Option<Look> {
        let group = self.group_of(tab).and_then(|id| self.group(id));
        group.map(|group| group.look.clone())
    }

    /// Puts a reopened tab back in its group, which comes back too if it is gone.
    pub fn rejoin_group(&mut self, tab: Tab, look: Look) {
        if self.group(look.id).is_none() {
            self.groups.list.push(Group {
                look: look.clone(),
                tabs: Vec::new(),
            });
        }
        self.set_group(&[tab], Some(look.id));
    }

    /// Whether headers are plain items of the strip now: with the pointer on a tab, and through
    /// any press or drag of one. Never during a group's own drag, nor under the field of a group
    /// being named.
    fn loose_headers(&self) -> bool {
        self.groups.naming.is_none()
            && self.drag.group_phase() == TabGroupDragPhase::Idle
            && (self.groups.loose || self.drag.phase() != TabDragPhase::Idle)
    }

    /// The items the strip is given.
    pub fn strip_items(&self) -> Vec<Slot> {
        let mut slots = self.strip_slots();
        if !self.loose_headers() {
            slots.retain(|slot| matches!(slot, Slot::Tab(_)));
        }
        slots
    }

    /// Where the drag of `slots[from]` to `to` puts it. Between two tabs of a group is in the
    /// group. Its last place is too, for a tab that came from the group.
    fn landing(&self, slots: &[Slot], from: usize, to: usize) -> Option<Landing> {
        let &Slot::Tab(dragged) = slots.get(from)? else {
            return None;
        };
        let moved = if self.is_tab_picked(dragged) {
            self.picked_tabs()
        } else {
            vec![dragged]
        };
        let mut order = slots.to_vec();
        order.remove(from);
        order.insert(to.min(order.len()), Slot::Tab(dragged));
        let stays = |slot: &&Slot| !matches!(slot, Slot::Tab(tab) if moved.contains(tab));
        let at = to.min(order.len() - 1);
        let of = |slot: &Slot| match *slot {
            Slot::Tab(tab) => self.group_of(tab),
            Slot::Group(id) => Some(id),
        };
        let left = order[..at].iter().rev().find(stays).and_then(of);
        let after: Vec<Slot> = order[at + 1..].iter().filter(stays).copied().collect();
        let inside = match after.first() {
            Some(&Slot::Tab(next)) => self.group_of(next) == left,
            _ => false,
        };
        // Dropping onto a group's trailing tab joins that group even when it's at the edge.
        let onto_group = (from < to)
            .then(|| match slots.get(to) {
                Some(&Slot::Tab(target)) => self.group_of(target),
                _ => None,
            })
            .flatten();
        let group =
            onto_group.or_else(|| left.filter(|_| inside || self.group_of(dragged) == left));
        let before = after.iter().find_map(|slot| match *slot {
            Slot::Tab(tab) => Some(tab),
            Slot::Group(id) => {
                let tabs = self.group_tabs(id);
                tabs.into_iter().find(|tab| !moved.contains(tab))
            }
        });
        Some(Landing {
            moved,
            group: group.filter(|_| !self.is_pinned(dragged)),
            before,
        })
    }

    /// The group whose line `tab` has. A dragged tab shows the group it would land in.
    pub fn lined_group(&self, items: &[Slot], tab: Tab) -> Option<&Group> {
        let id = match self.drag.phase() {
            TabDragPhase::Dragging(TabDragMode::Reorder { from, to, .. })
                if items.get(from) == Some(&Slot::Tab(tab)) && self.loose_headers() =>
            {
                self.landing(items, from, to)?.group
            }
            _ => self.group_of(tab),
        };
        self.group(id?)
    }

    /// The strip moved one of `items`. A tab brings the rest of its selection with it.
    pub fn reorder(&mut self, items: &[Slot], change: TabReorder, tx: &mut Tx) {
        let (Some(&from), Some(&to)) = (items.get(change.from), items.get(change.to)) else {
            return;
        };
        if from.key() != change.id {
            return;
        }
        let slots = self.strip_slots();
        let place = |slot: Slot| slots.iter().position(|&other| other == slot);
        let (Some(from_at), Some(to_at)) = (place(from), place(to)) else {
            return;
        };
        let dragged = match from {
            Slot::Tab(tab) => tab,
            // A header is only a plain item for a moment. Its tabs come along all the same.
            Slot::Group(id) => {
                let rest = if to_at > from_at { to_at + 1 } else { to_at };
                let next = slots[rest..].iter().copied().find(|&slot| match slot {
                    Slot::Tab(tab) => self.group_of(tab).is_none(),
                    Slot::Group(other) => other != id,
                });
                self.move_group(id, next);
                return;
            }
        };
        let Some(landing) = self.landing(&slots, from_at, to_at) else {
            return;
        };
        let Landing {
            moved,
            group,
            before,
        } = landing;
        self.tabs.retain(|tab| !moved.contains(tab));
        let at = before.and_then(|tab| self.tabs.iter().position(|&other| other == tab));
        let at = at.unwrap_or(self.tabs.len());
        self.tabs.splice(at..at, moved.iter().copied());
        self.set_group(&moved, group);
        self.order_pinned();
        let swapped = moved.len() == 1
            && change.from.abs_diff(change.to) == 1
            && matches!(to, Slot::Tab(past)
                if self.split_of(dragged).is_some_and(|(split, _)| split.tabs.contains(&past)));
        self.rejoin_splits(dragged, swapped, tx);
    }

    fn move_group(&mut self, id: usize, before: Option<Slot>) {
        let tabs = self.group_tabs(id);
        let before = match before {
            Some(Slot::Tab(tab)) => Some(tab),
            Some(Slot::Group(id)) => self.group_tabs(id).first().copied(),
            None => None,
        };
        self.tabs.retain(|tab| !tabs.contains(tab));
        let at = before.and_then(|tab| self.tabs.iter().position(|&other| other == tab));
        let at = at.unwrap_or(self.tabs.len());
        self.tabs.splice(at..at, tabs);
        self.order_pinned();
    }

    /// A header was dragged along the strip with its tabs.
    pub fn reorder_group(&mut self, change: TabGroupReorder, _: &mut Tx) {
        let Some(id) = parse(&change.id) else { return };
        // Rune says how many shown tabs and headers are now ahead of it.
        let (mut tabs, mut groups) = (0, 0);
        let slots = self.strip_slots();
        let others = slots.into_iter().filter(|slot| match *slot {
            Slot::Tab(tab) => self.group_of(tab) != Some(id),
            Slot::Group(other) => other != id,
        });
        let next = others.into_iter().find(|slot| {
            let inside = matches!(*slot, Slot::Tab(tab) if self.group_of(tab).is_some());
            if !inside && tabs == change.to && groups == change.to_group {
                return true;
            }
            match slot {
                Slot::Tab(_) => tabs += 1,
                Slot::Group(_) => groups += 1,
            }
            false
        });
        self.move_group(id, next);
    }
}

/// The pointer reached or left an item of the strip.
pub fn hover(s: &mut State, key: &str, inside: bool, tx: &mut Tx) {
    let loose = parse(key).is_none();
    let busy = s.drag.phase() != TabDragPhase::Idle || s.drag.group_phase() != Default::default();
    if !inside || busy || s.groups.loose == loose {
        tx.live_only();
        return;
    }
    s.groups.loose = loose;
    if s.groups.list.is_empty() {
        tx.live_only();
    }
}

/// A click on an item of the strip.
pub fn select(s: &mut State, key: &str, tx: &mut Tx) {
    match parse(key) {
        Some(id) => s.toggle_group(id, tx),
        None => s.select_tab(key, tx),
    }
}

fn name_style() -> TextStyle {
    TextStyle::new(type_scale::SM, 600.0).family(SANS)
}

fn width_of(value: &str) -> f32 {
    rune::text::measure(value, &[], name_style(), None).0.ceil()
}

/// Blends `fg` over opaque `bg` so group headers stay solid while dragged across other tabs.
fn blend(bg: hibi_theme::Rgba8, fg: Color, alpha: f32) -> Color {
    let fg_a = alpha;
    let inv = 1.0 - fg_a;
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let lin = |u: u8| {
        let s = u as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let enc = |l: f32| {
        let l = l.clamp(0.0, 1.0);
        let s = if l <= 0.0031308 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        to_u8(s)
    };
    Color::srgba_u8(
        enc(lin(bg.r) * inv + fg.r * fg_a),
        enc(lin(bg.g) * inv + fg.g * fg_a),
        enc(lin(bg.b) * inv + fg.b * fg_a),
        255,
    )
}

/// A group's header and how long it is: its name on its colour, or a dot without one. Folded, it
/// marks unsaved text among those out of sight.
fn header(s: &State, group: &Group, theme: &Colors) -> (El, f32) {
    let Look {
        id,
        ref name,
        tint,
        collapsed,
    } = group.look;
    let ink = tint.color(theme);
    let (rest, over) = (
        blend(theme.background, ink, 0.16),
        blend(theme.background, ink, 0.26),
    );
    let (_, joins_right) = header_joins(s, id);
    let chip_corners = group_corners(false, joins_right);
    let mut chip = row()
        .h(CHIP_HEIGHT)
        .center_y()
        .corners(chip_corners)
        .fill(rest);
    let pad = metrics::SPACE_2;
    if let Some((_, edit)) = s.groups.naming.as_ref().filter(|(at, _)| *at == id) {
        // Room for the caret after the last letter.
        let wide = (width_of(&edit.text) + 2.0).clamp(MIN_FIELD, MAX_NAME);
        let field = text_input(edit, name_style())
            .key(NAME_FIELD)
            .label("Group name")
            .placeholder("Name", ink.alpha(0.6))
            .return_inserts_newline(false)
            .w(wide)
            .color(ink)
            .caret_color(color(theme.caret))
            .selection_color(color(theme.selection))
            .on_edit(|s: &mut State| match &mut s.groups.naming {
                Some((_, edit)) => edit,
                None => unreachable!("the name field outlived its group"),
            })
            .on_key_preview(|s: &mut State, event, tx: &mut Tx| {
                if !matches!(event.key, Key::Enter | Key::Escape) {
                    return false;
                }
                s.finish_naming(event.key == Key::Enter);
                s.focus_side(tx);
                true
            })
            .on_focus_change(|s: &mut State, focused, _: &mut Tx| {
                if !focused {
                    s.finish_naming(true);
                }
            });
        // The caret's room comes out of the padding, so the tabs stay where they are.
        let width = wide + 2.0 * pad - 2.0;
        // Keyed by group: a lost focus is reported to whatever field is at the old path.
        chip = chip.key(format!("naming-{id}")).w(width).pl(pad);
        return (chip.child(field), width);
    }
    let tabs = s.group_tabs(id);
    let mut width = 2.0 * pad;
    chip = chip.key("chip").px(pad).gap(6.0).hover(over);
    if name.is_empty() {
        width = CHIP_HEIGHT;
        chip = chip.px(0.0).justify_center().child(dot(ink));
    } else {
        let wide = width_of(name).min(MAX_NAME);
        width += wide;
        let label = text(name.clone()).font(name_style()).color(ink);
        chip = chip.child(label.w(wide).truncate());
    }
    if collapsed {
        let unsaved = |&tab: &Tab| s.is_folded(tab) && s.tab_title(tab).1;
        if tabs.iter().any(unsaved) {
            width += 6.0 + 6.0;
            let mark = el().key("unsaved").size(6.0, 6.0).radius(3.0);
            chip = chip.child(mark.fill(color(theme.accent)).label("Unsaved changes"));
        }
    }
    let state = if collapsed { "collapsed" } else { "expanded" };
    let label = format!("{}, tab group, {state}", s.group_label(group));
    (chip.w(width).label(label), width)
}

/// A group's mark in a menu, in the room an icon takes.
pub fn menu_mark(ink: Color) -> El {
    el().size(14.0, 14.0).center().child(dot(ink))
}

/// A dot in a group's colour.
fn dot(ink: Color) -> El {
    el().size(DOT, DOT)
        .radius(DOT / 2.0)
        .fill(ink)
        .a11y_hidden()
}

fn with_menu(header: El, id: usize) -> El {
    header
        .motion(crate::tab_motion::ENTER)
        .transition(Transition::none())
        .on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
            menus::open(s, Target::TabGroup(id), at);
        })
}

/// Advances a staggered group expand and clears it once the single underline sweep settles.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(exp) = &mut s.groups.expanding else {
        return false;
    };
    if exp.shown < exp.tabs.len() {
        match exp.next_at {
            None => {
                let next = now + STAGGER_SECONDS;
                exp.next_at = Some(next);
                tx.wake_at_key(GROUP_WAKE, next);
                return false;
            }
            Some(next) if now >= next => {
                exp.shown += 1;
                if exp.shown < exp.tabs.len() {
                    let after = now + STAGGER_SECONDS;
                    exp.next_at = Some(after);
                    tx.wake_at_key(GROUP_WAKE, after);
                } else {
                    let until = now + SWEEP_SETTLE_SECONDS;
                    exp.next_at = None;
                    exp.until = Some(until);
                    tx.wake_at_key(GROUP_WAKE, until);
                }
                tx.animated();
                return true;
            }
            Some(next) => {
                tx.wake_at_key(GROUP_WAKE, next);
                return false;
            }
        }
    }
    match exp.until {
        None => {
            let until = now + SWEEP_SETTLE_SECONDS;
            exp.until = Some(until);
            tx.wake_at_key(GROUP_WAKE, until);
            false
        }
        Some(until) if now >= until => {
            s.groups.expanding = None;
            true
        }
        Some(until) => {
            tx.wake_at_key(GROUP_WAKE, until);
            false
        }
    }
}

fn expand_span(s: &State, cx: &Cx<State>, id: usize, header_width: f32) -> f32 {
    let group_key = Slot::Group(id).key();
    let header_rect = cx
        .layout(&format!("g-{group_key}"))
        .or_else(|| cx.layout(&format!("t-{group_key}")));
    let last_tab = s
        .group_tabs(id)
        .into_iter()
        .rev()
        .find(|&t| !s.is_folded(t));
    if let (Some(hr), Some(tab)) = (header_rect, last_tab)
        && let Some(tr) = cx.layout(&format!("t-{}", tab.key()))
    {
        return (tr[0] + tr[2] - hr[0]).max(header_width);
    }
    header_width
}

fn header_slot(s: &State, cx: &Cx<State>, group: &Group, theme: &Colors) -> (El, f32) {
    let (chip, width) = header(s, group, theme);
    let id = group.look.id;
    let ink = group.look.tint.color(theme);
    let line = if s.is_expanding_group(id) {
        let span = expand_span(s, cx, id, width);
        Some(
            el().key("group-line")
                .pin(Some(0.0), None, None, Some(0.0))
                .h(LINE_HEIGHT)
                .radius(LINE_HEIGHT / 2.0)
                .paint_order(2)
                .fill(ink)
                .animated_width(span, ui::ease_out(motion::PANE_MS))
                .a11y_hidden()
                .inert(),
        )
    } else {
        header_line(s, id, JOIN_GAP, ink)
    };
    let slot = el()
        .w(width)
        .h(metrics::CONTROL_HEIGHT)
        .child(chip)
        .children(line);
    (slot, width)
}

/// The header of group `id` as an item among the tabs.
pub fn item(s: &State, cx: &Cx<State>, id: usize, theme: &Colors) -> TabItem<'static, State> {
    let (slot_body, width) = match s.group(id) {
        Some(group) => header_slot(s, cx, group, theme),
        None => (el(), 0.0),
    };
    let key = Slot::Group(id).key();
    TabItem::new(key, "")
        .closable(false)
        .width(width)
        .help("")
        .decorate(move |mut slot, _| {
            // The slot has the strip's handlers. What it draws is the header, not a tab.
            slot.children.clear();
            let slot = slot.fill(Color::TRANSPARENT);
            with_menu(slot.hover(Color::TRANSPARENT).child(slot_body), id)
        })
}

/// The groups as Rune's own, which drag whole. None while the headers are items.
pub fn groups(s: &State, cx: &Cx<State>, items: &[Slot], theme: &Colors) -> Vec<TabGroup> {
    if s.loose_headers() {
        return Vec::new();
    }
    let mut at = 0;
    let slots = s.strip_slots();
    slots
        .iter()
        .filter_map(|slot| {
            let Slot::Group(id) = *slot else {
                at += 1;
                return None;
            };
            let group = s.group(id)?;
            let member = |item: &&Slot| matches!(**item, Slot::Tab(t) if s.group_of(t) == Some(id));
            let count = items[at..].iter().take_while(member).count();
            let (slot_body, width) = header_slot(s, cx, group, theme);
            let ids = group.tabs.iter().map(|tab| tab.key());
            Some(
                TabGroup::new(slot.key(), at..at + count, slot_body, width)
                    .tab_ids(ids)
                    .decorate(move |header| with_menu(header, id)),
            )
        })
        .collect()
}

/// Corner radii `[tl, tr, br, bl]` for an item in a group: top outer corners keep the normal
/// radius, while inner sides and all bottom corners use the tighter radius to sit cleanly above
/// the shared underline.
pub fn group_corners(joins_left: bool, joins_right: bool) -> [f32; 4] {
    let outer = metrics::RADIUS_CONTROL;
    let inner = JOIN_RADIUS;
    let tl = if joins_left { inner } else { outer };
    let tr = if joins_right { inner } else { outer };
    [tl, tr, inner, inner]
}

fn header_joins(s: &State, id: usize) -> (bool, bool) {
    let slots = s.strip_slots();
    let Some(at) = slots.iter().position(|&slot| slot == Slot::Group(id)) else {
        return (false, false);
    };
    let dragged = s
        .drag
        .dragging()
        .and_then(|idx| s.strip_items().get(idx).copied());
    let group_dragged = s.drag.group_phase() != TabGroupDragPhase::Idle;
    let joins_right = !group_dragged
        && matches!(slots.get(at + 1), Some(&Slot::Tab(next))
            if s.group_of(next) == Some(id) && dragged != Some(Slot::Tab(next)));
    (false, joins_right)
}

/// Whether `tab` joins its group on the left and/or right (not while either side is dragged).
pub fn tab_joins(s: &State, items: &[Slot], tab: Tab) -> (bool, bool) {
    let Some(group) = s.lined_group(items, tab) else {
        return (false, false);
    };
    let id = group.look.id;
    let dragged = s.drag.dragging().and_then(|idx| items.get(idx).copied());
    let is_dragged = dragged == Some(Slot::Tab(tab));
    let group_dragged = s.drag.group_phase() != TabGroupDragPhase::Idle;
    let slots = s.strip_slots();
    let Some(at) = slots.iter().position(|&item| item == Slot::Tab(tab)) else {
        return (false, false);
    };
    let same_group = |other: Slot| match other {
        Slot::Group(gid) => gid == id,
        Slot::Tab(t) => s.group_of(t) == Some(id),
    };
    let joins = |idx: Option<usize>| {
        !is_dragged
            && !group_dragged
            && matches!(idx.and_then(|i| slots.get(i)).copied(), Some(other)
                if same_group(other) && dragged != Some(other))
    };
    (joins(at.checked_sub(1)), joins(Some(at + 1)))
}

/// One segment of a group's shared underline, flush with the bottom of the 28 pt tab row.
fn line_segment(ink: Color, gap: f32, joins_left: bool, joins_right: bool) -> El {
    let cap = LINE_HEIGHT / 2.0;
    let left_cap = if joins_left { 0.0 } else { cap };
    let right_cap = if joins_right { 0.0 } else { cap };
    let left = if joins_left { -gap } else { 0.0 };
    el().key("group-line")
        .pin(Some(left), None, Some(0.0), Some(0.0))
        .h(LINE_HEIGHT)
        .corners([left_cap, right_cap, right_cap, left_cap])
        .fill(ink)
        .a11y_hidden()
        .inert()
}

/// Shortens a grouped tab's pill, selection tint, hover wash, and close button to sit cleanly
/// above the shared underline while keeping the outer slot at full strip height.
pub fn inset_tab(mut slot: El, rest_fill: Color, hover_fill: Color, corners: [f32; 4]) -> El {
    let has_selection = slot
        .children
        .iter()
        .any(|c| matches!(c.key.as_deref(), Some("tab-selection" | "tab-picked")));
    slot = slot
        .fill(Color::TRANSPARENT)
        .hover(Color::TRANSPARENT)
        .press_fill(Color::TRANSPARENT);
    // The unsaved dot and the close button swap in place above the line.
    let place = |el: El| el.pin(None, Some(2.0), Some(4.0), None);
    for child in &mut slot.children {
        let key = child.key.as_deref().map(str::to_owned);
        let owned = std::mem::replace(child, el());
        *child = match key.as_deref() {
            Some("pill") => {
                let mut pill = owned.h(GROUPED_HEIGHT).corners(corners);
                if let Some(status) = pill
                    .children
                    .iter_mut()
                    .find(|c| c.key.as_deref() == Some("status"))
                {
                    *status = place(std::mem::replace(status, el()));
                }
                if has_selection {
                    pill.fill(Color::TRANSPARENT)
                } else {
                    pill.fill(rest_fill).hover(hover_fill)
                }
            }
            Some("tab-selection" | "tab-picked") => owned
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(BOTTOM_ROOM))
                .corners(corners),
            Some("sweep") => owned.pin(Some(6.0), None, Some(6.0), Some(BOTTOM_ROOM)),
            Some("close") => place(owned),
            _ => owned,
        };
    }
    if has_selection {
        let rest = el()
            .key("group-rest")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(BOTTOM_ROOM))
            .paint_order(-2)
            .corners(corners)
            .fill(rest_fill)
            .a11y_hidden()
            .inert();
        slot = slot.child(rest);
    }
    slot
}

/// The start of a group's shared underline, under its header.
fn header_line(s: &State, id: usize, gap: f32, ink: Color) -> Option<El> {
    let (joins_left, joins_right) = header_joins(s, id);
    Some(line_segment(ink, gap, joins_left, joins_right))
}

/// The line under a tab in its group's colour. It joins the header and adjacent tabs of the same
/// group across the gap between them, forming one continuous bar. Suppressed while the group
/// expands so one header-owned bar draws uniformly from the left instead.
pub fn line(s: &State, items: &[Slot], tab: Tab, gap: f32, theme: &Colors) -> Option<El> {
    let group = s.lined_group(items, tab)?;
    if s.is_expanding_group(group.look.id) {
        return None;
    }
    let (joins_left, joins_right) = tab_joins(s, items, tab);
    Some(line_segment(
        group.look.tint.color(theme),
        gap,
        joins_left,
        joins_right,
    ))
}

/// The colours a group can have, as a row of its menu.
pub fn swatches(s: &State, id: usize, theme: &Colors) -> El {
    let current = s.group(id).map(|group| group.look.tint);
    let current = current.map(|tint| tint.color(theme));
    let choices = Tint::distinct(theme).into_iter().map(|tint| {
        let ink = tint.color(theme);
        let on = current == Some(ink);
        let mut ring = row()
            .key(format!("tint-{}", tint.id()))
            .role("button")
            .label(format!("Color: {}", tint.id()))
            .focusable(true)
            .size(24.0, 24.0)
            .center()
            .radius(12.0)
            .a11y_selected(on)
            .on_press(move |s: &mut State, _: &mut Tx| s.tint_group(id, tint));
        ring = if on {
            ring.border(1.5, ink)
        } else {
            ring.hover(ink.alpha(0.2))
        };
        ring.child(el().size(14.0, 14.0).radius(7.0).fill(ink).a11y_hidden())
    });
    row()
        .key("group-tints")
        // The first dot lines up with the labels below.
        .px(7.0)
        .py(metrics::SPACE_1)
        .gap(metrics::SPACE_1)
        .children(choices)
}

/// Captures: a named group with the tab on screen, one folded over unsaved text, and a tab in
/// neither.
pub fn scene(s: &mut State) {
    crate::tabs::scene(s);
    s.clear_picked();
    for name in ["Ideas.md", "Journal.md"] {
        s.add(
            name.into(),
            crate::session::Origin::Sample,
            "# Note\n".into(),
        );
    }
    let note = Tab::Note;
    s.add_group("Garden".into(), Tint::Green, false, &[note(1), note(3)]);
    s.add_group("Later".into(), Tint::Amber, true, &[note(2), note(4)]);
    s.active = Some(note(1));
}

/// A capture of a group being named.
pub fn naming_scene(s: &mut State) {
    scene(s);
    let id = s.tab_groups()[0].look.id;
    let mut edit = TextEdit::new("Garden");
    edit.set_selection(0, edit.text.len());
    edit.focused = true;
    s.groups.naming = Some((id, edit));
}
