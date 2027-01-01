//! Settings for one folder: its rows at the foot of the sidebar, its page, and the General page
//! that stands for every folder.

use std::path::{Path, PathBuf};

use hibi_theme::{Colors, metrics, type_scale};
use hibi_workspace::daily::Layout;
use hibi_workspace::settings::{Place, Wanted};
use rune::{El, FileDialogOptions, Icon, TextStyle, Tx, col, el, row, spacer, text};
use rune_kit::shell::SidebarRow;
use rune_kit::{
    Button, ButtonVariant, Kit, SegmentedControl, Select, SelectAppearance, SelectOption, Switch,
};

use super::points_at;
use super::sentence::{Choice, Sentence, Word};
use super::{
    SELECTION, Section, change, code_detail, detail_text, display_path, group, path_detail,
    setting, setting_with_detail, subheading, toggle_row,
};
use crate::justfile::{self, Action};
use crate::menus::{self, Target};
use crate::prefs::{Keybindings, WorkspacePrefs, workspace_key};
use crate::preview::typeset::{Engine, workspace_compiler};
use crate::session::State;
use crate::workspace::folder_name;
use crate::{SANS, UI, color, icons, ui};

/// Opens Settings at the page for `path`.
pub fn open(s: &mut State, path: PathBuf, tx: &mut Tx) {
    s.ui.open = true;
    s.ui.section = Section::Workspace;
    s.ui.selected_workspace = Some(path);
    s.ui.search.clear();
    tx.scroll_to("settings-content", 0.0, 0.0);
}

/// Opens the page for `path` at its Daily notes switch.
pub(super) fn open_daily(s: &mut State, path: PathBuf, tx: &mut Tx) {
    open(s, path, tx);
    tx.scroll_into_view_in("settings-content", "ws-setting-daily-notes");
    tx.focus("ws-daily-notes", tx.by_keys());
}

/// The open folder first, then the recent ones, and whether each is open.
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

/// What a folder's own files say about its daily notes: how many there are, and today's name.
pub struct Evidence {
    path: PathBuf,
    count: usize,
    today: String,
}

/// Reads the folder whose page has just come up.
pub(super) fn look(s: &mut State, path: &Path) {
    let entries = hibi_workspace::scan(path, false).unwrap_or_default();
    let layout = Layout::detect(entries.iter().map(|e| e.path.as_str()));
    let count = entries
        .iter()
        .filter(|e| layout.date(&e.path).is_some())
        .count();
    let today = layout.path(s.daily.today());
    let today = today.strip_suffix(".md").unwrap_or(&today).to_owned();
    s.ui.evidence = Some(Evidence {
        path: path.to_path_buf(),
        count,
        today,
    });
}

// ---- The sidebar ---------------------------------------------------------------------------

/// What stops a folder's settings from being used.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Trouble {
    Missing,
    Broken,
}

pub(super) fn trouble(s: &State, path: &Path) -> Option<Trouble> {
    if !path.is_dir() {
        Some(Trouble::Missing)
    } else if s.ui.prefs.is_workspace_broken(&workspace_key(path)) {
        Some(Trouble::Broken)
    } else {
        None
    }
}

/// The folder a workspace is in, when another one has the same name.
fn told_apart(known: &[(PathBuf, bool)], path: &Path) -> Option<String> {
    let name = folder_name(path);
    let same = known
        .iter()
        .filter(|(other, _)| folder_name(other) == name)
        .count();
    (same > 1).then(|| path.parent().map(folder_name)).flatten()
}

/// Whether the foot has room for the folders without squeezing the pages above.
pub fn pinned(s: &State) -> bool {
    let rows = known_workspaces(s).len() as f32;
    s.ui.window_height.get() >= 390.0 + rows * metrics::SIDEBAR_ROW_HEIGHT
}

