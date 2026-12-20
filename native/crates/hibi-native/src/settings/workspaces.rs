//! Global workspace defaults, the list of known workspaces, and each workspace's own overrides.

use std::path::PathBuf;

use hibi_theme::{Colors, metrics, type_scale};
use rune::{El, FileDialogOptions, TextStyle, Tx, col, icon, row, spacer, text};
use rune_kit::{Button, Kit, Select, SelectAppearance, SelectOption, Switch, glyphs};

use super::{change, group, setting, subheading, toggle_row};
use crate::justfile::{self, Action};
use crate::preview::typeset::Engine;
use crate::session::State;
use crate::workspace::folder_name;
use crate::{SANS, UI, color, icons, ui};

const NONE_ID: &str = "__none__";

/// Opens Settings directly to the overrides pane for `path`.
pub fn open(s: &mut State, path: PathBuf, tx: &mut Tx) {
    s.ui.open = true;
    s.ui.section = super::Section::Workspace;
    s.ui.selected_workspace = Some(path);
    s.ui.search.clear();
    tx.focus("ws-settings-back", false);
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
            "Open the workspace you used last when Hibi starts. Turn this off to start empty.",
            |p| &mut p.reopen_workspace,
        ),
        toggle_row(
            s,
            theme,
            k,
            "show-all-files",
            "Show all files in sidebar",
            "Show files of any type, including hidden files. Pictures open here, and other files that aren’t text open in their own app.",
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
            .child(group(theme, "workspaces-list", rows));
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
    let mut meta = path.display().to_string();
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
    let open_path = path.clone();
    row()
        .key(format!("workspace-item-{index}"))
        .role("button")
        .label(format!("Configure {name}"))
        .focusable(true)
        .w_full()
        .min_h(60.0)
        .py(12.0)
        .gap(metrics::SPACE_3)
        .center_y()
        .hover(k.c.hover)
        .press_fill(k.c.pressed)
        .on_press(move |s: &mut State, _: &mut Tx| {
            s.ui.selected_workspace = Some(open_path.clone());
        })
        .child(icon(&icons::FOLDER, metrics::ICON_SIZE).color(color(theme.muted)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(name)
                        .font(TextStyle::new(type_scale::UI, 500.0).family(SANS).lh(18.0))
                        .color(color(theme.ink))
                        .truncate(),
                )
                .child(
                    text(meta)
                        .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8))
                        .color(color(theme.muted))
                        .truncate(),
                ),
        )
        .child(icon(&glyphs::CHEVRON_RIGHT, 14.0).color(k.c.icon_muted))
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
    let status = match &chosen {
        Some(bin) => format!("Override: {}", bin.display()),
        None => "Using project environment or global setting.".into(),
    };
    let (reset_path, pick_path) = (path.to_path_buf(), path.to_path_buf());
    let controls = row()
        .gap(metrics::SPACE_2)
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
            Button::new("Choose…")
                .on_press(move |_: &mut State, tx: &mut Tx| {
                    let target = pick_path.clone();
                    let options = FileDialogOptions {
                        title: format!("Choose {label} for this workspace"),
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
    setting(theme, &format!("ws-setting-{key}"), label, status, controls)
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
        })
        .build(k, overlays);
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

fn detail(
    s: &State,
    path: &std::path::Path,
    theme: &Colors,
    k: &Kit,
    overlays: &mut Vec<El>,
) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    let wp = s.ui.prefs.workspace_prefs(path);
    let back = row()
        .key("ws-settings-back")
        .role("button")
        .label("All workspace settings")
        .focusable(true)
        .gap(metrics::SPACE_1)
        .center_y()
        .h(28.0)
        .px(metrics::SPACE_2)
        .mb(metrics::SPACE_3)
        .radius(metrics::RADIUS_CONTROL)
        .hover(k.c.hover)
        .press_fill(k.c.pressed)
        .on_press(|s: &mut State, _: &mut Tx| s.ui.selected_workspace = None)
        .child(icon(&icons::ARROW_LEFT, 14.0).color(color(theme.muted)))
        .child(
            text(ui::case(lower, "All workspace settings"))
                .font(UI)
                .color(color(theme.muted)),
        )
        .child(spacer());
    let header = col()
        .w_full()
        .mb(metrics::SPACE_5)
        .gap(2.0)
        .child(
            text(folder_name(path))
                .font(TextStyle::new(type_scale::HEADING, 600.0).family(SANS))
                .color(color(theme.ink)),
        )
        .child(
            text(path.display().to_string())
                .font(TextStyle::new(type_scale::SM, 400.0).family(SANS))
                .color(color(theme.muted)),
        );
    let found_just = justfile::find(path);
    let toggle_path = path.to_path_buf();
    let just_switch = Switch::new(wp.justfile_enabled)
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
    let mut just_rows = vec![setting(
        theme,
        "ws-justfile-row",
        &ui::case(lower, "Use justfile actions"),
        match &found_just {
            Some(file) => format!(
                "Detected {}",
                file.file_name().unwrap_or_default().to_string_lossy()
            ),
            None => "No justfile found at this workspace root.".into(),
        },
        just_switch,
    )];
    if wp.justfile_enabled && found_just.is_some() {
        let recipes = justfile::recipes(path);
        for action in [Action::Build, Action::Export, Action::Clean] {
            just_rows.push(recipe_row(s, path, action, &recipes, theme, k, overlays));
        }
    }
    let status_note = s
        .just
        .running
        .as_ref()
        .map(|name| (format!("Running `just {name}`…"), theme.muted))
        .or_else(|| {
            s.just.last.as_ref().map(|(name, res)| match res {
                Ok(output) => (
                    if output.is_empty() {
                        format!("Finished just {name}.")
                    } else {
                        format!("Finished just {name}.\n{output}")
                    },
                    theme.status_success,
                ),
                Err(err) => (err.clone(), theme.status_danger),
            })
        });
    let mut out = col()
        .key("workspace-detail")
        .w_full()
        .child(back)
        .child(header)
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
    if let Some((msg, tint)) = status_note {
        out = out.child(
            text(msg)
                .key("ws-justfile-status")
                .font(UI)
                .color(color(tint))
                .mt(metrics::SPACE_3)
                .wrap(),
        );
    }
    out
}
