//! Resizing the left and right sidebars by dragging or using the keyboard, matching Electron's
//! `useSidebarResize.ts` and `Sidebar.tsx`.

use hibi_theme::{Colors, metrics};
use rune::{Cursor, Cx, Drag, El, Key, KeyEvent, Mods, Phase, Tx, el};

use crate::{State, color};

// The left title bar needs room for the traffic lights and all six buttons, and a seventh for a
// workspace with backups.
pub const LEFT_MIN_WIDTH: f32 = 256.0;
pub const LEFT_MIN_WIDTH_WITH_BACKUPS: f32 = 283.0;
const RIGHT_MIN_WIDTH: f32 = 152.0;
pub const MAX_WIDTH: f32 = 480.0;
/// Dragging this far past the minimum collapses the sidebar.
const COLLAPSE_DISTANCE: f32 = 48.0;
const MIN_EDITOR_WIDTH: f32 = 260.0;
const HANDLE_WIDTH: f32 = 6.0;
const LINE_WIDTH: f32 = 2.0;
const STEP: f32 = 8.0;
const BIG_STEP: f32 = 24.0;
const TOOLTIP: &str = "Drag to resize. Double-click to reset.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Left => "sidebar-resizer",
            Self::Right => "right-sidebar-resizer",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Left => "Resize sidebar",
            Self::Right => "Resize right sidebar",
        }
    }

    fn min_width(self, s: &State) -> f32 {
        match self {
            Self::Left if crate::backups::enabled(s) => LEFT_MIN_WIDTH_WITH_BACKUPS,
            Self::Left => LEFT_MIN_WIDTH,
            Self::Right => RIGHT_MIN_WIDTH,
        }
    }

    const fn direction(self) -> f32 {
        match self {
            Self::Left => 1.0,
            Self::Right => -1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Resize {
    pub dragging: Option<Side>,
    pub hovered: Option<Side>,
    pub focused: Option<Side>,
}

impl Resize {
    pub fn is_active(&self, side: Side) -> bool {
        self.dragging == Some(side) || self.focused == Some(side)
    }
}

fn saved_width(s: &State, side: Side) -> Option<u32> {
    match side {
        Side::Left => s.ui.prefs.sidebar_width,
        Side::Right => s.ui.prefs.right_sidebar_width,
    }
}

fn set_saved_width(s: &mut State, side: Side, width: Option<u32>) {
    match side {
        Side::Left => s.ui.prefs.sidebar_width = width,
        Side::Right => s.ui.prefs.right_sidebar_width = width,
    }
}

/// The widest `side` may be right now without squeezing the editor or the opposite sidebar.
pub fn max_width(s: &State, viewport: f32, side: Side) -> f32 {
    let both = s.sidebar && s.right_sidebar;
    let fraction = if both { 0.35 } else { 0.6 };
    let fraction_width = (viewport * fraction).floor();
    let by_fraction = fraction_width.clamp(side.min_width(s), MAX_WIDTH);
    let other_width = if both {
        let other = match side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
        saved_width(s, other)
            .map_or(metrics::SIDEBAR_WIDTH, |w| w as f32)
            .clamp(
                other.min_width(s),
                fraction_width.clamp(other.min_width(s), MAX_WIDTH),
            )
    } else {
        0.0
    };
    let available = (viewport - other_width - MIN_EDITOR_WIDTH).max(side.min_width(s));
    by_fraction.min(available)
}

/// The rendered width of `side`, clamped to the current window width.
pub fn width(s: &State, cx: &Cx<State>, side: Side) -> f32 {
    // The editor content is absent in Settings and has no layout on first launch.
    let viewport = cx.window_size().0;
    let preferred = saved_width(s, side).map_or(metrics::SIDEBAR_WIDTH, |w| w as f32);
    preferred.clamp(side.min_width(s), max_width(s, viewport, side))
}

fn apply(s: &mut State, side: Side, value: f32, max: f32) {
    let clamped = value.clamp(side.min_width(s), max).round() as u32;
    set_saved_width(s, side, Some(clamped));
}

fn reset(s: &mut State, side: Side) {
    set_saved_width(s, side, None);
    save(s);
}

fn save(s: &mut State) {
    if let Err(err) = s.ui.prefs.save() {
        eprintln!("Hibi: Couldn’t save sidebar width. {err}");
    }
}

fn on_drag(s: &mut State, side: Side, drag: &mut Drag, viewport: f32, tx: &mut Tx) {
    let max = max_width(s, viewport, side);
    match drag.phase {
        Phase::Down => {
            let start = saved_width(s, side)
                .map_or(metrics::SIDEBAR_WIDTH, |w| w as f32)
                .clamp(side.min_width(s), max);
            drag.data = start;
            s.sidebar_resize.dragging = Some(side);
        }
        Phase::Move => {
            if s.sidebar_resize.dragging != Some(side) {
                return;
            }
            let next = drag.data + drag.dx * side.direction();
            apply(s, side, next, max);
        }
        Phase::Up => {
            if s.sidebar_resize.dragging != Some(side) {
                return;
            }
            s.sidebar_resize.dragging = None;
            let collapse = !drag.cancelled()
                && drag.data + drag.dx * side.direction() <= side.min_width(s) - COLLAPSE_DISTANCE;
            if drag.cancelled() || collapse {
                let start = drag.data.clamp(side.min_width(s), max).round() as u32;
                set_saved_width(s, side, Some(start));
            }
            // Keep the divider mounted until pointer release so Rune can end its drag.
            if collapse {
                s.sidebar_resize.hovered = None;
                match side {
                    Side::Left => s.sidebar = false,
                    Side::Right => {
                        s.right_sidebar = false;
                        s.focus_active(tx);
                    }
                }
            }
            save(s);
        }
    }
}

fn on_key(s: &mut State, side: Side, event: &KeyEvent, viewport: f32) -> bool {
    if event.mods.cmd || event.mods.ctrl || event.mods.alt {
        return false;
    }
    let max = max_width(s, viewport, side);
    let current = saved_width(s, side)
        .map_or(metrics::SIDEBAR_WIDTH, |w| w as f32)
        .clamp(side.min_width(s), max);
    let step = if event.mods.shift { BIG_STEP } else { STEP };
    let next = match event.key {
        Key::Left => current - step * side.direction(),
        Key::Right => current + step * side.direction(),
        Key::Home if event.mods == Mods::NONE => side.min_width(s),
        Key::End if event.mods == Mods::NONE => max,
        Key::Enter if event.mods == Mods::NONE => {
            reset(s, side);
            return true;
        }
        _ => return false,
    };
    apply(s, side, next, max);
    save(s);
    true
}

fn indicator(s: &State, theme: &Colors, side: Side) -> Option<El> {
    (s.sidebar_resize.is_active(side) || s.sidebar_resize.hovered == Some(side)).then(|| {
        el().w(LINE_WIDTH)
            .h_full()
            .fill(color(theme.accent).alpha(0.65))
            .a11y_hidden()
    })
}

/// Continues the content divider through the title bar.
pub fn top_line(s: &State, theme: &Colors, side: Side) -> Option<El> {
    indicator(s, theme, side).map(|line| {
        let line = line.key(format!("{}-top", side.key()));
        match side {
            Side::Left => line.pin(None, Some(0.0), Some(0.0), Some(0.0)),
            Side::Right => line.pin(Some(0.0), Some(0.0), None, Some(0.0)),
        }
    })
}

/// The draggable divider flush against the inner edge of `side`'s sidebar slot.
pub fn handle(s: &State, cx: &Cx<State>, theme: &Colors, side: Side, slot_width: f32) -> El {
    let viewport = cx.window_size().0;
    let x = match side {
        Side::Left => (slot_width - HANDLE_WIDTH).max(0.0),
        Side::Right => 0.0,
    };
    let line_x = match side {
        Side::Left => HANDLE_WIDTH - LINE_WIDTH,
        Side::Right => 0.0,
    };
    el().key(side.key())
        .role("splitter")
        .label(side.label())
        .help(TOOLTIP)
        .focusable(true)
        .absolute(x, 0.0)
        .w(HANDLE_WIDTH)
        .h_full()
        .cursor(Cursor::ResizeEw)
        .on_hover_change(move |s: &mut State, inside, _| {
            if inside {
                s.sidebar_resize.hovered = Some(side);
            } else if s.sidebar_resize.hovered == Some(side) {
                s.sidebar_resize.hovered = None;
            }
        })
        .on_focus_change(move |s: &mut State, focused, _| {
            if focused {
                s.sidebar_resize.focused = Some(side);
            } else if s.sidebar_resize.focused == Some(side) {
                s.sidebar_resize.focused = None;
            }
        })
        .on_double_press(move |s: &mut State, _: &mut Tx| reset(s, side))
        .on_drag(move |s: &mut State, drag: &mut Drag, tx: &mut Tx| {
            on_drag(s, side, drag, viewport, tx);
        })
        .on_key(move |s: &mut State, event, _| on_key(s, side, event, viewport))
        .children(indicator(s, theme, side).map(|line| {
            line.key(format!("{}-line", side.key()))
                .absolute(line_x, 0.0)
        }))
}
