//! Global workspace defaults, the list of known workspaces, and each workspace's own overrides.

use std::path::PathBuf;

use hibi_theme::{Colors, metrics};
use rune::{Current, El, FileDialogOptions, Tx, col, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, ListRow, Select, SelectAppearance, SelectOption,
    Switch,
};

use super::{
    change, code_detail, detail_text, display_path, group, path_detail, setting,
    setting_with_detail, subheading, toggle_row,
};
use crate::justfile::{self, Action};
use crate::prefs::{Keybindings, WorkspacePrefs};
use crate::preview::typeset::{Engine, workspace_compiler};
use crate::session::State;
use crate::workspace::folder_name;
use crate::{UI, color, icons, ui};

const NONE_ID: &str = "__none__";

/// Opens Settings directly to the overrides pane for `path`.
pub fn open(s: &mut State, path: PathBuf, tx: &mut Tx) {
    s.ui.open = true;
    s.ui.section = super::Section::Workspace;
    s.ui.selected_workspace = Some(path);
    s.ui.search.clear();
    tx.scroll_to("settings-content", 0.0, 0.0);
    tx.focus("ws-settings-back", false);
}

/// Opens the page for `path` at its Daily notes switch.
pub(super) fn open_daily(s: &mut State, path: PathBuf, tx: &mut Tx) {
    open(s, path, tx);
    tx.scroll_into_view_in("settings-content", "ws-daily-group");
    tx.focus("ws-daily-notes", tx.by_keys());
}

fn known_workspaces(s: &State) -> Vec<(PathBuf, bool)> {
    let active = s.workspace.as_ref().map(|ws| ws.root.clone());
    let mut list = Vec::new();
    if let Some(root) = &active {
        list.push((root.clone(), true));
    }
    for path in &s.recent {
        if active.as_ref() != Some(path) {
            list.push((path.clone(), false));
        }
    }
    list
}

pub fn page(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    if let Some(path) = s.ui.selected_workspace.clone() {
        return detail(s, &path, theme, k, overlays);
    }
    let global_rows = vec![
        toggle_row(
            s,
            theme,
            k,
            "reopen-workspace",
            "Reopen last workspace",
            "",
            |p| &mut p.reopen_workspace,
        ),
        toggle_row(
            s,
            theme,
            k,
            "show-all-files",
            "Show all files in sidebar",
            "Includes hidden files.",
            |p| &mut p.all_files,
        ),
    ];
    let mut out = col()
        .key("workspace-settings")
        .w_full()
        .child(group(theme, "workspace-group", global_rows).mb(metrics::SPACE_5));
    let known = known_workspaces(s);
    if !known.is_empty() {
        let lower = s.ui.prefs.lowercase_ui;
        let rows: Vec<El> = known
            .into_iter()
            .enumerate()
            .map(|(i, (path, is_active))| workspace_row(s, i, path, is_active, theme, k))
            .collect();
        out = out
            .child(subheading(theme, &ui::case(lower, "Workspaces")))
            .child(
                col()
                    .key("workspaces-list")
                    .role("group")
                    .label("Workspaces")
                    .w_full()
                    .padding(metrics::SPACE_1)
                    .gap(metrics::SPACE_1)
                    .fill(color(theme.surface))
                    .border(1.0, color(theme.border))
                    .radius(metrics::RADIUS_POPOVER)
                    .children(rows),
            );
    }
    out
}

fn workspace_row(
    s: &State,
    index: usize,
    path: PathBuf,
    is_active: bool,
    theme: &Colors,
    k: &Kit,
) -> El {
    let name = folder_name(&path);
    let mut meta = String::new();
    let prefs = s.ui.prefs.workspace_prefs(&path);
    let has_override = !prefs.is_default();
    let has_just = justfile::find(&path).is_some();
    if is_active {
        meta.push_str(" · Active");
    }
    if has_just {
        meta.push_str(" · justfile detected");
    }
    if has_override {
        meta.push_str(" · Customized");
    }
    let detail = path_detail(theme, "", &path, &meta);
    let description = format!("{}{meta}", display_path(&path));
    ListRow::new(name.clone())
        .key(format!("workspace-item-{index}"))
        .title_with(move |font, ink| {
            col()
                .gap(3.0)
                .child(text(name).font(font).color(ink).truncate())
                .child(detail)
        })
        .leading(icon(&icons::FOLDER, metrics::ICON_SIZE).color(k.c.icon_muted))
        .chevron()
        .on_press(move |s: &mut State, tx: &mut Tx| open(s, path.clone(), tx))
        .build(k)
        .role("button")
        .description(description)
        .radius(metrics::RADIUS_CONTROL)
}

