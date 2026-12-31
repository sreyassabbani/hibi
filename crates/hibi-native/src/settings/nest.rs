//! Settings that only matter while another is on. The two read as one group: the children sit
//! indented under their parent, beside a thin guide, and close up out of the way while it is off, keeping their
//! values. Dividers go between groups, never inside one.

use std::path::Path;

use hibi_theme::{Colors, metrics, motion};
use rune::{El, col, el, row};

use super::{detail_text, row_of};
use crate::prefs::Keybindings;
use crate::session::State;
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

/// Whether Vim or Helix keys are in use anywhere: everywhere, or in a folder that chose them.
pub(super) fn modal_keys(s: &State) -> bool {
    any_keys(s, |keys| keys != Keybindings::Standard)
}

pub(super) fn helix_keys(s: &State) -> bool {
    any_keys(s, |keys| keys == Keybindings::Helix)
}

fn any_keys(s: &State, wanted: impl Fn(Keybindings) -> bool) -> bool {
    wanted(s.ui.prefs.editor.keys)
        || s.ui.prefs.workspace_keys().into_iter().any(|folder| {
            s.ui.prefs
                .canonical_workspace_prefs(Path::new(&folder))
                .and_then(|prefs| prefs.keys)
                .is_some_and(&wanted)
        })
}

/// The general settings that are children, by the keys of their rows: child, then parent.
const UNDER: [(&str, &str); 6] = [
    ("setting-autosave-delay", "setting-autosave-enabled"),
    ("setting-recovery-days", "setting-keep-recovery"),
    ("setting-recovery-megabytes", "setting-keep-recovery"),
    ("setting-recovery-open", "setting-keep-recovery"),
    ("setting-modal-insert", "setting-keybindings"),
    ("setting-modal-status", "setting-keybindings"),
];

/// The row a child's row is under.
pub(super) fn parent_of(row: &str) -> Option<&'static str> {
    UNDER
        .iter()
        .find(|(child, _)| *child == row)
        .map(|(_, parent)| *parent)
}

/// Whether the row `parent` has its children out.
pub(super) fn is_open(s: &State, parent: &str) -> bool {
    match parent {
        "setting-autosave-enabled" => s.ui.prefs.autosave.enabled,
        "setting-keep-recovery" => s.ui.prefs.recovery.keep,
        "setting-keybindings" => modal_keys(s),
        _ => true,
    }
}
