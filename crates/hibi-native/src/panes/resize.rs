//! The divider between two notes. The one-pixel line keeps its layout width while the
//! transparent handle extends into both columns.
use hibi_theme::Colors;
use rune::{Cursor, Drag, El, Key, Mods, Phase, Tx, el};

use crate::{State, color};

const MIN: f32 = 160.0;

pub(super) fn bounds(width: f32) -> (f32, f32) {
    let min = (MIN / width.max(1.0)).min(0.5);
    (min, 1.0 - min)
}

fn set(s: &mut State, ratio: f32, width: f32) {
    let (min, max) = bounds(width);
    if let Some(split) = &mut s.panes.split {
        split.ratio = (ratio.clamp(min, max) * 1000.0).round() as u16;
    }
}

pub(super) fn handle(s: &State, theme: &Colors) -> El {
    let left = s.panes.side_rects.0[0].get()[2];
    let right = s.panes.side_rects.0[1].get()[2];
    let width = (left + right).max(1.0);
    let active = s.panes.resizing || s.panes.resize_hovered || s.panes.resize_focused;
    let line = super::line(s, theme).key("split-divider");
    line.child(
        el().key("split-resizer")
            .role("splitter")
            .label("Resize split panes")
            .help("Drag to resize. Double-click to reset.")
            .focusable(true)
            .absolute(-5.0, 0.0)
            .w(11.0)
            .h_full()
            .cursor(Cursor::ResizeEw)
            .on_hover_change(|s: &mut State, inside, _| s.panes.resize_hovered = inside)
            .on_focus_change(|s: &mut State, focused, _| s.panes.resize_focused = focused)
            .on_double_press(move |s: &mut State, _: &mut Tx| set(s, 0.5, width))
            .on_drag(
                move |s: &mut State, drag: &mut Drag, _: &mut Tx| match drag.phase {
                    Phase::Down => {
                        drag.data = left / width;
                        s.panes.resizing = true;
                    }
                    Phase::Move if s.panes.resizing => set(s, drag.data + drag.dx / width, width),
                    Phase::Up if s.panes.resizing => {
                        if drag.cancelled() {
                            set(s, drag.data, width);
                        }
                        s.panes.resizing = false;
                        s.remember_tabs(false);
                    }
                    _ => {}
                },
            )
            .on_key(move |s: &mut State, event, _| {
                if event.mods.cmd || event.mods.ctrl || event.mods.alt {
                    return false;
                }
                let current = s
                    .panes
                    .split
                    .map_or(0.5, |split| split.ratio as f32 / 1000.0);
                let step = if event.mods.shift { 24.0 } else { 8.0 } / width;
                let (min, max) = bounds(width);
                let next = match event.key {
                    Key::Left => current - step,
                    Key::Right => current + step,
                    Key::Home if event.mods == Mods::NONE => min,
                    Key::End if event.mods == Mods::NONE => max,
                    Key::Enter if event.mods == Mods::NONE => 0.5,
                    _ => return false,
                };
                set(s, next, width);
                true
            })
            .children(active.then(|| {
                el().absolute(5.0, 0.0)
                    .w(1.0)
                    .h_full()
                    .fill(color(theme.accent))
                    .a11y_hidden()
            })),
    )
}
