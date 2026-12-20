//! The box Helix shows while a command waits for its next key.
use hibi_theme::{Colors, metrics, type_scale};
use rune::{Cx, El, TextStyle, col, row, text};
use rune_kit::{Kit, Placement, popover};

use super::Mode;
use crate::prefs::Keybindings;
use crate::session::State;
use crate::{SANS, UI, color};

type Hints = (&'static str, &'static [(&'static str, &'static str)]);

const PAIRS: &[(&str, &str)] = &[
    ("( )", "Parentheses"),
    ("[ ]", "Brackets"),
    ("{ }", "Braces"),
    ("< >", "Angle brackets"),
    ("\" ' `", "Quotes"),
    ("any", "That character"),
];

const OBJECTS: &[(&str, &str)] = &[
    ("w", "Word"),
    ("W", "WORD"),
    ("p", "Paragraph"),
    ("( [ { <", "Pair"),
    ("\" ' `", "Quotes"),
    ("m", "Closest pair"),
];

/// What can follow the keys typed so far.
fn after(pending: &str) -> Option<Hints> {
    Some(match pending {
        "g" => (
            "Goto",
            &[
                ("g", "First line, or line number"),
                ("e", "Last line"),
                ("h", "Line start"),
                ("l", "Line end"),
                ("s", "First non-blank"),
                ("|", "Column number"),
                ("t c b", "Top, middle, bottom of view"),
                ("j k", "Line down, up"),
                ("n", "Next tab"),
                ("p", "Previous tab"),
                ("a", "Last tab"),
            ],
        ),
        "m" => (
            "Match",
            &[
                ("m", "Matching bracket"),
                ("s", "Surround add"),
                ("r", "Surround replace"),
                ("d", "Surround delete"),
                ("a", "Select around"),
                ("i", "Select inside"),
            ],
        ),
        "ms" => ("Surround with", PAIRS),
        "md" => ("Delete surrounding", PAIRS),
        "mr" => ("Replace surrounding", PAIRS),
        "ma" => ("Around", OBJECTS),
        "mi" => ("Inside", OBJECTS),
        " " => (
            "Space",
            &[
                ("f", "Quick open"),
                ("/", "Search workspace"),
                ("?", "Command palette"),
                ("s", "Outline"),
                ("e", "Files"),
                ("y", "Copy to clipboard"),
                ("p", "Paste after"),
                ("P", "Paste before"),
                ("R", "Replace with clipboard"),
            ],
        ),
        "z" => (
            "View",
            &[("t", "Line to top"), ("z", "Center line"), ("b", "Line to bottom")],
        ),
        "[" => (
            "Previous",
            &[("p", "Paragraph"), ("␣", "Add line above")],
        ),
        "]" => ("Next", &[("p", "Paragraph"), ("␣", "Add line below")]),
        _ if pending.starts_with("mr") => ("Replace with", PAIRS),
        _ => return None,
    })
}

pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, kit: &Kit, overlays: &mut Vec<El>) {
    if s.ui.prefs.editor.keys != Keybindings::Helix || s.ui.open {
        return;
    }
    let Some(i) = s.active_note().filter(|&i| s.notes[i].edit.focused) else {
        return;
    };
    let buffer = &s.notes[i].helix;
    if buffer.mode == Some(Mode::Insert) {
        return;
    }
    let Some((title, keys)) = after(&buffer.pending) else {
        return;
    };
    let mono = TextStyle::new(type_scale::SM, 500.0)
        .family(rune::Family::Named(type_scale::FONT_MONO))
        .lh(18.0);
    let rows = keys.iter().map(|&(key, does)| {
        row()
            .w_full()
            .gap(metrics::SPACE_3)
            .child(
                text(key)
                    .font(mono)
                    .color(color(theme.accent))
                    .w(64.0),
            )
            .child(text(does).font(UI).color(color(theme.ink)))
    });
    let heading = TextStyle::new(type_scale::SM, 500.0).family(SANS).lh(18.0);
    let box_ = col()
        .key("helix-hints")
        .role("status")
        .label(title)
        .w(280.0)
        .px(metrics::SPACE_3)
        .py(metrics::SPACE_2)
        .gap(2.0)
        .child(text(title).font(heading).color(color(theme.muted)))
        .children(rows);
    let box_ = popover::raised(kit, box_, metrics::RADIUS_POPOVER);
    // The pane's bottom right corner.
    let Some([x, y, w, h]) = cx.layout(s.pane().scroller()) else {
        return;
    };
    let corner = [x + w - metrics::SPACE_3, y + h - metrics::SPACE_2, 0.0, 0.0];
    overlays.push(popover::anchored_rect(
        kit,
        box_,
        corner,
        Placement::TopEnd,
        0.0,
    ));
}
