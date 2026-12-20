//! Dragging a tab off the strip onto the right half of the page shows it beside the tab on
//! screen, as Split right does (`TabSplitDrop.tsx`). Rune Kit's tab strip owns the gesture:
//! dragging along the strip still reorders, and Escape puts the tab back.

use hibi_theme::{Colors, metrics};
use rune::{El, Live, Tx, col, text};
use rune_kit::shell::{TabStrip, TabTearMove, TabTearOut, TearOutSpec};

use crate::session::{State, Tab};
use crate::{UI, color};

/// Points down from the press at which a tab leaves the strip. It puts a pointer anywhere below
/// the title bar outside it, with room for a hand that wobbles while reordering.
const DETACH: f32 = 22.0;
const REATTACH: f32 = 18.0;

pub struct SplitDrag {
    /// Where the page was drawn, in window points.
    pub page: Live<[f32; 4]>,
    /// The tab torn off the strip, and where the pointer has it.
    torn: Option<(Tab, [f32; 2])>,
}

impl Default for SplitDrag {
    fn default() -> Self {
        Self {
            page: Live::new([0.0; 4]),
            torn: None,
        }
    }
}

/// Lets the strip's tabs be dragged off it.
pub fn strip(strip: TabStrip<'_, State>) -> TabStrip<'_, State> {
    strip
        .tear_out(Some(TearOutSpec {
            detach_distance: DETACH,
            reattach_distance: REATTACH,
            // The only tab can show beside itself.
            lone: true,
        }))
        .on_tear_move(moved)
        .on_tear_out(dropped)
        // A drag leaves the selection, so the tab on screen is still the left side of a split.
        .select_on_drag_start(false)
}

fn tab(s: &State, key: &str) -> Option<Tab> {
    s.tabs.iter().copied().find(|tab| tab.key() == key)
}

/// Whether the right half of the page takes `tab` with the pointer at `point`.
fn takes(s: &State, tab: Tab, [px, py]: [f32; 2]) -> bool {
    let [x, y, w, h] = s.panes.drag.page.get();
    !s.ui.open
        && !s.modal()
        && !matches!(tab, Tab::Blank(_))
        && matches!(s.active, Some(Tab::Note(_) | Tab::Other(_)))
        && (x + w / 2.0..x + w).contains(&px)
        && (y..y + h).contains(&py)
}

fn moved(s: &mut State, at: TabTearMove, _: &mut Tx) {
    s.panes.drag.torn = tab(s, &at.id).map(|tab| (tab, at.window_point));
}

fn dropped(s: &mut State, out: TabTearOut, tx: &mut Tx) {
    s.panes.drag.torn = None;
    if let (Some(tab), Some(point)) = (tab(s, &out.id), out.window_point)
        && takes(s, tab, point)
    {
        s.split_right(tab, tx);
    }
}

/// The outline over the right half of the page while a tab would drop there.
pub fn preview(s: &State, theme: &Colors) -> Option<El> {
    // The strip forgets a cancelled or finished drag, which hides this.
    let (tab, point) = s.panes.drag.torn.filter(|_| s.drag.torn_out())?;
    if !takes(s, tab, point) {
        return None;
    }
    let width = s.panes.drag.page.get()[2];
    let accent = color(theme.accent);
    Some(
        col()
            .key("split-drop")
            .pin(Some(width / 2.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .radius(metrics::RADIUS_CONTROL)
            .fill(accent.alpha(0.12))
            .border(2.0, accent)
            .a11y_hidden()
            .child(
                text("Split right")
                    .key("split-drop-label")
                    .font(UI)
                    .color(accent),
            ),
    )
}
