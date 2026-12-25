//! How tabs move in the strip.
//!
//! A new tab wipes open from its left edge and closes the other way. A tab from a link slides out
//! from behind the tab before it, next to the note it came from. ⌘⇧ click opens one without
//! leaving that note, and a line sweeps under it. The other tabs and the new-tab button move on
//! the same spring as the arriving tab, so they never run into each other. Between tabs that are
//! already there, one selection tint glides, as the highlight does in the sidebar.

use hibi_theme::Colors;
use rune::{Edge, El, Spring, SpringPair, Transition, Tx, WakeKey, el};

use crate::session::{State, Tab};
use crate::{color, ui};

/// Critically damped, so nothing overshoots. Leaving is a little quicker than arriving.
pub const ENTER: Spring = Spring::new(0.25, 0.0);
const EXIT: Spring = Spring::new(0.2, 0.0);
/// The line under a tab opened behind is there to be noticed, so it takes its time.
const SWEEP: Spring = Spring::new(0.4, 0.0);
const SWEEP_SECONDS: f64 = 0.55;
/// Until a new tab has arrived, the tint stays with it instead of gliding in from outside.
const ARRIVE_SECONDS: f64 = 0.3;
/// Long enough to be a later frame than the press, too short to feel.
const NEXT_FRAME_SECONDS: f64 = 0.012;
const WAKE: WakeKey = WakeKey::new(0x4849_544d);

#[derive(Default)]
pub struct Motion {
    /// Set while a ⌘ click on a link is being handled: whether ⇧ was held too.
    pub click: Option<bool>,
    /// A clicked link waiting for the frame after its press, whether it opens behind, and when.
    pending: Option<(String, bool, Option<f64>)>,
    /// Which tab each tab from a link came from.
    parents: Vec<(Tab, Tab)>,
    /// Tabs that have finished arriving.
    arrived: Vec<Tab>,
    /// Tabs still arriving, and when they have. The poll sets the time.
    arriving: Vec<(Tab, Option<f64>)>,
    /// Whether the strip has been drawn. The tabs it opens with don't arrive.
    drawn: bool,
    /// Tabs opened behind that have their line, and when it goes.
    lines: Vec<(Tab, Option<f64>)>,
}

/// Opens the link in the current note, by click or by key.
///
/// A clicked one waits a frame. Rune shows the whole frame of a press that focuses the editor at
/// once, so a tab opened in it would jump into place.
pub fn open_link(s: &mut State, target: &str, tx: &mut Tx) {
    match s.motion.click.take() {
        Some(behind) => {
            // The press's clock reads zero, so the poll sets the time.
            s.motion.pending = Some((target.to_owned(), behind, None));
            tx.wake_at_key(WAKE, 0.0);
        }
        None => open(s, target, false, tx),
    }
}

fn open(s: &mut State, target: &str, behind: bool, tx: &mut Tx) {
    tx.animated();
    let parent = s.active;
    let before = s.tabs.clone();
    if behind {
        s.quietly(tx, |s, tx| s.open_link(target, tx));
    } else {
        s.open_link(target, tx);
    }
    let Some(tab) = s.tabs.iter().copied().find(|tab| !before.contains(tab)) else {
        return;
    };
    // A blank tab it took over is gone, and there is nothing to sit next to.
    if let Some(parent) = parent.filter(|parent| s.tabs.contains(parent)) {
        follow_parent(s, tab, parent);
    }
    if behind {
        s.motion.lines.push((tab, None));
    }
}

/// Puts `tab` after `parent` and whatever else came from it.
fn follow_parent(s: &mut State, tab: Tab, parent: Tab) {
    s.motion.parents.retain(|&(child, _)| child != tab);
    let Some(from) = s.tabs.iter().position(|t| *t == tab) else {
        return;
    };
    s.tabs.remove(from);
    let Some(mut to) = s.tabs.iter().position(|t| *t == parent) else {
        s.tabs.insert(from, tab);
        return;
    };
    to += 1;
    while s
        .tabs
        .get(to)
        .is_some_and(|next| s.motion.parents.contains(&(*next, parent)))
    {
        to += 1;
    }
    s.tabs.insert(to, tab);
    s.motion.parents.push((tab, parent));
    s.follow_group(tab, parent);
    s.order_pinned();
}

/// Opens a waiting link and keeps the time of the effects.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some((_, _, due @ None)) = &mut s.motion.pending {
        *due = Some(now + NEXT_FRAME_SECONDS);
        tx.wake_at_key(WAKE, now + NEXT_FRAME_SECONDS);
    }
    let ready = |(_, _, due): &mut (String, bool, Option<f64>)| due.is_some_and(|due| now >= due);
    if let Some((target, behind, _)) = s.motion.pending.take_if(ready) {
        open(s, &target, behind, tx);
        changed = true;
    }
    let motion = &mut s.motion;
    if !motion.drawn && !motion.arriving.is_empty() {
        motion.drawn = true;
        let tabs = motion.arriving.drain(..).map(|(tab, _)| tab);
        motion.arrived.extend(tabs);
        changed = true;
    }
    for (tab, until) in &mut motion.arriving {
        match *until {
            None => {
                *until = Some(now + ARRIVE_SECONDS);
                tx.wake_at_key(WAKE, now + ARRIVE_SECONDS);
            }
            Some(until) if now >= until => {
                motion.arrived.push(*tab);
                changed = true;
            }
            Some(until) => tx.wake_at_key(WAKE, until),
        }
    }
    motion
        .arriving
        .retain(|(tab, _)| !motion.arrived.contains(tab));
    let lines = motion.lines.len();
    motion.lines.retain_mut(|(_, until)| match *until {
        None => {
            *until = Some(now + SWEEP_SECONDS);
            tx.wake_at_key(WAKE, now + SWEEP_SECONDS);
            true
        }
        Some(until) => {
            if now < until {
                tx.wake_at_key(WAKE, until);
            }
            now < until
        }
    });
    changed || lines != motion.lines.len()
}

