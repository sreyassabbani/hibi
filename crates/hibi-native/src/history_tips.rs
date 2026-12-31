//! The tooltips of the footer's preview controls: the name and what it shows.
//! Hibi draws these four, so their segments have no system tooltip.

use hibi_theme::{Colors, metrics, type_scale};
use rune::{El, ScrollPos, TextStyle, Tx, WakeKey, col, text};
use rune_headless::{Placement, Tooltip, TooltipEffect, TooltipEvent, TooltipState};
use rune_kit::Kit;

use super::controls::Choice;
use crate::{State, UI, color, ui};

const WAKE: WakeKey = WakeKey::new(0x4849_5450);
/// Seconds the pointer rests on a button before its tooltip shows.
pub(super) const DELAY: f64 = 0.3;
/// Seconds after a tooltip hides in which a neighbor's shows at once.
pub(super) const WARM: f64 = 0.3;
/// Points between a button and its tooltip.
pub(super) const GAP: f32 = 6.0;

/// Which button's tooltip is waiting or showing.
pub(super) struct Tips {
    machine: TooltipState,
    over: Option<Choice>,
    /// A scroll hid it, which the next poll has to draw.
    hidden: bool,
    /// Where the list and the preview were last scrolled to.
    scrolled: [[f32; 2]; 2],
}

impl Default for Tips {
    fn default() -> Self {
        Self {
            machine: TooltipState::new(DELAY, 0.0)
                .skip_delay(WARM)
                .interactive(false),
            over: None,
            hidden: false,
            scrolled: [[0.0; 2]; 2],
        }
    }
}

impl Tips {
    fn step(&mut self, event: TooltipEvent, tx: &mut Tx) {
        for effect in self.machine.step(event) {
            if let TooltipEffect::WakeAt(due) = effect {
                tx.wake_at_key(WAKE, due);
            }
        }
    }

    /// Turns to `mode`'s button, forgetting the one before it. Leaving first keeps the warm
    /// period, whichever of the two buttons reports first.
    fn turn_to(&mut self, choice: Choice, tx: &mut Tx) {
        if self.over != Some(choice) {
            let now = tx.clock();
            self.step(TooltipEvent::TriggerLeave { now }, tx);
            self.step(TooltipEvent::Blur { now }, tx);
            self.over = Some(choice);
        }
    }
}

fn tips(s: &mut State) -> Option<&mut Tips> {
    s.history.panel.as_mut().map(|panel| &mut panel.tips)
}

fn hover(s: &mut State, choice: Choice, inside: bool, tx: &mut Tx) {
    let Some(tips) = tips(s) else { return };
    let now = tx.clock();
    if inside {
        tips.turn_to(choice, tx);
        tips.step(TooltipEvent::TriggerEnter { now }, tx);
    } else if tips.over == Some(choice) {
        tips.step(TooltipEvent::TriggerLeave { now }, tx);
    }
}

/// Only the keyboard's focus opens a tooltip. A press leaves the focus where it was.
fn focus(s: &mut State, choice: Choice, inside: bool, tx: &mut Tx) {
    let Some(tips) = tips(s) else { return };
    let now = tx.clock();
    if inside && tx.focus_visible() {
        tips.turn_to(choice, tx);
        tips.step(TooltipEvent::Focus { now }, tx);
    } else if !inside && tips.over == Some(choice) {
        tips.step(TooltipEvent::Blur { now }, tx);
    }
}

/// Hides the tooltip, for a press, a key or a scroll. The next one waits again.
pub(super) fn dismiss(s: &mut State) {
    if let Some(tips) = tips(s) {
        // Dismissing takes no time from the event, only a finite one.
        tips.machine.step(TooltipEvent::Escape { now: 0.0 });
    }
}

/// Hides the tooltip when `of`, the list (0) or the preview (1), scrolls.
pub(crate) fn scrolled(of: usize) -> impl Fn(&mut State, ScrollPos, &mut Tx) {
    move |s, pos, tx| {
        let Some(tips) = tips(s) else { return };
        let moved = std::mem::replace(&mut tips.scrolled[of], pos.offset) != pos.offset;
        let showing = moved && tips.machine.is_open();
        // A wait ends too, not only a tooltip that shows.
        tips.hidden |= showing;
        if moved {
            dismiss(s);
        }
        if showing {
            // A scroll report alone draws nothing again.
            tx.wake_at_key(WAKE, tx.clock() + 1.0 / 60.0);
        } else {
            tx.live_only();
        }
    }
}

/// Opens the tooltip once its wait is over.
pub(super) fn poll(s: &mut State, now: f64) -> bool {
    tips(s).is_some_and(|tips| {
        std::mem::take(&mut tips.hidden)
            | tips
                .machine
                .step(TooltipEvent::Tick { now })
                .into_iter()
                .any(|effect| effect == TooltipEffect::Opened)
    })
}

/// The name and description of `choice`'s button. With two rows compared, a diff button goes
/// back to the first of them.
fn words(choice: Choice, comparing: bool) -> (&'static str, &'static str) {
    let description = match (choice, comparing) {
        (Choice::Consecutive, false) => "This version against the one before it",
        (Choice::Consecutive, true) => "The first selected version against the one before it",
        (Choice::Net, false) => "This version against the note now",
        (Choice::Net, true) => "The first selected version against the note now",
        (Choice::Rendered, _) => "Formatted, with the changes marked",
        (Choice::Source, _) => "Line by line, as plain Markdown",
    };
    (choice.button().1, description)
}

/// `button`, the one that picks `choice`, set to explain itself.
pub(super) fn explain(button: El, choice: Choice) -> El {
    button
        .on_hover_change(move |s: &mut State, inside, tx| hover(s, choice, inside, tx))
        .on_focus_within_change(move |s: &mut State, inside, tx| focus(s, choice, inside, tx))
        .on_pressing_change(|s: &mut State, down, _| {
            if down {
                dismiss(s);
            }
        })
}

/// What `choice`'s button is for, said to assistive technology as its tooltip says it.
pub(super) fn description(choice: Choice, comparing: bool, lower: bool) -> String {
    ui::case(lower, words(choice, comparing).1)
}

/// Pushes the open tooltip over the dialog, above its button.
pub(super) fn overlay(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    let Some(panel) = &s.history.panel else {
        return;
    };
    let Some(choice) = panel.tips.over.filter(|_| panel.tips.machine.is_open()) else {
        return;
    };
    let lower = s.ui.prefs.lowercase_ui;
    let key = choice.button().0;
    let (name, description) = words(choice, panel.second.is_some());
    let title = TextStyle {
        weight: 500.0,
        ..UI
    };
    let small = TextStyle::new(type_scale::XS, 400.0)
        .family(crate::SANS)
        .lh(16.0);
    let surface = col()
        .px(metrics::SPACE_3)
        .py(metrics::SPACE_2)
        .gap(2.0)
        .radius(metrics::RADIUS_CONTROL)
        .fill(color(theme.background))
        .border(1.0, color(theme.border))
        .child(
            text(ui::case(lower, name))
                .key("history-tip-name")
                .font(title)
                .color(color(theme.ink)),
        )
        .child(
            text(ui::case(lower, description))
                .key("history-tip-description")
                .font(small)
                .color(color(theme.muted)),
        )
        .inert();
    Tooltip::new("history-tip")
        .anchor_key(key)
        .placement(Placement::Top)
        .gap(GAP)
        .open(true)
        .content(k.elevate(surface, &k.elevation.floating))
        .build_overlay(overlays);
}
