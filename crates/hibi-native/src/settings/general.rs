//! The Editor and Workspace pages (`SettingsScreen.tsx`, `AutosaveSettings.tsx`,
//! `WorkspaceSettings.tsx`). Both list only what native Hibi already does.

use hibi_theme::{Colors, metrics};
use hibi_workspace::settings::Place;
use rune::{El, Tx, col, row, text};
use rune_kit::{Kit, SegmentedControl, Select, SelectAppearance, SelectOption, Slider, Switch};

use super::nest::{child, nested};
use super::{change, group, setting, subheading, toggle_row};
use crate::UI;
use crate::panes::View;
use crate::prefs::{Autosave, Editor, Indent, Keybindings, Prefs};
use crate::session::State;

fn delay_label(seconds: u64) -> String {
    format!(
        "{seconds} {}",
        if seconds == 1 { "second" } else { "seconds" }
    )
}

pub fn editor(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let prefs = &s.ui.prefs;
    let indent = Select::options(
        "indent-unit",
        Indent::ALL.map(|i| SelectOption::new(i.label(), i.label())),
    )
    .label("Indent with")
    .current(Some(prefs.editor.indent.label()))
    .appearance(SelectAppearance::Field)
    .width(160.0)
    // Helix's `>` indents with it whatever Tab does.
    .disabled(!prefs.editor.tab_indents && !super::nest::helix_keys(s))
    .open_state(&s.ui.indent_select, |s: &mut State| &mut s.ui.indent_select)
    .on_choose(|s: &mut State, id: &str, _: &mut Tx| {
        if let Some(indent) = Indent::ALL.into_iter().find(|i| i.label() == id) {
            change(s, |prefs| prefs.editor.indent = indent);
        }
    });
    let indent = mark(
        s,
        k,
        "editor.indent",
        crate::ui::select(indent, k, overlays),
    );
    let limits = Editor::TAB_LIMITS.map(|n| {
        let label = if n == 0 {
            "No limit".to_owned()
        } else {
            format!("{n} tabs")
        };
        SelectOption::new(n.to_string(), label)
    });
    let limit = Select::options("tab-limit", limits)
        .label("Tab limit")
        .current(Some(&prefs.editor.tab_limit.to_string()))
        .appearance(SelectAppearance::Field)
        .width(160.0)
        .open_state(&s.ui.tab_limit_select, |s: &mut State| {
            &mut s.ui.tab_limit_select
        })
        .on_choose(|s: &mut State, id: &str, _: &mut Tx| {
            if let Ok(limit) = id.parse()
                && Editor::TAB_LIMITS.contains(&limit)
            {
                change(s, |prefs| prefs.editor.tab_limit = limit);
            }
        });
    let limit = mark(
        s,
        k,
        "editor.tabLimit",
        crate::ui::select(limit, k, overlays),
    );
    let view = Select::options(
        "default-view",
        [
            SelectOption::new("normal", "Normal"),
            SelectOption::new("side-by-side", "Side-by-side"),
            SelectOption::new("markdown", "Source view"),
        ],
    )
    .label("Default view")
    .current(Some(prefs.editor.view.id()))
    .appearance(SelectAppearance::Field)
    .width(160.0)
    .open_state(&s.ui.view_select, |s: &mut State| &mut s.ui.view_select)
    .on_choose(|s: &mut State, id: &str, _: &mut Tx| {
        if let Some(view) = View::from_id(id)
            && change(s, |prefs| prefs.editor.view = view)
        {
            s.set_views(view);
        }
    });
    let view = mark(
        s,
        k,
        "editor.defaultView",
        crate::ui::select(view, k, overlays),
    );
    col()
        .key("editor")
        .w_full()
        .gap(metrics::SPACE_5)
        .child(section(
            theme,
            "Writing",
            "writing-group",
            vec![
                toggle_row(
                    s,
                    theme,
                    k,
                    "spell-check",
                    "Spell check",
                    "Check spelling in formatted text.",
                    |p| &mut p.editor.spell_check,
                ),
                toggle_row(
                    s,
                    theme,
                    k,
                    "inline-title",
                    "Editable page title",
                    "Show the file name as an editable title at the top of each note.",
                    |p| &mut p.editor.inline_title,
                ),
                toggle_row(
                    s,
                    theme,
                    k,
                    "markdown-markers",
                    "Show Markdown markers",
                    "Show formatting hints on the active line while editing formatted text.",
                    |p| &mut p.editor.markers,
                ),
                toggle_row(
                    s,
                    theme,
                    k,
                    "tab-indent",
                    "Tab key indents",
                    "Turn off to move focus with Tab.",
                    |p| &mut p.editor.tab_indents,
                ),
                toggle_row(
                    s,
                    theme,
                    k,
                    "formatting-toolbar",
                    "Formatting toolbar",
                    "",
                    |p| &mut p.editor.formatting_toolbar,
                ),
                toggle_row(
                    s,
                    theme,
                    k,
                    "slash-commands",
                    "Slash commands",
                    "Suggest formatting when you type / at the start of a line.",
                    |p| &mut p.editor.slash_commands,
                ),
                setting(
                    theme,
                    "setting-indent-unit",
                    "Indent with",
                    "Used when a file has no indented lines yet.".into(),
                    indent,
                ),
            ],
        ))
        .child(section(
            theme,
            "Layout",
            "layout-group",
            vec![
                setting(
                    theme,
                    "setting-default-view",
                    "Default view",
                    String::new(),
                    view,
                ),
                toggle_row(
                    s,
                    theme,
                    k,
                    "sync-preview-scroll",
                    "Sync preview scrolling",
                    "Scroll the source and preview together in Side-by-side view.",
                    |p| &mut p.editor.sync_scroll,
                ),
                setting(
                    theme,
                    "setting-editor-padding",
                    "Content padding",
                    String::new(),
                    mark(s, k, "editor.padding", padding(prefs.editor.padding, theme, k)),
                ),
                setting(
                    theme,
                    "setting-tab-limit",
                    "Tab limit",
                    "Past it, the saved tab used longest ago closes. Pinned tabs stay.".into(),
                    limit,
                ),
            ],
        ))
        .child(section(
            theme,
            "Undo history",
            "undo-history",
            vec![setting(
                theme,
                "setting-keep-undo",
                "Keep undo history",
                "Keep undo steps when reopening a saved note. Turning this off removes undo steps stored on this device.".into(),
mark(s, k, "editor.keepUndoHistory",                 Switch::new(prefs.editor.keep_undo)
                    .label("Keep undo history")
                    .hide_label()
                    .on_toggle_tx(|s: &mut State, _: &mut Tx| {
                        let keep = !s.ui.prefs.editor.keep_undo;
                        if change(s, |prefs| prefs.editor.keep_undo = keep)
                            && !keep
                            && let Err(error) = s.history.clear_undo()
                        {
                            s.error = Some(format!("Couldn’t remove saved undo history. {error}"));
                        }
                    })
                    .build(k).key("keep-undo")),
            ), setting(
                theme,
                "setting-clear-undo",
                "Clear undo history",
                "Removes the undo steps of open notes and the ones kept for closed notes.".into(),
                crate::ui::danger_button(k, "Clear")
                    .on_press(|s: &mut State, _: &mut Tx| s.history.ask_clear())
                    .build(k).key("clear-undo-history"),
            )],
        ))
        .child(section(theme, "Keyboard", "keyboard-settings", keyboard(s, theme, k)))
}

