//! A short notice when a note on screen has Typst math that its folder reads as LaTeX. LaTeX
//! mode draws such a block as stray italics without an error, so nothing else would say why.

use std::cell::Cell;
use std::path::PathBuf;

use hibi_theme::Colors;
use rune::{El, Tx, WakeKey};
use rune_kit::{Kit, Toast, ToastRegion};

use super::change;
use crate::session::State;
use crate::ui;
use crate::workspace::folder_name;

const WAKE: WakeKey = WakeKey::new(0x4849_544f);
const SECONDS: f64 = 5.0;

#[derive(Default)]
pub struct Offer {
    /// Set while drawing a note that has such a block.
    pub seen: Cell<bool>,
    /// The folder the notice is about, and when it goes away.
    showing: Option<(PathBuf, Option<f64>)>,
    /// Folders already asked about since the app started.
    asked: Vec<PathBuf>,
}

/// Whether a `$$` block reads as Typst: no LaTeX command, and a name or call only Typst writes.
pub fn reads_as_typst(source: &str) -> bool {
    if source.contains('\\') {
        return false;
    }
    let mut rest = source;
    while let Some(start) = rest.find(|c: char| c.is_ascii_alphabetic()) {
        rest = &rest[start..];
        let end = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        let found = match word {
            "oo" | "dif" | "integral" => true,
            "sqrt" | "frac" | "mat" | "cases" => after.starts_with('('),
            "sum" => after.starts_with("_("),
            "arrow" => after.starts_with('.'),
            _ => false,
        };
        if found {
            return true;
        }
        rest = after;
    }
    false
}

/// Raises the notice once per folder, and takes it away after five seconds.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if s.ui.offer.seen.take()
        && let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone())
        && !s.ui.offer.asked.contains(&root)
    {
        s.ui.offer.asked.push(root.clone());
        s.ui.offer.showing = Some((root, None));
    }
    let Some((_, due)) = &mut s.ui.offer.showing else {
        return false;
    };
    match *due {
        None => {
            *due = Some(now + SECONDS);
            tx.wake_at_key(WAKE, now + SECONDS);
            true
        }
        Some(at) if now >= at => {
            s.ui.offer.showing = None;
            true
        }
        Some(_) => false,
    }
}

pub fn overlay(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    let Some((root, _)) = s.ui.offer.showing.clone() else {
        return;
    };
    let low = s.ui.prefs.lowercase_ui;
    let k = ui::toast_kit(k, theme);
    let toast = Toast::new("math-toast", ui::case(low, "This looks like Typst math"))
        .description(format!(
            "{} {}.",
            ui::case(low, "It is being read as LaTeX in"),
            folder_name(&root)
        ))
        .action(
            &k,
            &ui::case(low, "Use Typst"),
            true,
            move |s: &mut State, _| {
                let root = root.clone();
                change(s, |prefs| {
                    prefs.edit_workspace(&root, |w| w.typst_display_math = true)
                });
                s.ui.offer.showing = None;
            },
        )
        .on_close(|s: &mut State| s.ui.offer.showing = None)
        .build(&k);
    overlays.push(ToastRegion::new().toast(toast).build(&k));
}
