//! Changing between Normal, Side-by-side and Source view, as `useEditorPanes` and the
//! `.editor-panes` rules do: the panes slide to their new places while what is in them blinks
//! out and back, which hides the text reflowing to its new width.

use std::cell::Cell;
use std::time::Duration;

use hibi_theme::motion;
use rune::{Anim, Curve, Easing, El, Live, Spring, col};

use crate::panes::{Pane, Part, Side, View};
use crate::ui;

/// The content is gone a quarter of the way through `--motion-feedback`, and back from
/// five eighths of the way.
const HIDDEN_AT: f32 = motion::FEEDBACK_MS * 0.25;
const SHOWN_AT: f32 = motion::FEEDBACK_MS * 0.625;

struct Page {
    /// Where the page's panes were drawn.
    rect: Live<[f32; 4]>,
    opacity: Live<f32>,
    /// How far each pane, by [`Part`], still is from where it is going.
    slide: [Live<[f32; 2]>; 2],
}

impl Default for Page {
    fn default() -> Self {
        Self {
            rect: Live::new([0.0; 4]),
            opacity: Live::new(1.0),
            slide: [Live::new([0.0; 2]), Live::new([0.0; 2])],
        }
    }
}

#[derive(Default)]
pub struct ViewMotion {
    pages: [Page; 2],
    /// Whether the system asked for less motion when the panes were last drawn.
    pub reduced: Cell<bool>,
}

/// Where Electron's source pane starts, as part of the page's width. It waits off the left.
fn source_at(view: View) -> f32 {
    if view == View::Normal { -0.5 } else { 0.0 }
}

/// Where Electron's formatted pane starts. In Source view it waits off the right.
fn formatted_at(view: View) -> f32 {
    match view {
        View::Normal => 0.0,
        View::Beside => 0.5,
        View::Source => 1.0,
    }
}

impl ViewMotion {
    /// Starts the panes of `side` on their way from view `from` to view `to`.
    pub fn change(&self, side: Side, from: View, to: View) {
        let page = &self.pages[side as usize];
        let width = page.rect.get()[2];
        if from == to || self.reduced.get() || width <= 0.0 {
            return;
        }
        // Source view shows its text in the main pane, which stands for Electron's source pane.
        let main = if to == View::Source {
            source_at(from)
        } else {
            formatted_at(from) - formatted_at(to)
        };
        let source = if to == View::Beside {
            source_at(from)
        } else {
            0.0
        };
        for (slide, part) in page.slide.iter().zip([main, source]) {
            // Jumps there, then eases home.
            slide.pulse([part * width, 0.0], [0.0; 2], Duration::from_millis(1));
        }
        page.opacity
            .pulse(0.0, 1.0, Duration::from_secs_f32(SHOWN_AT / 1000.0));
    }

    /// The box holding a page's panes.
    pub fn page(&self, side: Side, panes: El) -> El {
        let page = &self.pages[side as usize];
        let fade = |ms: f32| Curve::tween(ms / 1000.0, Easing::LINEAR);
        panes
            .drawn_rect_into(&page.rect)
            .clip_x()
            .live_opacity(
                page.opacity
                    .smooth_with(fade(HIDDEN_AT))
                    .rest_with(fade(motion::FEEDBACK_MS - SHOWN_AT)),
            )
    }

    /// A pane's column.
    pub fn pane(&self, pane: Pane, column: El) -> El {
        let slide = &self.pages[pane.side as usize].slide[usize::from(pane.part == Part::Source)];
        // Rune's own motion for a box that moved would spring past its place.
        column.motion(Spring::NONE).live_offset(
            slide
                .smooth_with(Anim::INSTANT)
                .rest_with(ui::ease_out(motion::PANE_MS)),
        )
    }

    /// The source pane's place, which stays mounted when empty: a box only slides if it was
    /// there when the view changed.
    pub fn source_slot(&self, side: Side, column: Option<El>) -> El {
        let slot = col().key("source-slot").h_full().min_w(0.0);
        let slot = match column {
            Some(column) => slot.grow(1.0).flex_basis(0.0).child(column),
            None => slot,
        };
        let part = Part::Source;
        self.pane(Pane { side, part }, slot)
    }
}