fn compiler_row(s: &State, path: &std::path::Path, engine: Engine, theme: &Colors, k: &Kit) -> El {
    let label = engine.label();
    let key = engine.command();
    let wp = s.ui.prefs.workspace_prefs(path);
    let chosen = match engine {
        Engine::Typst => wp.typst,
        Engine::Latex => wp.tectonic,
        Engine::Pandoc => None,
    };
    let found = workspace_compiler(s, path, engine);
    let status = match (&found, &chosen) {
        (Some(tool), _) => path_detail(
            theme,
            if chosen.is_some() { "Override: " } else { "" },
            &tool.path,
            "",
        ),
        (None, Some(bin)) => path_detail(theme, "No executable at ", bin, ""),
        (None, None) => detail_text(theme, format!("Couldn’t find {label}.")),
    };
    let directory = chosen
        .as_deref()
        .or_else(|| found.as_ref().map(|tool| tool.path.as_path()))
        .and_then(std::path::Path::parent)
        .unwrap_or(path)
        .to_path_buf();
    let (reset_path, pick_path) = (path.to_path_buf(), path.to_path_buf());
    let controls = row()
        .gap(metrics::SPACE_2)
        .child(super::dependencies::refresh(k, engine))
        .children(chosen.is_some().then(|| {
            Button::new("Use default")
                .on_press(move |s: &mut State, _: &mut Tx| {
                    let target = reset_path.clone();
                    change(s, |prefs| {
                        prefs.edit_workspace(&target, |w| match engine {
                            Engine::Typst => w.typst = None,
                            Engine::Latex => w.tectonic = None,
                            Engine::Pandoc => {}
                        });
                    });
                    s.typeset.look_again();
                })
                .build(k)
                .key(format!("ws-{key}-default"))
        }))
        .child(
            Button::new(if chosen.is_some() || found.is_some() {
                "Change…"
            } else {
                "Choose…"
            })
            .on_press(move |_: &mut State, tx: &mut Tx| {
                let target = pick_path.clone();
                let options = FileDialogOptions {
                    title: format!("Choose {label} for this workspace"),
                    directory: Some(directory.clone()),
                    ..Default::default()
                };
                tx.open_files(options, move |s: &mut State, result, _| {
                    if let Ok(Some(paths)) = result
                        && let Some(bin) = paths.into_iter().next()
                    {
                        change(s, |prefs| {
                            prefs.edit_workspace(&target, |w| match engine {
                                Engine::Typst => w.typst = Some(bin.clone()),
                                Engine::Latex => w.tectonic = Some(bin.clone()),
                                Engine::Pandoc => {}
                            });
                        });
                        s.typeset.look_again();
                    }
                });
            })
            .build(k)
            .key(format!("ws-{key}-choose")),
        );
    setting_with_detail(
        theme,
        &format!("ws-setting-{key}"),
        label,
        Some(status),
        controls,
    )
}

fn recipe_row(
    s: &State,
    path: &std::path::Path,
    action: Action,
    recipes: &[String],
    theme: &Colors,
    k: &Kit,
    overlays: &mut Vec<El>,
) -> El {
    let wp = s.ui.prefs.workspace_prefs(path);
    let current = action.recipe(&wp).unwrap_or(NONE_ID);
    let mut options = vec![SelectOption::new(NONE_ID, "Not set")];
    for recipe in recipes {
        options.push(SelectOption::new(recipe.clone(), recipe.clone()));
    }
    let (key, state_ref) = match action {
        Action::Build => ("ws-build-recipe", &s.ui.build_recipe_select),
        Action::Export => ("ws-export-recipe", &s.ui.export_recipe_select),
        Action::Clean => ("ws-clean-recipe", &s.ui.clean_recipe_select),
    };
    let set_path = path.to_path_buf();
    let select = Select::options(key, options)
        .label(action.label())
        .current(Some(current))
        .appearance(SelectAppearance::Field)
        .width(160.0)
        .open_state(state_ref, move |s: &mut State| match action {
            Action::Build => &mut s.ui.build_recipe_select,
            Action::Export => &mut s.ui.export_recipe_select,
            Action::Clean => &mut s.ui.clean_recipe_select,
        })
        .on_choose(move |s: &mut State, id: &str, _: &mut Tx| {
            let value = (id != NONE_ID).then(|| id.to_owned());
            let target = set_path.clone();
            change(s, |prefs| {
                prefs.edit_workspace(&target, |w| match action {
                    Action::Build => w.build_recipe = value.clone(),
                    Action::Export => w.export_recipe = value.clone(),
                    Action::Clean => w.clean_recipe = value.clone(),
                });
            });
        });
    let select = crate::ui::select(select, k, overlays);
    let run_path = path.to_path_buf();
    let run_recipe = action.recipe(&wp).map(str::to_owned);
    let controls = row()
        .gap(metrics::SPACE_2)
        .center_y()
        .child(select)
        .children(run_recipe.map(|recipe| {
            let busy = s.just.running.is_some();
            let mut btn = Button::new("Run")
                .on_press(move |s: &mut State, _: &mut Tx| {
                    justfile::run_recipe(s, run_path.clone(), recipe.clone());
                })
                .build(k)
                .key(format!("{key}-run"));
            if busy {
                btn = btn.disabled(true);
            }
            btn
        }));
    let desc = match action {
        Action::Build => "Run from the Command Palette as “Build workspace”.",
        Action::Export => "Run from the Command Palette as “Export with justfile”.",
        Action::Clean => "Run from the Command Palette as “Clean workspace”.",
    };
    setting(
        theme,
        &format!("setting-{key}"),
        action.label(),
        desc.into(),
        controls,
    )
}

