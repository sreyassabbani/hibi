//! A button with more to it: the action, and a chevron joined at its right, as one control.
//! Rune Kit has no split button, so its two halves are Rune Kit buttons inside one outline.

use hibi_theme::{Colors, metrics};
use rune::{El, el, row};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit};

use crate::color;

const BORDER: f32 = 1.0;
/// The chevron's half.
const MORE_WIDTH: f32 = 28.0;

/// `main` and `more` come wired up. Each keeps its own hover and press, inside a shared border
/// and radius with a hairline between.
pub fn split_button(key: &str, main: Button, more: IconButton, theme: &Colors, k: &Kit) -> El {
    let inner = metrics::RADIUS_CONTROL - BORDER;
    let line = color(theme.border);
    let main = main
        .variant(ButtonVariant::Ghost)
        .build(k)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .corners([inner, 0.0, 0.0, inner]);
    let more = more
        .variant(IconButtonVariant::GhostMuted)
        .size_px(MORE_WIDTH, metrics::CONTROL_HEIGHT - 2.0 * BORDER)
        .build(k)
        .corners([0.0, inner, inner, 0.0]);
    row()
        .key(key.to_owned())
        .role("group")
        .w_full()
        .h(metrics::CONTROL_HEIGHT)
        .padding(BORDER)
        .radius(metrics::RADIUS_CONTROL)
        .fill(color(theme.background))
        .border(BORDER, line)
        .child(main)
        .child(el().w(BORDER).h_full().fill(line).a11y_hidden())
        .child(more)
}
