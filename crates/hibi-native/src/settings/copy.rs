//! Copy as Nix and Copy as JSON: settings on the clipboard, to keep in a dotfiles repository.
//! What is copied, and how it is spelled, is `hibi_workspace::settings`'s.

use hibi_workspace::settings::{Wanted, export_json, export_nix};
use rune::{El, Tx, WakeKey};
use rune_kit::{Button, ButtonVariant, Kit};

use crate::session::State;
use crate::ui;

/// How long a button says what it did, in seconds.
const SHOWN: f64 = 2.0;
const WAKE: WakeKey = WakeKey::new(0x4849_4357);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Nix,
    Json,
}

impl Format {
    fn id(self) -> &'static str {
        match self {
            Self::Nix => "nix",
            Self::Json => "json",
        }
    }

    /// Wide enough for the label, so that saying something else moves nothing.
    fn width(self) -> f32 {
        match self {
            Self::Nix => 96.0,
            Self::Json => 112.0,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Nix => "Copy as Nix",
            Self::Json => "Copy as JSON",
        }
    }
}

/// The button that was just pressed: what it says, and until when, once a frame has said.
#[derive(Default)]
pub struct Copied(Option<(Wanted, Format, bool, Option<f64>)>);

fn copy(s: &mut State, wanted: Wanted, format: Format, tx: &mut Tx) {
    let home = std::env::home_dir();
    let tree = s.ui.prefs.export(wanted, home.as_deref());
    let any = !tree.is_empty();
    if any {
        tx.copy(match format {
            Format::Nix => export_nix(&tree, home.as_deref()),
            Format::Json => export_json(&tree),
        });
    }
    s.ui.copied = Copied(Some((wanted, format, any, None)));
}

/// The two buttons that copy `wanted`.
pub(super) fn buttons(s: &State, k: &Kit, wanted: Wanted, variant: ButtonVariant) -> [El; 2] {
    let low = s.ui.prefs.lowercase_ui;
    let place = match wanted {
        Wanted::Differences => "differences",
        Wanted::Changed => "changed",
    };
    [Format::Nix, Format::Json].map(|format| {
        let said = match s.ui.copied.0 {
            Some((w, f, any, _)) if (w, f) == (wanted, format) => {
                Some(if any { "Copied" } else { "Nothing to copy" })
            }
            _ => None,
        };
        Button::new(ui::case_names(low, said.unwrap_or(format.label())))
            .variant(variant)
            .on_press(move |s: &mut State, tx: &mut Tx| copy(s, wanted, format, tx))
            .build(k)
            .key(format!("copy-{place}-{}", format.id()))
            .min_w(format.width())
    })
}

/// Puts the label back once it has been read.
pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some((wanted, format, any, until)) = s.ui.copied.0 else {
        return false;
    };
    let due = until.unwrap_or(now + SHOWN);
    if now >= due {
        s.ui.copied = Copied::default();
        return true;
    }
    s.ui.copied = Copied(Some((wanted, format, any, Some(due))));
    tx.wake_at_key(WAKE, due);
    false
}