/// Daily notes and their lists of changed notes, which need daily notes on.
fn daily_group(
    path: &std::path::Path,
    wp: &WorkspacePrefs,
    lower: bool,
    theme: &Colors,
    k: &Kit,
) -> El {
    let switch = |key: &str, label: &str, on: bool, field: fn(&mut WorkspacePrefs) -> &mut bool| {
        let target = path.to_path_buf();
        Switch::new(on)
            .label(ui::case(lower, label))
            .hide_label()
            .on_toggle_tx(move |s: &mut State, _: &mut Tx| {
                change(s, |prefs| {
                    prefs.edit_workspace(&target, |wp| {
                        let value = field(wp);
                        *value = !*value;
                    })
                });
            })
            .build(k)
            .key(key)
    };
    let notes = switch("ws-daily-notes", "Daily notes", wp.daily_notes, |wp| {
        &mut wp.daily_notes
    });
    let log = switch(
        "ws-daily-log",
        "Daily log",
        wp.daily_notes && wp.daily_log,
        |wp| &mut wp.daily_log,
    )
    .disabled(!wp.daily_notes);
    group(
        theme,
        "ws-daily-group",
        vec![
            setting(
                theme,
                "ws-setting-daily-notes",
                &ui::case(lower, "Daily notes"),
                String::new(),
                notes,
            ),
            setting(
                theme,
                "ws-setting-daily-log",
                &ui::case(lower, "Daily log"),
                ui::case(lower, "Links the notes you change today in today’s note."),
                log,
            ),
        ],
    )
}

/// The way back to the workspace list, then this workspace and where it is. It sits in the title
/// bar, where the other pages say "Settings".
pub(super) fn breadcrumbs(s: &State, path: &std::path::Path, theme: &Colors, k: &Kit) -> El {
    let section = ui::case(s.ui.prefs.lowercase_ui, super::Section::Workspace.label());
    let parent = Button::new(section.clone())
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label_with(move |_, ink| text(section).font(UI).color(ink))
        .on_press(|s: &mut State, tx: &mut Tx| {
            if let Some(path) = s.ui.selected_workspace.take()
                && let Some(index) = known_workspaces(s)
                    .iter()
                    .position(|(root, _)| *root == path)
            {
                let key = format!("workspace-item-{index}");
                tx.scroll_into_view_in("settings-content", &key);
                tx.focus(key, false);
            }
        })
        .build(k)
        .key("ws-settings-back")
        .px(metrics::SPACE_2);
    let place = display_path(path);
    let end = place.len();

    row()
        .key("workspace-settings-breadcrumbs")
        .role("navigation")
        .label("Breadcrumb")
        .grow(1.0)
        .min_w(0.0)
        // The button's padding hangs out, so its label starts where "Settings" does.
        .ml(-metrics::SPACE_2)
        .center_y()
        .gap(metrics::SPACE_1)
        .child(parent)
        .child(
            icon(&icons::CHEVRON_RIGHT, 12.0)
                .color(color(theme.muted))
                .mirror_in_rtl()
                .a11y_hidden(),
        )
        .child(
            text(folder_name(path))
                .key("ws-settings-name")
                .current(Current::Page)
                .font(UI)
                .color(color(theme.ink))
                .truncate()
                // In a narrow window the path gives way first.
                .shrink_by(0.0)
                .max_w(240.0)
                .ml(metrics::SPACE_1),
        )
        .child(
            ui::path(text(place).font(UI), 0..end, theme)
                .key("ws-settings-path")
                .truncate()
                .ml(metrics::SPACE_1),
        )
}

