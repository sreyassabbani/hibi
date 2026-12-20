//! The Editor page's saving settings and the Workspace page.
//!
//! These are the Electron settings (`AutosaveSettings.tsx`, `WorkspaceSettings.tsx`) whose
//! behavior already exists natively: autosave and its delay, and which workspace opens at launch.

use hibi_theme::Colors;
use rune::{El, Tx};
use rune_kit::{Kit, Select, SelectAppearance, SelectOption, Switch};

use super::{group, save, setting, subheading};
use crate::prefs::AUTOSAVE_DELAYS;
use crate::session::State;

fn delay_label(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{seconds} {}", if seconds == 1 { "second" } else { "seconds" })
}

/// Turns autosave on or off, or changes how long it waits, and keeps the choice.
pub fn set_autosave(s: &mut State, enabled: Option<bool>, delay: Option<u32>) {
    if let Some(enabled) = enabled {
        s.ui.prefs.autosave = enabled;
    }
    if let Some(delay) = delay.filter(|d| AUTOSAVE_DELAYS.contains(d)) {
        s.ui.prefs.autosave_delay = delay;
    }
    s.autosave = super::autosave(&s.ui.prefs);
    save(s);
}

pub fn set_reopen_workspace(s: &mut State, on: bool) {
    s.ui.prefs.reopen_workspace = on;
    save(s);
}

pub fn editor(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let prefs = &s.ui.prefs;
    let on = Switch::new(prefs.autosave)
        .label("Autosave")
        .hide_label()
        .key("autosave-enabled")
        .on_toggle_tx(|s: &mut State, _: &mut Tx| {
            let on = !s.ui.prefs.autosave;
            set_autosave(s, Some(on), None);
        })
        .build(k);
    let options = AUTOSAVE_DELAYS.map(|ms| SelectOption::new(ms.to_string(), delay_label(ms)));
    let delay = Select::options("autosave-delay", options)
        .label("Save after")
        .current(Some(&prefs.autosave_delay.to_string()))
        .appearance(SelectAppearance::Field)
        .width(160.0)
        .disabled(!prefs.autosave)
        .open_state(&s.ui.delay_select, |s: &mut State| &mut s.ui.delay_select)
        .on_choose(|s: &mut State, id: &str, _: &mut Tx| {
            set_autosave(s, None, id.parse().ok());
        })
        .build(k, overlays);
    let rows = vec![
        setting(
            theme,
            "setting-autosave",
            "Autosave",
            "Save new drafts once before using autosave.".into(),
            on,
        ),
        setting(
            theme,
            "setting-autosave-delay",
            "Save after",
            String::new(),
            delay,
        ),
    ];
    rune::col()
        .key("editor")
        .w_full()
        .child(subheading(theme, "Saving"))
        .child(group(theme, "saving-group", rows))
}

pub fn workspace(s: &State, theme: &Colors, k: &Kit) -> El {
    let reopen = Switch::new(s.ui.prefs.reopen_workspace)
        .label("Reopen last workspace")
        .hide_label()
        .key("reopen-workspace")
        .on_toggle_tx(|s: &mut State, _: &mut Tx| {
            let on = !s.ui.prefs.reopen_workspace;
            set_reopen_workspace(s, on);
        })
        .build(k);
    let rows = vec![setting(
        theme,
        "setting-reopen-workspace",
        "Reopen last workspace",
        "Open the workspace you used last when Hibi starts. Turn this off to start empty.".into(),
        reopen,
    )];
    rune::col()
        .key("workspace-settings")
        .w_full()
        .child(group(theme, "workspace-group", rows))
}