/// Marks `tabs` as already arrived so expanding a folded group animates them as one unit
/// instead of running separate staggered arrival transitions.
pub fn mark_arrived(s: &mut State, tabs: &[Tab]) {
    for &tab in tabs {
        if !s.motion.arrived.contains(&tab) {
            s.motion.arrived.push(tab);
        }
        s.motion.arriving.retain(|(t, _)| *t != tab);
    }
}

/// A tab of the strip, after the strip and the page have styled it. `corners` are its own.
pub fn tab(s: &State, tab: Tab, slot: El, theme: &Colors, corners: [f32; 4]) -> El {
    // A selection fills each of its tabs, the one on screen too.
    let selected = s.active == Some(tab) && !s.is_tab_picked(tab);
    let arrived = s.motion.arrived.contains(&tab);
    let linked = s.motion.parents.iter().any(|&(child, _)| child == tab);
    let enter = if linked {
        // Full width, from behind the tab before it.
        Transition::move_edge(Edge::Leading)
    } else {
        Transition::reveal(Edge::Leading)
    };
    let mut slot = follower(slot)
        .transition(enter.springs(SpringPair::new(ENTER, EXIT)).hold_layout())
        .on_unmount(move |s: &mut State, _: &mut Tx| {
            s.motion.arrived.retain(|t| *t != tab);
            s.motion.parents.retain(|&(child, _)| child != tab);
        });
    if linked && !arrived {
        slot = slot.paint_order(-1);
    }
    if !arrived {
        slot = slot.on_mount(move |s: &mut State, tx: &mut Tx| {
            s.motion.arriving.push((tab, None));
            tx.wake_at_key(WAKE, 0.0);
        });
    }
    if selected {
        // The slot keeps the resting fill, and the tint over it is what makes it current.
        for pill in &mut slot.children {
            if pill.key.as_deref() == Some("pill") {
                *pill = std::mem::replace(pill, el()).fill(rune::Color::TRANSPARENT);
            }
        }
        clear_grounds(&mut slot);
        let mut tint = el()
            .key("tab-selection")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .paint_order(-1)
            .corners(corners)
            .fill(ui::tab_tint(theme))
            .transition(Transition::none())
            .a11y_hidden()
            .inert();
        if arrived {
            tint = tint
                .matched("tab-selection")
                .matched_in_place()
                .matched_motion(ui::glide());
            // Above the tabs it passes over. It is see-through, so their titles still show.
            slot = slot.paint_order(1);
        }
        slot = slot.child(tint);
    }
    if s.motion.lines.iter().any(|&(t, _)| t == tab) {
        slot = slot.child(
            el().key("sweep")
                .pin(Some(6.0), None, Some(6.0), Some(0.0))
                .h(2.0)
                .radius(1.0)
                .fill(color(theme.accent))
                .transition(
                    Transition::asymmetric(
                        Transition::reveal(Edge::Leading),
                        Transition::opacity(),
                    )
                    .springs(SpringPair::new(SWEEP, EXIT)),
                )
                .a11y_hidden()
                .inert(),
        );
    }
    slot
}

/// What moves aside for a tab.
pub fn follower(element: El) -> El {
    element.motion(ENTER)
}

/// The paint the strip lays under a tab's close button, which would hide the tint.
fn clear_grounds(element: &mut El) {
    for child in &mut element.children {
        clear_grounds(child);
        let key = child.key.as_deref();
        if key.is_some_and(|key| key.starts_with("ground") || key == "status") {
            *child = std::mem::replace(child, el()).fill(rune::Color::TRANSPARENT);
        }
    }
}

/// A note full of links, with another tab after it, for trying the motion of links.
pub fn scene(s: &mut State) {
    for (name, source) in [
        (
            "Index.md",
            "# Index\n\n[[Garden plan]]\n\n[[Recipes]]\n\n[[Packing list]]\n",
        ),
        ("Journal.md", "# Journal\n"),
        ("Garden plan.md", "# Garden plan\n\nBeans by the fence.\n"),
        ("Recipes.md", "# Recipes\n"),
        ("Packing list.md", "# Packing list\n"),
    ] {
        s.add(name.into(), crate::session::Origin::Sample, source.into());
    }
    s.tabs.truncate(2);
    s.active = Some(Tab::Note(0));
}