fn detail(
    s: &State,
    path: &std::path::Path,
    theme: &Colors,
    k: &Kit,
    overlays: &mut Vec<El>,
) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    let wp = s.ui.prefs.workspace_prefs(path);
    let keys_path = path.to_owned();
    let keys = Select::options(
        "workspace-keys",
        std::iter::once(SelectOption::new(NONE_ID, "Use global setting"))
            .chain(Keybindings::ALL.map(|keys| SelectOption::new(keys.id(), keys.label()))),
    )
    .label("Keybindings")
    .current(Some(wp.keys.map_or(NONE_ID, Keybindings::id)))
    .appearance(SelectAppearance::Field)
    .width(168.0)
    .open_state(&s.ui.workspace_keys_select, |s: &mut State| {
        &mut s.ui.workspace_keys_select
    })
    .on_choose(move |s: &mut State, id: &str, _: &mut Tx| {
        change(s, |prefs| {
            prefs.edit_workspace(&keys_path, |wp| wp.keys = Keybindings::from_id(id))
        });
    });
    let math_path = path.to_owned();
    let math = Switch::new(wp.typst_display_math)
        .label("Typst display math")
        .hide_label()
        .on_toggle_tx(move |s: &mut State, _: &mut Tx| {
            change(s, |prefs| {
                prefs.edit_workspace(&math_path, |wp| {
                    wp.typst_display_math = !wp.typst_display_math;
                })
            });
        })
        .build(k);
    let daily = daily_group(path, &wp, lower, theme, k);
    let found_just = justfile::find(path);
    let use_justfile = found_just.is_some() && wp.justfile_enabled;
    let toggle_path = path.to_path_buf();
    let just_switch = Switch::new(use_justfile)
        .disabled(found_just.is_none())
        .label("Use justfile actions")
        .hide_label()
        .on_toggle_tx(move |s: &mut State, _: &mut Tx| {
            let target = toggle_path.clone();
            change(s, |prefs| {
                prefs.edit_workspace(&target, |w| w.justfile_enabled = !w.justfile_enabled);
            });
        })
        .build(k)
        .key("ws-justfile-enabled");
    let mut just_rows = vec![setting_with_detail(
        theme,
        "ws-justfile-row",
        &ui::case(lower, "Use justfile actions"),
        Some(match &found_just {
            Some(file) => code_detail(
                theme,
                "Detected ",
                &file.file_name().unwrap_or_default().to_string_lossy(),
                "",
            ),
            None => code_detail(theme, "No ", "justfile", " found at this workspace root."),
        }),
        just_switch,
    )];
    if use_justfile {
        let recipes = justfile::recipes(path);
        for action in [Action::Build, Action::Export, Action::Clean] {
            just_rows.push(recipe_row(s, path, action, &recipes, theme, k, overlays));
        }
    }
    let status_note = s
        .just
        .running
        .as_ref()
        .map(|name| code_detail(theme, "Running ", &format!("just {name}"), "…"))
        .or_else(|| {
            s.just.last.as_ref().map(|(name, res)| match res {
                Ok(output) => col()
                    .gap(metrics::SPACE_1)
                    .child(
                        code_detail(theme, "Finished ", &format!("just {name}"), ".")
                            .color(color(theme.status_success)),
                    )
                    .children((!output.is_empty()).then(|| {
                        text(output.clone())
                            .font(crate::MONO)
                            .color(color(theme.muted))
                            .wrap()
                    })),
                Err(err) => text(err.clone())
                    .font(UI)
                    .color(color(theme.status_danger))
                    .wrap(),
            })
        });
    let mut out = col()
        .key("workspace-detail")
        .w_full()
        .child(subheading(theme, &ui::case(lower, "Editor")))
        .child(
            group(
                theme,
                "workspace-editor",
                vec![
                    setting(
                        theme,
                        "ws-keys",
                        &ui::case(lower, "Keybindings"),
                        String::new(),
                        ui::select(keys, k, overlays),
                    ),
                    setting_with_detail(
                        theme,
                        "ws-display-math",
                        &ui::case(lower, "Typst display math"),
                        Some(code_detail(
                            theme,
                            "Use Typst in standalone ",
                            "$$",
                            " blocks. Inline math uses LaTeX.",
                        )),
                        math,
                    ),
                ],
            )
            .mb(metrics::SPACE_5),
        )
        .child(subheading(theme, &ui::case(lower, "Daily notes")))
        .child(daily.mb(metrics::SPACE_5))
        .child(subheading(theme, &ui::case(lower, "Compilers")))
        .child(
            group(
                theme,
                "ws-compilers-group",
                vec![
                    compiler_row(s, path, Engine::Typst, theme, k),
                    compiler_row(s, path, Engine::Latex, theme, k),
                ],
            )
            .mb(metrics::SPACE_5),
        )
        .child(subheading(theme, &ui::case(lower, "Build & justfile")))
        .child(group(theme, "ws-justfile-group", just_rows));
    if let Some(status) = status_note {
        out = out.child(status.key("ws-justfile-status").mt(metrics::SPACE_3));
    }
    out
}
