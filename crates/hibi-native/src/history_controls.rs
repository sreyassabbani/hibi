//! The footer's two choices, each a segmented control of icons: what the preview compares, and
//! how it shows that. Neither changes the other. Drawn as Rune Kit's segmented control, at the
//! footer's size and with Hibi's tooltips, on its headless primitive.

use rune::{El, Icon, Shadow, Tx, el, icon, row};
use rune_headless::{Segmented, SegmentedItem};
use rune_kit::Kit;

use super::{Panel, preview::refresh, tips};
use crate::history_timeline::Mode as Compare;
use crate::history_view::Show;
use crate::{State, icons, ui};

/// The height of the controls and of Restore.
const HEIGHT: f32 = 24.0;
/// The room around the thumb, inside the track.
const INSET: f32 = 2.0;
const SEGMENT: f32 = 28.0;
const INNER: f32 = HEIGHT - 2.0 * INSET;

/// One segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Consecutive,
    Net,
    Rendered,
    Source,
}

impl Choice {
    /// The segment's key, name, icon and the icon's size. The sizes even out what each draws.
    pub(super) fn button(self) -> (&'static str, &'static str, &'static Icon, f32) {
        match self {
            Self::Consecutive => (
                "history-show-this-edit",
                "Consecutive diff",
                &icons::SMALL_DELTA,
                16.0,
            ),
            Self::Net => (
                "history-show-since-then",
                "Net diff",
                &icons::TRIANGLE,
                13.0,
            ),
            Self::Rendered => ("history-show-rendered", "Rendered", &icons::FILE_TEXT, 14.0),
            Self::Source => ("history-show-source", "Source", &icons::CODE, 15.0),
        }
    }
}

/// How the preview shows the span: as chosen, or as source for a note with nothing to render.
pub(super) fn shown(s: &State, panel: &Panel) -> Show {
    if s.notes[panel.note].is_formatted() {
        s.history.show
    } else {
        Show::Source
    }
}

pub(super) fn choose(s: &mut State, choice: Choice, tx: Option<&mut Tx>) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    match choice {
        Choice::Consecutive | Choice::Net => {
            // Asking what changed in one row ends a comparison of two.
            panel.second = None;
            s.history.compare = if choice == Choice::Net {
                Compare::SinceThen
            } else {
                Compare::ThisEdit
            };
        }
        Choice::Rendered => s.history.show = Show::Rendered,
        Choice::Source => s.history.show = Show::Source,
    }
    refresh(s, tx);
}

/// Whether `tx`'s keyboard is on one of the footer's or header's segmented controls, whose
/// arrows are theirs.
pub(super) fn focused(tx: &Tx) -> bool {
    ["history-compare", "history-show", "history-mode"]
        .iter()
        .any(|key| tx.focus_within(*key))
}

/// The two controls, side by side.
pub(super) fn view(s: &State, panel: &Panel, k: &Kit) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    // Two rows compared are neither one's edit nor what came since.
    let comparing = panel.second.is_some();
    let compare = panel.second.is_none().then(|| match s.history.compare {
        Compare::ThisEdit => Choice::Consecutive,
        Compare::SinceThen => Choice::Net,
    });
    let group = |key, label, choices: [Choice; 2], chosen| {
        control(
            key,
            ui::case(lower, label),
            choices,
            chosen,
            comparing,
            lower,
            k,
        )
    };
    let show = s.notes[panel.note].is_formatted().then(|| {
        let chosen = match shown(s, panel) {
            Show::Rendered => Choice::Rendered,
            Show::Source => Choice::Source,
        };
        group(
            "history-show",
            "Show as",
            [Choice::Rendered, Choice::Source],
            Some(chosen),
        )
    });
    // Keyed: what stands before it in the footer comes and goes, and focus must stay.
    row()
        .key("history-controls")
        .gap(6.0)
        .center_y()
        .child(group(
            "history-compare",
            "Compare with",
            [Choice::Consecutive, Choice::Net],
            compare,
        ))
        .children(show)
}

fn ring(color: rune::Color) -> Shadow {
    Shadow {
        spread: 0.5,
        color,
        ..Shadow::default()
    }
}

fn control(
    key: &'static str,
    label: String,
    choices: [Choice; 2],
    chosen: Option<Choice>,
    comparing: bool,
    lower: bool,
    k: &Kit,
) -> El {
    let radius = k.radius.md;
    // The thumb stands above its track: the page's colour where that is the lighter of the two,
    // as in a light theme, and the selection's fill where it isn't.
    let raised = if k.c.bg_base.luminance() > 0.5 {
        k.c.bg_base
    } else {
        k.c.pressed
    };
    let at = choices.iter().position(|&choice| chosen == Some(choice));
    let mut track = row()
        .key(key)
        .h(HEIGHT)
        .w(SEGMENT * 2.0 + INSET * 2.0)
        .padding(INSET)
        .radius(radius)
        .fill(k.c.layer_01)
        .box_shadow(ring(k.c.border_base));
    if let Some(at) = at {
        track = track.child(
            el().key(format!("{key}-thumb"))
                .size(SEGMENT, INNER)
                .absolute(INSET + SEGMENT * at as f32, INSET)
                .radius(radius - INSET)
                .fill(raised)
                .box_shadow(ring(k.c.border_strong))
                .frame_motion(ui::glide())
                .a11y_hidden()
                .inert(),
        );
    }
    let items = choices.map(|choice| {
        let (id, name, glyph, size) = choice.button();
        let on = chosen == Some(choice);
        let mut segment = row()
            .key(id)
            .size(SEGMENT, INNER)
            .center()
            .radius(radius - INSET)
            .preserve_focus_on_press(true)
            .child(
                icon(glyph, size)
                    .color(if on { k.c.text_base } else { k.c.text_muted })
                    .a11y_hidden(),
            );
        if !on {
            segment = k.interactive_with(segment, k.c.hover, k.c.pressed);
        }
        let segment = k.focus_ring(segment, 2.0, -2.0);
        SegmentedItem::new(id, ui::case(lower, name))
            .description(tips::description(choice, comparing, lower))
            .visual(tips::explain(segment, choice))
            .on_select_tx(move |s: &mut State, tx: &mut Tx| choose(s, choice, Some(tx)))
    });
    Segmented::new(key)
        .label(label)
        .selected_opt(at)
        .container(track)
        .items(items)
        .build()
}
