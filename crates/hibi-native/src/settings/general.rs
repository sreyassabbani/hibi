//! The Editor and Workspace pages (`SettingsScreen.tsx`, `AutosaveSettings.tsx`,
//! `WorkspaceSettings.tsx`). Both list only what native Hibi already does.

use std::path::Path;

use hibi_theme::{Colors, metrics};
use hibi_workspace::settings::Place;
use rune::{El, Tx, col, row, text};
use rune_kit::{Kit, SegmentedControl, Select, SelectAppearance, SelectOption, Slider, Switch};

use super::points_at;
use super::sentence::{Choice, Sentence, Word};
use super::{change, group, setting, setting_with_detail, subheading, toggle_row};
use crate::panes::View;
use crate::prefs::{Autosave, Editor, Indent, Keybindings};
use crate::session::State;
use crate::workspace::folder_name;
use crate::{UI, ui};

fn delay_label(seconds: u64) -> String {
    format!(
        "{seconds} {}",
        if seconds == 1 { "second" } else { "seconds" }
    )
}

pub fn editor(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let t = |text: &str| ui::case_names(s.ui.prefs.lowercase_ui, text);
    let prefs = &s.ui.prefs;
    let indent = Select::options(
        "indent-unit",
        Indent::ALL.map(|i| SelectOption::new(i.label(), t(i.label()))),
    )
    .label(t("Indent with"))
    .current(Some(prefs.editor.indent.label()))
    .appearance(SelectAppearance::Field)
    .width(160.0)
    // Helix's `>` indents with it whatever Tab does.
    .disabled(!prefs.editor.tab_indents && !helix_keys(s))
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
        SelectOption::new(
            n.to_string(),
            ui::case_names(s.ui.prefs.lowercase_ui, label),
        )
    });
    let limit = Select::options("tab-limit", limits)
        .label(t("Tab limit"))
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
            SelectOption::new("normal", t("Normal")),
            SelectOption::new("side-by-side", t("Side-by-side")),
            SelectOption::new("markdown", t("Source view")),
        ],
    )
    .label(t("Default view"))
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
            &t("Writing"),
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
                    &t("Indent with"),
                    t("Used when a file has no indented lines yet."),
                    indent,
                ),
            ],
        ))
        .child(section(
            theme,
            &t("Layout"),
            "layout-group",
            vec![
                setting(
                    theme,
                    "setting-default-view",
                    &t("Default view"),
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
                    &t("Content padding"),
                    String::new(),
                    mark(s, k, "editor.padding", padding(prefs.editor.padding, theme, k, prefs.lowercase_ui)),
                ),
                setting(
                    theme,
                    "setting-tab-limit",
                    &t("Tab limit"),
                    t("Past it, the saved tab used longest ago closes. Pinned tabs stay."),
                    limit,
                ),
            ],
        ))
        .child(section(
            theme,
            &t("Undo history"),
            "undo-history",
            vec![setting(
                theme,
                "setting-keep-undo",
                &t("Keep undo history"),
                t("Keep undo steps when reopening a saved note. Turning this off removes undo steps stored on this device."),
mark(s, k, "editor.keepUndoHistory",                 Switch::new(prefs.editor.keep_undo)
                    .label(t("Keep undo history"))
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
                &t("Clear undo history"),
                t("Removes the undo steps of open notes and the ones kept for closed notes."),
                crate::ui::danger_button(k, &t("Clear"))
                    .on_press(|s: &mut State, _: &mut Tx| s.history.ask_clear())
                    .build(k).key("clear-undo-history"),
            )],
        ))
        .child(section(
            theme,
            &t("Keyboard"),
            "keyboard-settings",
            vec![keyboard(s, theme, k, overlays)],
        ))
}

/// Autosave and recovery.
pub(super) fn saving(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let rows = vec![
        autosave(s, theme, k, overlays),
        super::recovery::setting_row(s, theme, k, overlays),
    ];
    section(theme, &ui::case_names(low, "Saving"), "saving-group", rows)
}

fn autosave(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let prefs = &s.ui.prefs;
    let low = prefs.lowercase_ui;
    let delay = prefs.autosave.delay;
    let place = Place::General("autosave.delay");
    let choices = Autosave::DELAYS.map(|seconds| {
        Choice::new(
            delay_label(seconds),
            seconds == delay,
            move |s: &mut State, _: &mut Tx| {
                change(s, |prefs| prefs.autosave.delay = seconds);
            },
        )
    });
    let on = prefs.autosave.enabled || points_at(s, "autosave.delay");
    let says = Sentence::new("autosave-says", low);
    let says = if on {
        says.say(if prefs.autosave.enabled {
            "Saves "
        } else {
            "When on, saves "
        })
        .word(
            Word::new("autosave.delay", "Save after", delay_label(delay))
                .choices(choices)
                .help(super::word_help(s, &place)),
        )
        .say(" after you stop typing, once a note has a file")
    } else {
        match crate::commands::keys(s, "save") {
            Some(keys) => says.say("You save with ").name(keys),
            None => says.say("You save from the File menu"),
        }
    };
    let says = says.build(s, theme, k, overlays);
    setting_with_detail(
        theme,
        "setting-autosave-enabled",
        &ui::case_names(low, "Autosave"),
        Some(says),
        super::from_config::beside_word(
            s,
            k,
            place,
            "autosave.delay",
            "Save after",
            super::flip(s, k, "autosave-enabled", "Autosave", |p| {
                &mut p.autosave.enabled
            }),
        ),
    )
}

