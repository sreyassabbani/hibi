//! The footer's choice of how to show a version, formatted or as source: a segmented control of
//! icons. Drawn as Rune Kit's segmented control, at the footer's size and with Hibi's tooltips,
//! on its headless primitive.

use rune::{El, Icon, Shadow, Tx, el, icon, row};
use rune_headless::{Segmented, SegmentedItem};
use rune_kit::Kit;

use super::{Panel, preview::refresh, tips};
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
    Rendered,
    Source,
}

impl Choice {
    /// The segment's key, name, icon and the icon's size. The sizes even out what each draws.
    pub(super) fn button(self) -> (&'static str, &'static str, &'static Icon, f32) {
        match self {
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
    if s.history.panel.is_none() {
        return;
    }
    s.history.show = match choice {
        Choice::Rendered => Show::Rendered,
        Choice::Source => Show::Source,
    };
    refresh(s, tx);
}

/// Whether `tx`'s keyboard is on one of the footer's or header's segmented controls, whose
/// arrows are theirs.
pub(super) fn focused(tx: &Tx) -> bool {
    ["history-show", "history-mode"]
        .iter()
        .any(|key| tx.focus_within(*key))
}

/// The control, for a note that can be rendered.
pub(super) fn view(s: &State, panel: &Panel, k: &Kit) -> Option<El> {
    let lower = s.ui.prefs.lowercase_ui;
    s.notes[panel.note].is_formatted().then(|| {
        let chosen = match shown(s, panel) {
            Show::Rendered => Choice::Rendered,
            Show::Source => Choice::Source,
        };
        control(chosen, lower, k)
    })
}

fn ring(color: rune::Color) -> Shadow {
    Shadow {
        spread: 0.5,
        color,
        ..Shadow::default()
    }
}

fn control(chosen: Choice, lower: bool, k: &Kit) -> El {
    let key = "history-show";
    let choices = [Choice::Rendered, Choice::Source];
    let radius = k.radius.md;
    // The thumb stands above its track: the page's colour where that is the lighter of the two,
    // as in a light theme, and the selection's fill where it isn't.
    let raised = if k.c.bg_base.luminance() > 0.5 {
        k.c.bg_base
    } else {
        k.c.pressed
    };
    let at = choices.iter().position(|&choice| chosen == choice);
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
        let on = chosen == choice;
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
            .description(tips::description(choice, lower))
            .visual(tips::explain(segment, choice))
            .on_select_tx(move |s: &mut State, tx: &mut Tx| choose(s, choice, Some(tx)))
    });
    Segmented::new(key)
        .label(ui::case(lower, "Show as"))
        .selected_opt(at)
        .container(track)
        .items(items)
        .build()
}