/// The heading and a row for each folder. There is no rule: the space sets them apart.
pub(super) fn sidebar_rows(s: &State, theme: &Colors, k: &Kit) -> Vec<El> {
    let known = known_workspaces(s);
    if known.is_empty() {
        return Vec::new();
    }
    let heading = text(ui::case_names(s.ui.prefs.lowercase_ui, "Workspaces"))
        .key("settings-workspaces")
        .font(TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(14.0))
        .color(color(theme.muted))
        .w_full()
        .px(metrics::SPACE_4)
        .pt(metrics::SPACE_4)
        .pb(metrics::SPACE_2);
    let mut out = vec![heading];
    for (i, (path, open)) in known.iter().enumerate() {
        let selected =
            s.ui.section == Section::Workspace && s.ui.selected_workspace.as_deref() == Some(path);
        let trouble = trouble(s, path);
        let glyph: &'static Icon = if *open {
            &icons::FOLDER_OPEN
        } else {
            &icons::FOLDER
        };
        let mut row = SidebarRow::new(folder_name(path))
            .icon(glyph)
            .height(metrics::SIDEBAR_ROW_HEIGHT)
            .selected(selected);
        if let Some(parent) = told_apart(&known, path) {
            row = row.detail(parent);
        }
        if trouble == Some(Trouble::Broken) {
            let dot = el()
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(color(theme.status_danger));
            row = row.trailing(dot.mr(4.0));
        }
        let (chosen, menu) = (path.clone(), path.clone());
        let mut row = row
            .on_select(move |s: &mut State, _: &mut Tx| {
                s.ui.section = Section::Workspace;
                s.ui.selected_workspace = Some(chosen.clone());
            })
            .build(k)
            .key(format!("settings-ws-{i}"))
            .help(display_path(path))
            .radius(0.0)
            .pl(metrics::SPACE_4)
            .pr(metrics::SPACE_3)
            .on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
                menus::open(s, Target::Workspace(menu.clone()), at);
            });
        if trouble == Some(Trouble::Missing) {
            row = row.opacity(0.5);
        }
        if selected {
            row = ui::selected(row, SELECTION, k.c.pressed, 0.0);
        }
        out.push(row);
    }
    out
}

// ---- General -------------------------------------------------------------------------------