/// Whether Vim or Helix keys are in use anywhere: everywhere, or in a folder that chose them.
fn modal_keys(s: &State) -> bool {
    any_keys(s, |keys| keys != Keybindings::Standard)
}

fn helix_keys(s: &State) -> bool {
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

const START: &str = "editor.vimStartInInsert";
const STATUS: &str = "editor.vimStatus";

/// The choice of keybindings, with the options of the modal ones in its sentence.
fn keyboard(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let editor = s.ui.prefs.editor;
    let chosen = editor.keys;
    let labels = Keybindings::ALL.map(|keys| ui::case_names(low, keys.label()));
    let labels = labels.each_ref().map(String::as_str);
    let picker = SegmentedControl::new(
        &labels,
        Keybindings::ALL.iter().position(|keys| *keys == chosen),
    )
    .label(ui::case_names(low, "Keybindings"))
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

    // A folder may use modal keys while everywhere else doesn't, and these apply there too.
    let modal = modal_keys(s);
    let pointed = [START, STATUS].iter().any(|id| points_at(s, id));
    let word = |id: &'static str, name: &str, value: &str| {
        let place = Place::General(id);
        Word::new(id, name, value).help(super::word_help(s, &place))
    };
    let starts = |insert: bool| if insert { "Insert mode" } else { "Normal mode" };
    let shows = |on: bool| {
        if on {
            "shows the mode"
        } else {
            "hides the mode"
        }
    };
    let start = word(
        START,
        "Start in Insert mode",
        starts(editor.start_in_insert),
    )
    .choices([false, true].map(|insert| {
        Choice::new(
            starts(insert),
            insert == editor.start_in_insert,
            move |s: &mut State, _: &mut Tx| {
                change(s, |prefs| prefs.editor.start_in_insert = insert);
            },
        )
    }));
    let status =
        word(STATUS, "Show the mode", shows(editor.mode_status)).choices([true, false].map(|on| {
            Choice::new(
                shows(on),
                on == editor.mode_status,
                move |s: &mut State, _: &mut Tx| {
                    change(s, |prefs| prefs.editor.mode_status = on);
                },
            )
            .note(if on {
                "In the status bar, with the command being typed"
            } else {
                ""
            })
        }));
    let mut says = Sentence::new("keybindings-says", low);
    let folders = super::workspaces::exceptions(s, |w| w.keys);
    says = if modal || pointed {
        let says = says
            .say(if modal {
                "Starts in "
            } else {
                "When modal, starts in "
            })
            .word(start)
            .say(" and ")
            .word(status);
        if chosen == Keybindings::Vim {
            says.say(", in source view")
        } else {
            says
        }
    } else {
        says.say("The usual Mac shortcuts")
    };
    for (i, (path, keys)) in folders.into_iter().enumerate() {
        let name = folder_name(&path);
        says = says
            .say(if i == 0 { ". " } else { ", " })
            .name(keys.label())
            .say(" in ")
            .word(
                Word::new(format!("exception-{i}"), keys.label(), name)
                    .as_written()
                    .does(move |s: &mut State, _: &mut Tx| {
                        s.ui.section = super::Section::Workspace;
                        s.ui.selected_workspace = Some(path.clone());
                    }),
            );
    }
    let says = says.build(s, theme, k, overlays);
    let control = mark(s, k, "editor.keybindings", picker);
    let control = [(STATUS, "Show the mode"), (START, "Start in Insert mode")]
        .into_iter()
        .fold(control, |control, (id, name)| {
            super::from_config::beside_word(s, k, Place::General(id), id, name, control)
        });
    setting_with_detail(
        theme,
        "setting-keybindings",
        &ui::case_names(low, "Keybindings"),
        Some(says),
        control,
    )
}

fn padding(points: u64, theme: &Colors, k: &Kit, low: bool) -> El {
    row()
        .gap(metrics::SPACE_3)
        .center_y()
        .child(
            Slider::new("editor-padding", points as f32)
                .range(0.0..=Editor::MAX_PADDING as f32)
                .step(4.0)
                .label(ui::case_names(low, "Content padding"))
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
