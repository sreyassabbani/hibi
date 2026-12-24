//! Which part of a long note is drawn in full.
//!
//! Rune takes a text field's decorations whole on every build, and each widget added makes it
//! walk the field's text again, so a long note costs widgets × bytes per key. Away from what
//! shows and from the caret, a long note therefore keeps only what moves text: concealed
//! syntax and the sizes, weights and faces that decide wrapping. Its block gaps and widgets
//! are added up into a few spacers of the same height, so nothing near the window moves and
//! the column stays as long.

use std::cell::{Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use rune::Tx;

use crate::session::State;

/// Notes shorter than this are drawn whole.
const LONG: usize = 12_000;
/// Text drawn in full before and after what shows. A screen holds about 2,000 bytes.
const MARGIN: usize = 2_400;
/// Text drawn in full around the caret and the anchor, so that arrow keys and jumps land on
/// measured lines.
const CARET: usize = 1_200;

/// Whether a note of `len` bytes is long enough to draw only in part.
pub fn long(len: usize) -> bool {
    len >= LONG
}

/// The byte ranges of one note that are drawn in full.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    ranges: Vec<Range<usize>>,
    /// The width of the field they are drawn in, or 0 before it has been laid out.
    width: f32,
    /// What the widgets with a known height draw.
    measured: Rc<HashSet<u64>>,
    /// Whether this build follows an edit or a move of the caret, rather than a change of layout.
    typed: bool,
}

impl Window {
    pub fn everything() -> Self {
        Self {
            ranges: vec![Range {
                start: 0,
                end: usize::MAX,
            }],
            width: 0.0,
            measured: Rc::default(),
            typed: false,
        }
    }

    fn new(
        len: usize,
        seen: Option<&Range<usize>>,
        anchor: usize,
        focus: usize,
        width: f32,
        measured: impl FnOnce() -> HashSet<u64>,
    ) -> Self {
        if !long(len) {
            return Self::everything();
        }
        let around = |range: &Range<usize>, by: usize| {
            range.start.saturating_sub(by)..range.end.saturating_add(by)
        };
        // Before the first layout, assume the top of the note shows.
        let shown = seen.map_or(0..MARGIN, Clone::clone);
        Self {
            ranges: vec![
                around(&shown, MARGIN),
                around(&(anchor..anchor), CARET),
                around(&(focus..focus), CARET),
            ],
            width,
            measured: Rc::new(measured()),
            typed: false,
        }
    }

    pub fn is_everything(&self) -> bool {
        self.ranges.first().is_some_and(|r| r.end == usize::MAX)
    }

    /// Whether any of `range` is drawn in full.
    pub fn touches(&self, range: Range<usize>) -> bool {
        self.ranges
            .iter()
            .any(|r| range.start <= r.end && range.end >= r.start)
    }

    /// Whether a top-level line of `text` at `size` points can't wrap in the field, so
    /// tracking, which only narrows it, can be left off it.
    ///
    /// No ASCII glyph of the editor's face is 1.2em wide, at any weight, and hidden syntax
    /// only shortens a line. Text outside ASCII may be drawn by any font, a `$` may start a
    /// formula of any width, and a tab is wider than a glyph, so those are never certain.
    pub fn one_line(&self, text: &str, size: f32) -> bool {
        // The margin covers the field's padding and the chips around inline code.
        text.bytes()
            .all(|b| b.is_ascii() && !matches!(b, b'$' | b'\t'))
            && text.len() as f32 * size * 1.2 + 64.0 <= self.width
    }

    /// Whether a widget drawing `drawn` under byte `at` is only space in a spacer here, so
    /// it needn't be built.
    pub fn spaces(&self, at: usize, drawn: u64) -> bool {
        !self.holds(at) && self.measured.contains(&drawn)
    }

    pub fn holds(&self, at: usize) -> bool {
        self.touches(at..at)
    }

    /// Whether widgets may take the heights they were last laid out at. A resize or a moving
    /// sidebar changes heights without an edit, so those builds measure again.
    pub fn typed(&self) -> bool {
        self.typed
    }
}

/// What one formatted pane last showed and measured.
#[derive(Default)]
pub struct Viewport {
    /// The buffer this describes. Another note starts over.
    model: u64,
    /// The bytes that were on screen.
    seen: Option<Range<usize>>,
    width: f32,
    /// Heights of widgets that have been laid out, by what they draw, and when.
    heights: HashMap<u64, (f32, f64)>,
    /// What was drawn at two heights at once, such as two widgets alike in different places.
    /// Neither height can be trusted for either.
    uneven: HashSet<u64>,
    /// The revision, anchor and focus of the last build.
    built: (u64, usize, usize),
    /// The heights merged into each spacer of the last build, in order: the byte each belongs
    /// under, and how tall it is. The spacer sits under the first.
    spacers: Vec<Vec<(usize, f32)>>,
}