pub(super) fn general(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let rows = vec![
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
    col()
        .key("general-settings")
        .w_full()
        .gap(metrics::SPACE_5)
        .child(group(theme, "workspace-group", rows))
        .child(super::general::saving(s, theme, k, overlays))
        .child(super::committer::section(s, theme, k, overlays))
        .child(copy_out(s, theme, k))
}

/// Everything that isn't a default, for a config file.
fn copy_out(s: &State, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let buttons = super::copy::buttons(s, k, Wanted::Changed, ButtonVariant::Neutral);
    let rows = vec![setting(
        theme,
        "setting-copy-settings",
        &ui::case_names(low, "Settings that aren’t defaults"),
        String::new(),
        row().gap(metrics::SPACE_2).children(buttons),
    )];
    col()
        .w_full()
        .child(super::subheading(
            theme,
            &ui::case_names(low, "Config file"),
        ))
        .child(group(theme, "copy-group", rows))
}

/// The folders that answer a setting of the app differently.
pub(super) fn exceptions<T>(
    s: &State,
    said: fn(&WorkspacePrefs) -> Option<T>,
) -> Vec<(PathBuf, T)> {
    known_workspaces(s)
        .into_iter()
        .filter_map(|(path, _)| {
            let value = said(&s.ui.prefs.workspace_prefs(&path))?;
            Some((path, value))
        })
        .collect()
}

// ---- A folder's page ------------------------------------------------------------------------

fn switch(
    s: &State,
    path: &Path,
    key: &str,
    label: &str,
    on: bool,
    field: fn(&mut WorkspacePrefs) -> &mut bool,
    k: &Kit,
) -> El {
    let target = path.to_path_buf();
    Switch::new(on)
        .label(ui::case_names(s.ui.prefs.lowercase_ui, label))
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
        .key(key.to_owned())
}

/// What a folder's page calls the setting `name`.
pub(super) fn label(name: &str) -> &str {
    match name {
        "keybindings" => "Keybindings",
        "displayMath" => "Display math",
        "justfileEnabled" => "Use justfile actions",
        "buildRecipe" => Action::Build.label(),
        "exportRecipe" => Action::Export.label(),
        "cleanRecipe" => Action::Clean.label(),
        "dailyNotes" => "Daily notes",
        "dailyLog" => "Daily log",
        "typst" => "Typst",
        "tectonic" => "Tectonic",
        "backups" => "Backups",
        "backupMinutes" => "How often",
        "backupsWhenClosed" => "Keep backing up when Hibi is closed",
        other => other,
    }
}

/// The mark for one of `path`'s own settings.
pub(crate) fn mark(s: &State, k: &Kit, path: &Path, name: &'static str, control: El) -> El {
    let place = Place::Workspace(workspace_key(path), name);
    super::from_config::control(s, k, place, control)
}

/// Daily notes, with what they are named and whether today's lists what changed.
fn daily_row(s: &State, path: &Path, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let wp = s.ui.prefs.workspace_prefs(path);
    let low = s.ui.prefs.lowercase_ui;
    let place = Place::Workspace(workspace_key(path), "dailyLog");
    let lists = |log: bool| {
        if log {
            "and lists what you changed"
        } else {
            "without listing changes"
        }
    };
    let choices = [true, false].map(|log| {
        let target = path.to_path_buf();
        Choice::new(
            lists(log),
            log == wp.daily_log,
            move |s: &mut State, _: &mut Tx| {
                change(s, |prefs| {
                    prefs.edit_workspace(&target, |w| w.daily_log = log);
                });
            },
        )
        .note(if log {
            "Links the notes you change in today’s note"
        } else {
            ""
        })
    });
    let pointed = points_at(s, "dailyLog");
    let says = Sentence::new("ws-daily-says", low);
    let says = if wp.daily_notes || pointed {
        let says = if wp.daily_notes {
            says
        } else {
            says.say("When on: ")
        };
        let says = match s.ui.evidence.as_ref().filter(|e| e.path == path) {
            Some(found) if found.count > 0 => says
                .say(&format!("{} so far, named like ", found.count))
                .code(&found.today),
            Some(found) => says.say("Named like ").code(&found.today),
            None => says.say("A note for each day"),
        };
        says.say(", ").word(
            Word::new(
                "dailyLog",
                "Daily log",
                ui::case_names(low, lists(wp.daily_log)),
            )
            .as_written()
            .help(super::word_help(s, &place))
            .choices(choices),
        )
    } else {
        match crate::commands::keys(s, "open-today") {
            Some(keys) => says.say("A note for each day, opened with ").name(keys),
            None => says.say("A note for each day, opened from the File menu"),
        }
    };
    let says = says.build(s, theme, k, overlays);
    let control = mark(
        s,
        k,
        path,
        "dailyNotes",
        switch(
            s,
            path,
            "ws-daily-notes",
            "Daily notes",
            wp.daily_notes,
            |w| &mut w.daily_notes,
            k,
        ),
    );
    setting_with_detail(
        theme,
        "ws-setting-daily-notes",
        &ui::case_names(low, "Daily notes"),
        Some(says),
        super::beside_word(s, k, place, "dailyLog", "Daily log", control),
    )
}

/// Daily notes, backups and how math is read.
fn folder_rows(s: &State, path: &Path, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> Vec<El> {
    let wp = s.ui.prefs.workspace_prefs(path);
    let low = s.ui.prefs.lowercase_ui;
    let math_path = path.to_path_buf();
    let math = SegmentedControl::new(
        &["LaTeX", "Typst"],
        Some(usize::from(wp.typst_display_math)),
    )
    .label(ui::case_names(low, "Display math"))
    .fit()
    .on_pick(move |s: &mut State, i: usize, _: &mut Tx| {
        change(s, |prefs| {
            prefs.edit_workspace(&math_path, |wp| wp.typst_display_math = i == 1)
        });
    })
    .build(k)
    .key("ws-math");
    vec![
        daily_row(s, path, theme, k, overlays),
        crate::backups::settings::row(s, path, theme, k, overlays),
        setting_with_detail(
            theme,
            "ws-display-math",
            &ui::case_names(low, "Display math"),
            Some(code_detail(
                theme,
                &format!("{} ", ui::case_names(low, "The language of")),
                "$$",
                &format!(
                    " {} LaTeX.",
                    ui::case_names(low, "blocks. Inline math is always")
                ),
            )),
            mark(s, k, path, "displayMath", math),
        ),
    ]
}

const ACTIONS: [(Action, &str, &str); 3] = [
    (Action::Build, "buildRecipe", "Build runs "),
    (Action::Export, "exportRecipe", ", export runs "),
    (Action::Clean, "cleanRecipe", " and clean runs "),
];

/// The folder's justfile, when it has one: whether to use it, and in its sentence which recipe
/// does what.
fn build_section(
    s: &State,
    path: &Path,
    theme: &Colors,
    k: &Kit,
    overlays: &mut Vec<El>,
) -> Option<El> {
    let file = justfile::find(path)?;
    let file = file.file_name().unwrap_or_default().to_string_lossy();
    let low = s.ui.prefs.lowercase_ui;
    let enabled = s.ui.prefs.workspace_prefs(path).justfile_enabled;
    let recipes = justfile::recipes(path);
    let pointed = ACTIONS.iter().any(|(_, name, _)| points_at(s, name));
    let mut says = Sentence::new("ws-justfile-says", low);
    if enabled || pointed {
        if !enabled {
            says = says.say("When on: ");
        }
        for (action, name, before) in ACTIONS {
            says = says
                .say(before)
                .word(recipe_word(s, path, action, name, &recipes));
        }
    } else {
        says = says
            .say("Runs recipes from this folder’s ")
            .code(file.into_owned());
    }
    let says = says.build(s, theme, k, overlays);
    let control = mark(
        s,
        k,
        path,
        "justfileEnabled",
        switch(
            s,
            path,
            "ws-justfile-enabled",
            "Use justfile actions",
            enabled,
            |w| &mut w.justfile_enabled,
            k,
        ),
    );
    let control = ACTIONS
        .into_iter()
        .rev()
        .fold(control, |control, (action, name, _)| {
            let place = Place::Workspace(workspace_key(path), name);
            super::beside_word(s, k, place, name, action.label(), control)
        });
    let rows = vec![setting_with_detail(
        theme,
        "ws-justfile-row",
        &ui::case_names(low, "Use justfile actions"),
        Some(says),
        control,
    )];
    let status = s
        .just
        .running
        .as_ref()
        .map(|name| {
            code_detail(
                theme,
                &format!("{} ", ui::case_names(low, "Running")),
                &format!("just {name}"),
                "…",
            )
        })
        .or_else(|| {
            s.just.last.as_ref().map(|(name, res)| match res {
                Ok(output) => col()
                    .gap(metrics::SPACE_1)
                    .child(
                        code_detail(
                            theme,
                            &format!("{} ", ui::case_names(low, "Finished")),
                            &format!("just {name}"),
                            ".",
                        )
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
    Some(
        col()
            .w_full()
            .child(subheading(theme, &ui::case_names(low, "Build")))
            .child(group(theme, "ws-justfile-group", rows))
            .children(status.map(|st| st.key("ws-justfile-status").mt(metrics::SPACE_3))),
    )
}

/// The recipe `action` runs, with the others it could and a way to run it now.
fn recipe_word(
    s: &State,
    path: &Path,
    action: Action,
    name: &'static str,
    recipes: &[String],
) -> Word {
    let low = s.ui.prefs.lowercase_ui;
    let wp = s.ui.prefs.workspace_prefs(path);
    let chosen = action.recipe(&wp).map(str::to_owned);
    let settled = action.settled(&wp, recipes);
    let mut unchosen = wp.clone();
    match action {
        Action::Build => unchosen.build_recipe = None,
        Action::Export => unchosen.export_recipe = None,
        Action::Clean => unchosen.clean_recipe = None,
    }
    // What leaving it unchosen comes to: the recipe named for the action, or asking.
    let named = action.settled(&unchosen, recipes);
    let choose = |recipe: Option<String>| {
        let target = path.to_path_buf();
        move |s: &mut State, _: &mut Tx| {
            let recipe = recipe.clone();
            change(s, |prefs| {
                prefs.edit_workspace(&target, |w| match action {
                    Action::Build => w.build_recipe = recipe,
                    Action::Export => w.export_recipe = recipe,
                    Action::Clean => w.clean_recipe = recipe,
                });
            });
        }
    };
    let asks = "a recipe you pick";
    let unsaid = match &named {
        Some(_) => Choice::new("found by its name", chosen.is_none(), choose(None)),
        None => Choice::new(asks, chosen.is_none(), choose(None)).note("Asks the first time"),
    };
    // A chosen recipe the justfile no longer has is still shown and marked.
    let gone = chosen
        .clone()
        .filter(|recipe| !recipes.contains(recipe))
        .into_iter();
    let mut choices: Vec<Choice> = gone
        .chain(recipes.iter().cloned())
        .map(|recipe| {
            let checked = chosen.as_ref() == Some(&recipe);
            let run = choose(Some(recipe.clone()));
            Choice::new(recipe, checked, run).as_written()
        })
        .collect();
    choices.push(unsaid);
    if let Some(recipe) = settled.clone() {
        let target = path.to_path_buf();
        choices.push(
            Choice::action(
                format!("{} {recipe}", ui::case_names(low, "Run")),
                move |s: &mut State, _: &mut Tx| {
                    justfile::run_recipe(s, target.clone(), recipe.clone());
                },
            )
            .as_written()
            .blocked(s.just.running.is_some()),
        );
    }
    let place = Place::Workspace(workspace_key(path), name);
    let value = settled.unwrap_or_else(|| ui::case_names(low, asks));
    Word::new(name, action.label(), value)
        .as_written()
        .help(super::word_help(s, &place))
        .choices(choices)
}

fn choose_compiler(tx: &mut Tx, path: PathBuf, engine: Engine, directory: PathBuf) {
    let options = FileDialogOptions {
        title: format!("Choose {} for this workspace", engine.label()),
        directory: Some(directory),
        ..Default::default()
    };
    tx.open_files(options, move |s: &mut State, result, _| {
        if let Ok(Some(paths)) = result
            && let Some(bin) = paths.into_iter().next()
        {
            change(s, |prefs| {
                prefs.edit_workspace(&path, |w| match engine {
                    Engine::Typst => w.typst = Some(bin.clone()),
                    Engine::Latex => w.tectonic = Some(bin.clone()),
                    Engine::Pandoc => {}
                });
            });
            s.typeset.look_again();
        }
    });
}

fn keys_row(s: &State, path: &Path, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let chosen = s.ui.prefs.workspace_prefs(path).keys;
    let target = path.to_path_buf();
    let select = Select::options(
        "workspace-keys",
        Keybindings::ALL
            .map(|keys| SelectOption::new(keys.id(), ui::case_names(low, keys.label()))),
    )
    .label(ui::case_names(low, "Keybindings"))
    .current(Some(chosen.map_or("", Keybindings::id)))
    .appearance(SelectAppearance::Field)
    .width(120.0)
    .open_state(&s.ui.workspace_keys_select, |s: &mut State| {
        &mut s.ui.workspace_keys_select
    })
    .on_choose(move |s: &mut State, id: &str, _: &mut Tx| {
        change(s, |prefs| {
            prefs.edit_workspace(&target, |wp| wp.keys = Keybindings::from_id(id))
        });
    });
    let target = path.to_path_buf();
    let reset = ui::tool(
        "ws-keys-reset",
        &ui::case_names(low, "Same as everywhere"),
        &icons::RESET,
        false,
        k,
    )
    .on_press(move |s: &mut State, _: &mut Tx| {
        change(s, |prefs| {
            prefs.edit_workspace(&target, |wp| wp.keys = None)
        });
    });
    setting(
        theme,
        "ws-keys",
        &ui::case_names(low, "Keybindings"),
        format!(
            "{} {}",
            ui::case_names(low, s.ui.prefs.editor.keys.label()),
            ui::case_names(low, "everywhere else.")
        ),
        row()
            .gap(metrics::SPACE_2)
            .center_y()
            .child(reset)
            .child(mark(
                s,
                k,
                path,
                "keybindings",
                ui::select(select, k, overlays),
            )),
    )
}

/// The app's own settings that this folder answers differently, and a way to add one.
fn different_rows(
    s: &State,
    path: &Path,
    theme: &Colors,
    k: &Kit,
    overlays: &mut Vec<El>,
) -> Vec<El> {
    let wp = s.ui.prefs.workspace_prefs(path);
    let low = s.ui.prefs.lowercase_ui;
    let mut rows = Vec::new();
    if wp.keys.is_some() {
        rows.push(keys_row(s, path, theme, k, overlays));
    }
    if wp.typst.is_some() {
        rows.push(compiler_row(s, path, Engine::Typst, theme, k));
    }
    if wp.tectonic.is_some() {
        rows.push(compiler_row(s, path, Engine::Latex, theme, k));
    }
    let more: Vec<SelectOption> = [
        ("keys", "Keybindings", wp.keys.is_none()),
        ("typst", "Typst compiler", wp.typst.is_none()),
        ("tectonic", "Tectonic compiler", wp.tectonic.is_none()),
    ]
    .into_iter()
    .filter(|(_, _, free)| *free)
    .map(|(id, label, _)| SelectOption::new(id, ui::case_names(low, label)))
    .collect();
    if more.is_empty() {
        return rows;
    }
    let target = path.to_path_buf();
    let add = Select::options("ws-add", more)
        .label(ui::case_names(low, "Change a setting here"))
        .placeholder(ui::case_names(low, "Change a setting…"))
        .current(None)
        .appearance(SelectAppearance::Field)
        .width(184.0)
        .open_state(&s.ui.add_select, |s: &mut State| &mut s.ui.add_select)
        .on_choose(move |s: &mut State, id: &str, tx: &mut Tx| {
            let path = target.clone();
            match id {
                "keys" => {
                    let keys = s.ui.prefs.editor.keys;
                    change(s, |prefs| {
                        prefs.edit_workspace(&path, |wp| wp.keys = Some(keys))
                    });
                }
                "typst" => choose_compiler(tx, path.clone(), Engine::Typst, path),
                "tectonic" => choose_compiler(tx, path.clone(), Engine::Latex, path),
                _ => {}
            }
        });
    let label = if rows.is_empty() {
        "Same as everywhere"
    } else {
        "The rest is the same as everywhere"
    };
    rows.push(
        row()
            .key("ws-same")
            .w_full()
            .min_h(56.0)
            .center_y()
            .child(
                text(ui::case_names(low, label))
                    .font(UI)
                    .color(color(theme.muted)),
            )
            .child(spacer())
            .child(ui::select(add, k, overlays)),
    );
    rows
}

fn notice(theme: &Colors, title: &str, detail: El, action: El) -> El {
    row()
        .key("ws-notice")
        .role("alert")
        .w_full()
        .gap(metrics::SPACE_4)
        .center_y()
        .px(metrics::SPACE_4)
        .py(metrics::SPACE_3)
        .mb(metrics::SPACE_5)
        .radius(metrics::RADIUS_POPOVER)
        .fill(color(theme.status_danger).alpha(0.08))
        .border(1.0, color(theme.status_danger).alpha(0.35))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(title.to_owned())
                        .font(TextStyle {
                            weight: 500.0,
                            ..UI
                        })
                        .color(color(theme.ink)),
                )
                .child(detail),
        )
        .child(action)
}

fn page_heading(s: &State, path: &Path, theme: &Colors, k: &Kit) -> El {
    let place = display_path(path);
    let end = place.len();
    let target = path.to_path_buf();
    let open = s.workspace.as_ref().is_some_and(|ws| ws.root == path);
    row()
        .w_full()
        .min_h(metrics::CONTROL_HEIGHT)
        .mb(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .center_y()
        .child(
            text(folder_name(path))
                .key("ws-name")
                .font(TextStyle::new(type_scale::HEADING, 500.0).family(SANS))
                .color(color(theme.ink))
                .truncate()
                .shrink_by(0.0)
                .max_w(320.0),
        )
        .child(
            ui::path(text(place).font(UI), 0..end, theme)
                .key("ws-path")
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(spacer())
        .children((!open && path.is_dir()).then(|| {
            Button::new(ui::case_names(s.ui.prefs.lowercase_ui, "Open"))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.ui.open = false;
                    s.switch_workspace(&target, tx);
                })
                .build(k)
                .key("ws-open")
        }))
}

pub(super) fn page(s: &State, path: &Path, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let out = col()
        .key("workspace-detail")
        .w_full()
        .child(page_heading(s, path, theme, k))
        .children(super::from_config::lines(s, theme));
    match trouble(s, path) {
        Some(Trouble::Missing) => {
            let gone = path.to_path_buf();
            let forget = Button::new(ui::case_names(low, "Remove from list"))
                .on_press(move |s: &mut State, _: &mut Tx| {
                    s.forget_workspace(&gone);
                    s.ui.selected_workspace = None;
                })
                .build(k)
                .key("ws-forget");
            return out.child(notice(
                theme,
                &ui::case_names(low, "This folder isn’t there"),
                detail_text(
                    theme,
                    ui::case_names(
                        low,
                        "It may have moved, or be on a disk that isn’t connected.",
                    ),
                ),
                forget,
            ));
        }
        Some(Trouble::Broken) => {
            let file = path.join(".hibi/workspace.json");
            let show = Button::new(ui::case_names(low, "Show in Finder"))
                .on_press(move |s: &mut State, tx: &mut Tx| s.reveal(&file, tx))
                .build(k)
                .key("ws-reveal");
            let rows = folder_rows(s, path, theme, k, overlays);
            return out
                .child(notice(
                    theme,
                    &ui::case_names(low, "Hibi can’t read this folder’s settings"),
                    path_detail(
                        theme,
                        "",
                        Path::new(".hibi/workspace.json"),
                        &ui::case_names(
                            low,
                            " isn’t valid. The defaults are in use until it is fixed.",
                        ),
                    ),
                    show,
                ))
                .child(
                    col()
                        .w_full()
                        .opacity(0.5)
                        .inert()
                        .child(group(theme, "ws-folder", rows)),
                );
        }
        None => {}
    }
    let mut out = out.child(
        group(theme, "ws-folder", folder_rows(s, path, theme, k, overlays)).mb(metrics::SPACE_5),
    );
    if let Some(section) = build_section(s, path, theme, k, overlays) {
        out = out.child(section.mb(metrics::SPACE_5));
    }
    out.child(subheading(theme, &ui::case_names(low, "Different here")))
        .child(group(
            theme,
            "ws-different",
            different_rows(s, path, theme, k, overlays),
        ))
}

fn compiler_row(s: &State, path: &std::path::Path, engine: Engine, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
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
            &ui::case_names(low, if chosen.is_some() { "Override: " } else { "" }),
            &tool.path,
            "",
        ),
        (None, Some(bin)) => path_detail(theme, &ui::case_names(low, "No executable at "), bin, ""),
        (None, None) => detail_text(
            theme,
            ui::case_names(low, format!("Couldn’t find {label}.")),
        ),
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
        .child(super::dependencies::refresh(
            k,
            engine,
            s.ui.prefs.lowercase_ui,
        ))
        .children(chosen.is_some().then(|| {
            Button::new(ui::case_names(low, "Use default"))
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
            Button::new(ui::case_names(
                low,
                if chosen.is_some() || found.is_some() {
                    "Change…"
                } else {
                    "Choose…"
                },
            ))
            .on_press(move |_: &mut State, tx: &mut Tx| {
                choose_compiler(tx, pick_path.clone(), engine, directory.clone());
            })
            .build(k)
            .key(format!("ws-{key}-choose")),
        );
    setting_with_detail(
        theme,
        &format!("ws-setting-{key}"),
        label,
        Some(status),
        mark(
            s,
            k,
            path,
            match engine {
                Engine::Latex => "tectonic",
                _ => "typst",
            },
            controls,
        ),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_folder_setting_has_a_name() {
        for setting in hibi_workspace::settings::WORKSPACE {
            assert_ne!(super::label(setting.key), setting.key, "{}", setting.key);
        }
    }
}