/// Autosave and recovery.
pub(super) fn saving(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let prefs = &s.ui.prefs;
    let options = Autosave::DELAYS.map(|s| SelectOption::new(s.to_string(), delay_label(s)));
    let delay = Select::options("autosave-delay", options)
        .label("Save after")
        .current(Some(&prefs.autosave.delay.to_string()))
        .appearance(SelectAppearance::Field)
        .width(160.0)
        .open_state(&s.ui.delay_select, |s: &mut State| &mut s.ui.delay_select)
        .on_choose(|s: &mut State, id: &str, _: &mut Tx| {
            if let Ok(delay) = id.parse()
                && Autosave::DELAYS.contains(&delay)
            {
                change(s, |prefs| prefs.autosave.delay = delay);
            }
        });
    let delay = mark(
        s,
        k,
        "autosave.delay",
        crate::ui::select(delay, k, overlays),
    );
    let autosave = nested(
        theme,
        "group-autosave",
        "Autosave",
        toggle_row(
            s,
            theme,
            k,
            "autosave-enabled",
            "Autosave",
            "Save new drafts once before using autosave.",
            |p| &mut p.autosave.enabled,
        ),
        prefs.autosave.enabled,
        vec![child(
            theme,
            "setting-autosave-delay",
            "Save after",
            String::new(),
            delay,
        )],
    );
    section(
        theme,
        "Saving",
        "saving-group",
        vec![autosave, super::recovery::rows(s, theme, k, overlays)],
    )
}