impl Viewport {
    fn of(&mut self, model: u64) {
        if self.model != model {
            *self = Self {
                model,
                width: self.width,
                ..Self::default()
            };
        }
    }

    /// Records what now shows. Returns whether that is near enough an edge of what is drawn
    /// in full to draw again.
    fn saw(&mut self, shown: Range<usize>) -> bool {
        let slack = MARGIN / 2;
        let drawn = self.seen.as_ref().map_or(0..MARGIN, Clone::clone);
        if shown.start + slack >= drawn.start && shown.end <= drawn.end + slack {
            return false;
        }
        self.seen = Some(shown);
        true
    }

    pub fn height(&self, id: u64) -> Option<f32> {
        self.heights.get(&id).map(|&(height, _)| height)
    }

    pub fn measured(&mut self, id: u64, height: f32, now: f64) {
        if let Some((was, at)) = self.heights.insert(id, (height, now))
            && at == now
            && (was - height).abs() > 0.5
        {
            self.uneven.insert(id);
        }
    }

    /// The height to lay the widget drawing `id` out at without measuring it first. Rune lays
    /// the whole note out twice for each widget it has to measure.
    pub fn fixed(&self, id: u64) -> Option<f32> {
        self.height(id)
            .filter(|&height| height > 0.0 && !self.uneven.contains(&id))
    }

    /// Notes the field's width and returns whether it changed, which outdates the heights.
    /// Widgets report theirs before the field does, so those from this frame are current.
    fn resized(&mut self, width: f32, now: f64) -> bool {
        let resized = (self.width - width).abs() > 0.5;
        if resized {
            self.width = width;
            self.heights.retain(|_, &mut (_, at)| at == now);
            self.uneven.clear();
        }
        resized
    }

    pub fn set_spacers(&mut self, spacers: Vec<Vec<(usize, f32)>>) {
        self.spacers = spacers;
    }

    /// How far below its laid out position the line holding byte `at` would be, were every
    /// gap in its own place. Negative, and zero for every line drawn in full.
    pub fn shift(&self, at: usize) -> f32 {
        let next = self.spacers.partition_point(|run| run[0].0 < at);
        let Some(run) = next.checked_sub(1).map(|i| &self.spacers[i]) else {
            return 0.0;
        };
        -run.iter()
            .filter(|(under, _)| *under >= at)
            .map(|(_, height)| height)
            .sum::<f32>()
    }
}

/// One for each of the panes a page can hold.
#[derive(Default)]
pub struct Viewports(
    [RefCell<Viewport>; 4],
    /// Draw long notes whole, for tests to compare against.
    #[cfg(test)]
    pub std::cell::Cell<bool>,
);

impl Viewports {
    pub fn pane(&self, pane: usize) -> &RefCell<Viewport> {
        &self.0[pane]
    }

    pub fn get(&self, pane: usize) -> Ref<'_, Viewport> {
        self.0[pane].borrow()
    }

    /// What `pane` should draw in full of note `index`.
    pub fn window(&self, s: &State, pane: usize, index: usize) -> Window {
        let edit = &s.notes[index].edit;
        let mut view = self.0[pane].borrow_mut();
        view.of(edit.model_id());
        #[cfg(test)]
        if self.1.get() {
            return Window::everything();
        }
        let built = (edit.content_revision(), edit.anchor, edit.focus);
        let typed = std::mem::replace(&mut view.built, built) != built;
        let mut window = Window::new(
            edit.text.len(),
            view.seen.as_ref(),
            edit.anchor,
            edit.focus,
            view.width,
            || view.heights.keys().copied().collect(),
        );
        window.typed = typed;
        window
    }
}

/// Finds the bytes showing in the field `editor`, which was laid out at `field` inside a column
/// drawn at `column`, and draws again if they are near the edge of what is drawn in full.
pub fn track(editor: &'static str, pane: usize, field: [f32; 4], column: [f32; 4], tx: &mut Tx) {
    tx.live_only();
    let [x, y, w, h] = field;
    let top = y.max(column[1]) + 1.0;
    let bottom = (y + h).min(column[1] + column[3]) - 1.0;
    if w <= 0.0 || bottom <= top {
        return;
    }
    let middle = x + w / 2.0;
    let now = tx.clock();
    tx.text_offset_at(editor, middle, top, move |_: &mut State, first, tx| {
        // Asking changes nothing. Without this, every keystroke draws the note a second time.
        tx.live_only();
        let Some(first) = first else { return };
        tx.text_offset_at(editor, middle, bottom, move |s: &mut State, last, tx| {
            let mut view = s.viewports.pane(pane).borrow_mut();
            let resized = view.resized(w, now);
            let moved = last.is_some_and(|last| view.saw(first..last.max(first)));
            if !moved && !resized {
                tx.live_only();
            }
        });
    });
}
