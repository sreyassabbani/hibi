//! Settings that only matter while another is on. The two read as one group: the children sit
//! indented under their parent, beside a thin guide, and close up out of the way while it is off, keeping their
//! values. Dividers go between groups, never inside one.

use hibi_theme::{Colors, metrics, motion};
use rune::{El, col, el, row};

use super::{detail_text, row_of};
use crate::{color, ui};

/// How far a child is set in from its parent.
pub(super) const INDENT: f32 = metrics::SPACE_5;

/// A parent row and the rows that only matter while `open`. `under` is the parent's name, by
/// which the children are announced.
pub(crate) fn nested(
    theme: &Colors,
    key: &str,
    under: &str,
    parent: El,
    open: bool,
    children: Vec<El>,
) -> El {
    let mut held = col()
        .key(format!("{key}-under"))
        .role("group")
        .label(under.to_owned())
        .w_full()
        .animated_height_auto(open, ui::ease_out(motion::PANE_MS))
        .child(
            row()
                .w_full()
                .pl(3.0)
                .pb(10.0)
                .gap(INDENT - 4.0)
                .child(el().w(1.0).h_full().fill(color(theme.border)))
                .child(col().grow(1.0).min_w(0.0).children(children)),
        );
    if !open {
        // Still there to close up, but not to be reached.
        held = held.inert().a11y_hidden();
    }
    col().key(key.to_owned()).w_full().child(parent).child(held)
}

/// [`super::setting_with_detail`] for a child.
pub(crate) fn child_with_detail(
    theme: &Colors,
    key: &str,
    label: &str,
    detail: Option<El>,
    control: El,
) -> El {
    row_of(theme, key, label, detail, control, true)
}

/// [`super::setting`] for a child.
pub(crate) fn child(
    theme: &Colors,
    key: &str,
    label: &str,
    description: String,
    control: El,
) -> El {
    let detail = (!description.is_empty()).then(|| detail_text(theme, description));
    child_with_detail(theme, key, label, detail, control)
}