/// The choice of keybindings, and the options of the modal ones.
fn keyboard(s: &State, theme: &Colors, k: &Kit) -> Vec<El> {
    let chosen = s.ui.prefs.editor.keys;
    let labels = Keybindings::ALL.map(Keybindings::label);
    let picker = SegmentedControl::new(
        &labels,
        Keybindings::ALL.iter().position(|keys| *keys == chosen),
    )
    .label("Keybindings")
    .fit()
    .segment_key(0, "keys-standard")
    .segment_key(1, "keys-vim")
    .segment_key(2, "keys-helix")
    .on_pick(|s: &mut State, i: usize, _: &mut Tx| {
        if let Some(&keys) = Keybindings::ALL.get(i) {
            change(s, |prefs| prefs.editor.keys = keys);
        }
    })
    .build(k)
    .key("keybindings");
    let description = match chosen {
        Keybindings::Standard => "",
        Keybindings::Vim => "Vim keys, in source view.",
        Keybindings::Helix => "Helix keys: select with a motion, then act on the selection.",
    };
    let elsewhere =
        super::workspaces::exceptions(s, theme, |w| w.keys.map(|keys| keys.label().to_owned()));
    let parent = super::setting_with_detail(
        theme,
        "setting-keybindings",
        "Keybindings",
        elsewhere
            .or_else(|| (!description.is_empty()).then(|| super::detail_text(theme, description))),
        mark(s, k, "editor.keybindings", picker),
    );
    let option = |key, label, description: &str, field| {
        child(
            theme,
            &format!("setting-{key}"),
            label,
            description.to_owned(),
            super::flip(s, k, key, label, field),
        )
    };
    let options = vec![
        option(
            "modal-insert",
            "Start in Insert mode",
            "Start new buffers ready to type.",
            |p: &mut Prefs| &mut p.editor.start_in_insert,
        ),
        option(
            "modal-status",
            "Show the mode",
            "Show the mode and pending command in the status bar.",
            |p: &mut Prefs| &mut p.editor.mode_status,
        ),
    ];
    // A folder may use modal keys while everywhere else doesn't, and these apply there too.
    vec![nested(
        theme,
        "group-keybindings",
        "Keybindings",
        parent,
        super::nest::modal_keys(s),
        options,
    )]
}

fn padding(points: u64, theme: &Colors, k: &Kit) -> El {
    row()
        .gap(metrics::SPACE_3)
        .center_y()
        .child(
            Slider::new("editor-padding", points as f32)
                .range(0.0..=Editor::MAX_PADDING as f32)
                .step(4.0)
                .label("Content padding")
                .hide_label()
                .width(160.0)
                .value_text(format!("{points} px"))
                .on_change(|s: &mut State, value, done| {
                    let padding = value.round().max(0.0) as u64;
                    if done {
                        change(s, |prefs| prefs.editor.padding = padding);
                    } else {
                        // Follow the drag without writing the file at every step.
                        s.ui.prefs.editor.padding = padding;
                    }
                })
                .build(k),
        )
        .child(
            text(format!("{points} px"))
                .key("editor-padding-value")
                .font(UI)
                .color(crate::color(theme.muted))
                .min_w(40.0),
        )
}

fn mark(s: &State, k: &Kit, key: &'static str, control: El) -> El {
    super::from_config::control(s, k, Place::General(key), control)
}

fn section(theme: &Colors, title: &str, key: &str, rows: Vec<El>) -> El {
    col()
        .w_full()
        .child(subheading(theme, title))
        .child(group(theme, key, rows))
}
