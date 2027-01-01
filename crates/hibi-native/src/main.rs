mod backups;
mod block_drag;
mod blocks;
mod buffer;
mod commands;
mod config_file;
#[cfg(target_os = "macos")]
mod control_tab;
mod daily;
mod destinations;
mod disk;
mod editing;
mod editor_find;
mod explorer;
mod export;
mod files;
mod formatting;
mod frontmatter;
mod frontmatter_panel;
mod helix;
mod history;
mod history_compose;
mod history_diff;
mod history_list;
mod history_points;
mod history_source;
mod history_text;
mod history_timeline;
mod history_view;
mod icons;
mod incremental;
mod justfile;
mod launch;
mod link_updates;
mod linked;
mod links;
mod menus;
mod modes;
mod moves;
mod navigation;
mod note_index;
mod open_tabs;
mod other_file;
mod palette;
mod panes;
mod peek;
mod picked;
mod prefs;
mod preview;
mod recovery;
mod remote;
#[cfg(test)]
mod schema_tests;
mod session;
mod settings;
#[cfg(test)]
mod settings_tests;
mod shell;
mod sidebar;
mod slash;
mod snapshot;
mod split_drag;
mod status;
mod suggest;
mod tab_groups;
mod tab_motion;
mod tabs;
#[cfg(test)]
mod tests;
mod ui;
mod undo_history;
mod undo_tree;
mod update;
mod view_motion;
mod vim;
mod wiki_menu;
mod workspace;
mod workspace_prefs;

use std::path::Path;
use std::process::ExitCode;

use hibi_theme::{DEFAULT_DARK, DEFAULT_LIGHT, Mode, Rgba8, type_scale};
use rune::{
    App, AppSpec, CloseResponse, Color, Cx, El, Family, FontSmoothing, QuitResponse, TextStyle, col,
};

use session::State;

const GEIST: &[u8] = include_bytes!("../../../assets/fonts/Geist-Variable.ttf");
const GEIST_MONO: &[u8] = include_bytes!("../../../assets/fonts/GeistMono-Variable.ttf");
const SANS: Family = Family::Named(type_scale::FONT_UI);
const UI: TextStyle = TextStyle::new(type_scale::UI, 400.0).family(SANS).lh(18.0);
const BODY: TextStyle = TextStyle::new(type_scale::EDITOR, 400.0)
    .family(preview::task::EDITOR_FAMILY)
    .lh(type_scale::EDITOR * preview::LEADING);
const MONO: TextStyle = TextStyle::new(type_scale::EDITOR * 0.9, 400.0)
    .family(Family::Named(type_scale::FONT_MONO))
    .lh(type_scale::EDITOR * preview::LEADING);
#[cfg(test)]
const EDITOR: &str = "note-editor";
const DEFAULT_THEME: &str = hibi_workspace::settings::DEFAULT_DARK;
const TITLEBAR_HEIGHT: f32 = 36.0;

fn color(value: Rgba8) -> Color {
    Color::srgba_u8(value.r, value.g, value.b, value.a)
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    cx.default_transition(rune::Transition::none());
    // Follow the system live: `system_dark` changes mark the view dirty, so this reruns.
    let scheme = s.ui.scheme(cx.system_dark());
    let theme = &scheme.colors;
    let kit = ui::kit(scheme);
    let ring = if s.ui.prefs.focus_outlines {
        color(theme.accent)
    } else {
        Color::TRANSPARENT
    };
    cx.focus_ring(2.0, -2.0, ring);
    let mut overlays = Vec::new();
    let body = if s.ui.open {
        settings::screen(s, cx, scheme, &kit, &mut overlays)
    } else {
        panes::pages(s, cx, theme, &kit)
    };

    let base = col()
        .w_full()
        .h_full()
        // Handle document shortcuts before the text field interprets modified arrows.
        .on_key_preview(commands::on_key)
        .fill(color(theme.background))
        .child(if s.zen && !s.ui.open {
            shell::zen_bar(theme, &kit)
        } else {
            shell::header(s, cx, theme, &kit, &mut overlays)
        });
    let base = if s.ui.open {
        base.child(body)
    } else {
        base.child(
            rune::row()
                .key("content")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .children((!s.zen).then(|| sidebar::sidebar(s, cx, theme, &kit)))
                // The bar belongs to the page, so the sidebar runs the window's full height.
                .child(
                    col()
                        .key("page")
                        .drawn_rect_into(&s.panes.drag.page)
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .children(formatting::toolbar(s, cx, theme, &kit))
                        .child(body)
                        .children(shell::footer(s, theme))
                        .children(split_drag::preview(s, theme)),
                )
                .children((!s.zen).then(|| sidebar::right(s, cx, theme, &kit))),
        )
    };
    if s.confirm_quit {
        shell::confirm_quit(&kit, &mut overlays);
    } else if s.recovery.offering() {
        recovery::overlay(s, theme, cx.window_size(), &kit, &mut overlays);
    } else if s.history.open() {
        history::overlay(s, cx, theme, &kit, &mut overlays);
    } else if s.properties.is_some() {
        frontmatter_panel::overlay(s, &kit, &mut overlays);
    } else if s.export.dialog.is_some() {
        export::overlay(s, &kit, &mut overlays);
    } else if s.ui.word_count_open {
        status::overlay(s, theme, &kit, &mut overlays);
    } else if s.modes.command_open() {
        modes::overlay(s, &kit, &mut overlays);
    } else {
        helix::overlay(s, cx, theme, &kit, &mut overlays);
        slash::overlay(s, cx, theme, &kit, &mut overlays);
        wiki_menu::overlay(s, cx, theme, &kit, &mut overlays);
        daily::menu::overlay(s, cx, theme, &kit, &mut overlays);
        palette::overlay(s, cx, theme, &kit, &mut overlays);
        peek::overlay(s, cx, theme, &kit, &mut overlays);
        settings::offer::overlay(s, theme, &kit, &mut overlays);
        config_file::overlay(s, theme, &kit, &mut overlays);
        backups::panel::overlay(s, cx, &kit, &mut overlays);
        backups::connect::overlay(s, theme, &kit, &mut overlays);
        menus::overlay(s, theme, &kit, &mut overlays);
        remote::overlay(s, cx, theme, &kit, &mut overlays);
    }
    s.ui.window_height.set(cx.window_size().1);
    rune_kit::root(base, overlays)
}

fn main() -> ExitCode {
    if std::env::var_os("HIBI_BENCH_BLANK").is_some() {
        AppSpec::<()>::without_init("Rune baseline", (1050.0, 720.0), |_, _| {
            col().w_full().h_full().fill(Color::BLACK).into()
        })
        .with_state(())
        .run();
        return ExitCode::SUCCESS;
    }
    // For tools/install-native, which has no other way to swap two folders in one step.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "swap-bundles")
    {
        let paths: Vec<_> = std::env::args_os().skip(2).collect();
        let [from, to] = paths.as_slice() else {
            eprintln!("usage: hibi-native swap-bundles NEW INSTALLED");
            return ExitCode::from(2);
        };
        return match update::bundle::swap(Path::new(from), Path::new(to)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("Hibi: Couldn’t put the app in place. {err}");
                ExitCode::FAILURE
            }
        };
    }
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == "open") && args.any(|a| a == "--help" || a == "-h") {
        println!("{}", launch::USAGE);
        return ExitCode::SUCCESS;
    }
    let request = match launch::parse(std::env::args_os().skip(1)) {
        Ok(request) => request,
        Err(err) => {
            eprintln!("Hibi: {err}\n{}", launch::USAGE);
            return ExitCode::from(2);
        }
    };
    // Keep scripted runs and demo scenes independent of the user's settings and workspace.
    let capture = rune::is_headless() || std::env::args_os().any(|arg| arg == "--scene");
    // A running Hibi does the opening. Captures and checks do it here.
    if let Some(request) = request.as_ref().filter(|r| !capture && !r.check) {
        let Some(folder) = hibi_workspace::Recents::default_directory() else {
            eprintln!("Hibi: There is no folder to reach the app through.");
            return ExitCode::FAILURE;
        };
        let args: Option<Vec<String>> = std::env::args_os()
            .skip(1)
            .map(|arg| arg.into_string().ok())
            .collect();
        let Some(args) = args else {
            eprintln!("Hibi: A name isn’t valid UTF-8.");
            return ExitCode::from(2);
        };
        if !remote::is_the_app(&folder) {
            return remote::command(&folder, &args, request.background);
        }
    }
    // A Hibi that restarted to update left its session to be taken up here. The copy made to
    // try a new build instead opens what it is told to, and nothing else of the person's.
    let trying = std::env::var_os(update::handover::TRY);
    let resumed = std::env::var_os(update::handover::RESUME);
    // SAFETY: no other thread has started. Programs Hibi starts must not see either.
    unsafe {
        std::env::remove_var(update::handover::TRY);
        std::env::remove_var(update::handover::RESUME);
    }
    let data = hibi_workspace::Recents::default_directory().filter(|_| !capture);
    let (arrived, session) = match data
        .as_deref()
        .map(|data| update::handover::arrive(data, resumed.map(Into::into)))
    {
        Some(update::handover::Arrival::Duplicate) => return ExitCode::SUCCESS,
        Some(update::handover::Arrival::Restart(dir, session)) => (Some(dir), session),
        Some(update::handover::Arrival::None) | None => (None, None),
    };
    // Named notes say what to open, so the variable for one note has no say.
    let path = std::env::var_os("HIBI_NOTE").filter(|_| request.is_none());
    let mut state = match State::load(path.as_deref().map(Path::new)) {
        Ok(state) => state,
        Err(err) => {
            eprintln!("Hibi: {err}");
            return ExitCode::FAILURE;
        }
    };
    let mut recovery_folder = None;
    let mut tabs_folder = None;
    // A capture shows the same thing on every Mac, so it reads a config file only when
    // HIBI_CONFIG names one.
    let config_path = (!capture || std::env::var_os("HIBI_CONFIG").is_some())
        .then(prefs::Config::default_path)
        .flatten();
    let config = prefs::read_config(config_path.as_deref(), None);
    state.config_file.path = config_path;
    if capture {
        state.ui.adopt(prefs::Prefs::load_with(None, config));
    } else {
        let mut prefs = prefs::Prefs::load_with(prefs::Prefs::default_path(), config);
        if let Some(home) = std::env::home_dir() {
            let support = home.join("Library/Application Support");
            prefs.import_electron_hotkeys(&support);
            state.export.support = Some(support);
        }
        state.use_prefs(prefs);
        state.backups.closed.host = backups::closed::Host::of_this_app();
        state.backups.gh = backups::connect::GhFrom::System;
        if let Some(dir) = hibi_workspace::Recents::default_directory() {
            state.use_recents(hibi_workspace::Recents::new(&dir));
            state.use_history(dir.join("history"));
            tabs_folder = Some(dir.join("tabs"));
            // A session puts the tabs back itself, so opening its workspace mustn't.
            if session.is_none() {
                state.use_open_tabs(dir.join("tabs"));
            }
            state.update.host = update::Host::of_this_app(&dir);
            state.update.arrived = arrived.map(|dir| (dir, 0));
            state.remote.folder = Some(dir.clone());
            recovery_folder = Some(dir.join("recovery"));
        }
    }
    if let Some(session) = &session {
        update::handover::take_up(
            &mut state,
            session,
            recovery_folder.take(),
            tabs_folder.take(),
        );
    } else if path.is_none() && (!capture || request.is_some()) {
        // HIBI_WORKSPACE opens a folder for this run. Otherwise reopen the last one.
        let asked = request.as_ref().and_then(|r| r.workspace.clone());
        match asked
            .map(Into::into)
            .or_else(|| std::env::var_os("HIBI_WORKSPACE"))
        {
            Some(dir) => {
                if let Err(err) = state.open_workspace(Path::new(&dir)) {
                    eprintln!("Hibi: Couldn’t open workspace {dir:?}. {err}");
                    if request.is_some() {
                        return ExitCode::FAILURE;
                    }
                }
            }
            None if state.ui.prefs.reopen_workspace => state.restore_workspace(),
            None => {}
        }
    }
    if let Some(request) = request {
        let cwd = std::env::current_dir().unwrap_or_default();
        let opened = launch::resolve(&state, &request, &cwd).and_then(|resolved| {
            if request.check {
                for path in &resolved.paths {
                    println!("{}", path.display());
                }
                Ok(())
            } else {
                state.open_request(&resolved, request.add)
            }
        });
        if let Err(err) = opened {
            eprintln!("Hibi: {err}");
            return ExitCode::FAILURE;
        }
        if request.check {
            return ExitCode::SUCCESS;
        }
    }
    // After the workspace, so recovered notes are the ones in front.
    if let Some(folder) = recovery_folder {
        state.use_recovery(folder);
    }
    if let Some(list) = trying {
        let notes: Vec<String> = std::fs::read(list)
            .ok()
            .and_then(|list| serde_json::from_slice(&list).ok())
            .unwrap_or_default();
        state.samples();
        for note in notes {
            if let Err(err) = state.open_file(Path::new(&note)) {
                eprintln!("Hibi: Couldn’t open {note}. {err}");
            }
        }
    }
    if let Ok(id) = std::env::var("HIBI_THEME") {
        if let Some(scheme) = hibi_theme::colorscheme(&id) {
            state.ui.forced = Some(scheme.id);
        } else {
            eprintln!("Hibi: Unknown theme {id:?}, using your saved colorscheme.");
        }
    }
    if std::env::var_os("HIBI_BENCH_ZEN").is_some() {
        state.zen = true;
    }
    let app = app(state);
    #[cfg(target_os = "macos")]
    if !rune::is_headless() {
        control_tab::watch(app.handle());
    }
    app.run();
    ExitCode::SUCCESS
}

/// The Settings screen over the sample notes with default preferences, whatever is saved.
fn settings_scene(s: &mut State, mode: Mode, section: settings::Section) {
    s.ui = settings::Ui::new(prefs::Prefs::default());
    s.ui.prefs.mode = mode;
    s.ui.open = true;
    s.ui.section = section;
    s.samples();
}

/// Settings over a workspace without daily notes, with another one known.
fn settings_workspace_scene(s: &mut State, section: settings::Section) {
    daily::scene(s);
    let root = s.workspace.as_ref().unwrap().root.clone();
    s.ui.prefs.edit_workspace(&root, |w| w.daily_notes = false);
    s.recent = vec![root, "/Users/me/courses/math-3012".into()];
    s.ui.prefs.mode = Mode::Dark;
    s.ui.open = true;
    s.ui.section = section;
}

fn app(mut state: State) -> App<State> {
    state.visit();
    let menu = commands::menu(&state.ui.keymap, false, daily::enabled(&state));
    let slot = state.ui.menu_slot.clone();
    let placement = state.update.placement;
    let spec = AppSpec::<State> {
        min_size: Some((680.0, 420.0)),
        fonts: &[GEIST, GEIST_MONO, preview::task::FONT],
        families: (type_scale::FONT_UI, type_scale::FONT_MONO),
        on_key: Some(commands::on_key),
        setup: Some(|s, waker| {
            s.images.attach_waker(waker.clone());
            s.typeset.attach_waker(waker.clone());
            s.just.attach_waker(waker.clone());
            s.daily.attach_waker(waker.clone());
            s.backups.attach_waker(waker.clone());
            s.open_tabs.writer.waker = Some(waker.clone());
            s.config_file
                .watch(s.ui.prefs.config().clone(), waker.clone());
            let wake = waker.clone();
            s.listen_for_commands(move || wake());
            s.update.watch(waker.clone());
            s.attach_waker(waker);
        }),
        poll: Some(|s, now, tx| {
            // Settings keeps the window frame in step; the workspace drains file changes and autosaves.
            let configured = config_file::poll(s, now, tx);
            let synced = settings::poll(s, now, tx) || configured;
            let images = s.images.decoded() | s.typeset.receive();
            let workspace = s.poll(now, tx);
            let exported = export::poll(s, now, tx);
            let recovered = recovery::poll(s, now);
            let logged = daily::poll(s, now, tx);
            let just = s.just.poll();
            let backed = backups::poll(s, now, tx);
            let remote = s.poll_remote(now, tx);
            let tabs = tab_motion::poll(s, now, tx);
            let groups = tab_groups::poll(s, now, tx);
            let panes = panes::poll(s, now, tx);
            let updated = update::poll(s, now, tx);
            if just && let Some((_, Err(err))) = &s.just.last {
                s.error = Some(err.clone());
            }
            let offered = settings::offer::poll(s, now, tx);
            let hist = history::poll(s, now, tx);
            sidebar::poll(s, now, tx)
                || hist
                || offered
                || workspace
                || synced
                || images
                || exported
                || remote
                || tabs
                || groups
                || panes
                || recovered
                || logged
                || just
                || backed
                || updated
        }),
        scenes: &[
            ("samples", State::samples),
            ("tab-links", tab_motion::scene),
            ("tabs-selected", tabs::scene),
            ("tabs-selected-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                tabs::scene(s);
            }),
            ("tabs-groups", tab_groups::scene),
            ("tabs-groups-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                tab_groups::scene(s);
            }),
            ("tabs-group-menu", |s| {
                tab_groups::scene(s);
                let id = s.tab_groups()[0].look.id;
                let at = rune::PointerPress { x: 380.0, y: 34.0 };
                menus::open(s, menus::Target::TabGroup(id), at);
            }),
            ("tabs-group-name", tab_groups::naming_scene),
            ("tabs-group-add", |s| {
                tab_groups::scene(s);
                menus::add_to_group_scene(s);
            }),
            ("tabs-pinned", |s| {
                tabs::scene(s);
                s.clear_picked();
                s.set_pinned(&[session::Tab::Note(2), session::Tab::Note(0)], true);
            }),
            ("tabs-menu", |s| {
                tabs::scene(s);
                let picked = menus::Target::Tabs(s.picked_tabs());
                menus::open(s, picked, rune::PointerPress { x: 300.0, y: 30.0 });
            }),
            ("tabs-arrived", |s| {
                tabs::scene(s);
                s.clear_picked();
                remote::scene(s);
            }),
            ("tabs-arrived-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                tabs::scene(s);
                s.clear_picked();
                remote::scene(s);
            }),
            ("zen-word-count", |s| {
                s.samples();
                s.zen = true;
                let edit = &mut s.notes[0].edit;
                let start = edit.text.find("A quieter desk").unwrap();
                edit.set_selection(start, start + "A quieter desk".len());
                s.ui.word_count_open = true;
            }),
            ("sidebar-minimum", |s| {
                s.samples();
                s.ui.prefs.sidebar_width = Some(224);
            }),
            ("recent", |s| {
                s.recent = vec!["Garden".into(), "Writing".into()];
                s.active = Some(session::Tab::Blank(0));
                s.tabs = vec![session::Tab::Blank(0)];
            }),
            ("side-by-side", panes::beside_scene),
            ("history", history::points_scene),
            ("history-steps", history::steps_scene),
            ("history-git", history::git_scene),
            ("history-day", history::day_scene),
            ("history-timeline", history::timeline_scene),
            ("history-source", history::source_scene),
            ("history-compare", history::compare_scene),
            ("history-search", history::search_scene),
            ("history-put-back", history::put_back_scene),
            ("history-unfolded", history::unfolded_scene),
            ("history-rendered", history::rendered_scene),
            ("history-compare-rendered", history::compare_rendered_scene),
            ("history-words", history::words_scene),
            ("history-words-source", history::words_source_scene),
            ("history-blocks", history::blocks_scene),
            ("history-kinds", history::kinds_scene),
            ("history-code", history::code_scene),
            ("history-code-source", history::code_source_scene),
            ("history-passage", history::passage_scene),
            ("history-passage-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                history::passage_scene(s);
            }),
            ("history-passage-rendered", history::passage_rendered_scene),
            ("recovery", recovery::scene),
            ("restart-to-update", update::scene),
            ("restart-to-update-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                update::scene(s);
            }),
            ("restart-to-update-lower", |s| {
                s.ui.prefs.lowercase_ui = true;
                update::scene(s);
            }),
            ("restart-to-update-hidden", |s| {
                update::scene(s);
                s.sidebar = false;
            }),
            ("restart-to-update-hidden-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                update::scene(s);
                s.sidebar = false;
            }),
            ("remote-form", backups::scenes::connect_form),
            ("remote-form-gh", backups::scenes::connect_gh),
            ("remote-checking", backups::scenes::connect_checking),
            ("remote-no-key", backups::scenes::connect_no_key),
            ("remote-unknown-host", backups::scenes::connect_unknown_host),
            (
                "remote-no-permission",
                backups::scenes::connect_no_permission,
            ),
            ("remote-not-found", backups::scenes::connect_not_found),
            ("remote-offline", backups::scenes::connect_offline),
            ("remote-unrelated", backups::scenes::connect_unrelated),
            ("remote-starter", backups::scenes::connect_starter),
            ("remote-taken", backups::scenes::connect_taken),
            ("remote-password", backups::scenes::connect_password),
            ("remote-public", backups::scenes::connect_public),
            ("remote-replace", backups::scenes::connect_replace),
            ("remote-done", backups::scenes::connect_done),
            ("remote-panel", backups::scenes::connected_panel),
            ("remote-settings", backups::scenes::connected_settings),
            ("card-both", backups::scenes::card_both),
            ("card-neither", backups::scenes::card_neither),
            ("card-daily", backups::scenes::card_daily),
            ("card-backups", backups::scenes::card_backups),
            ("card-lower", backups::scenes::card_lower),
            ("closed-off", backups::scenes::closed_off),
            ("closed-on", backups::scenes::closed_on),
            ("closed-other", backups::scenes::closed_other),
            ("closed-development", backups::scenes::closed_development),
            ("closed-turned-off", backups::scenes::closed_turned_off),
            ("backups-changes", backups::scenes::changes_scene),
            ("backups-changes-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::changes_scene(s);
            }),
            ("backups-running", backups::scenes::running_scene),
            ("backups-running-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::running_scene(s);
            }),
            ("backups-nothing", backups::scenes::nothing_scene),
            ("backups-nothing-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::nothing_scene(s);
            }),
            ("backups-not-pushed", backups::scenes::not_pushed_scene),
            ("backups-not-pushed-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::not_pushed_scene(s);
            }),
            ("backups-conflict", backups::scenes::conflict_scene),
            ("backups-conflict-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::conflict_scene(s);
            }),
            ("backups-held", backups::scenes::held_scene),
            ("backups-held-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::held_scene(s);
            }),
            ("backups-confirm", backups::scenes::confirm_scene),
            ("backups-confirm-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::confirm_scene(s);
            }),
            ("backups-message", backups::scenes::message_scene),
            ("backups-message-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::message_scene(s);
            }),
            ("backups-no-upstream", backups::scenes::no_upstream_scene),
            ("backups-no-upstream-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::no_upstream_scene(s);
            }),
            ("backups-no-identity", backups::scenes::no_identity_scene),
            ("backups-no-identity-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::no_identity_scene(s);
            }),
            (
                "backups-no-repository",
                backups::scenes::no_repository_scene,
            ),
            ("backups-no-repository-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::no_repository_scene(s);
            }),
            ("backups-settings", backups::scenes::settings_scene),
            ("backups-settings-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                backups::scenes::settings_scene(s);
            }),
            ("backups-wide", |s| {
                backups::scenes::changes_scene(s);
                s.ui.prefs.sidebar_width = Some(360);
            }),
            ("split", panes::split_scene),
            ("split-resized", panes::resized_scene),
            ("wiki-menu", wiki_menu::scene),
            ("search-peek", |s| peek::search_scene(s, "mercury")),
            ("search-empty", |s| peek::search_scene(s, "")),
            ("backlinks-empty", peek::empty_backlinks_scene),
            ("create-link", menus::create_link_scene),
            ("workspace", |s| s.workspace_scene(false)),
            ("sidebar-resize", |s| {
                s.workspace_scene(false);
                s.sidebar_resize.hovered = Some(sidebar::resize::Side::Left);
            }),
            ("workspace-conflict", |s| s.workspace_scene(true)),
            ("export", |s| export::scene(s, false)),
            ("export-protected", |s| export::scene(s, true)),
            ("outline", sidebar::outline_scene),
            ("right-sidebar", sidebar::right_scene),
            ("backlinks", sidebar::backlinks_scene),
            ("backlinks-peek", peek::scene),
            ("backlinks-peek-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                peek::scene(s);
            }),
            ("search", sidebar::search::scene),
            ("tags", sidebar::search::tags_scene),
            ("file-menu", menus::scene),
            ("move-prompt", menus::prompt_scene),
            ("palette", |s| {
                s.samples();
                palette::show(s, palette::Mode::QuickOpen);
                palette::set_query(s, "n");
            }),
            ("palette-date-typeahead", |s| {
                palette::date_scene(s, "two days")
            }),
            ("palette-date", |s| {
                palette::date_scene(s, "two days from now")
            }),
            ("commands", |s| {
                s.samples();
                palette::show(s, palette::Mode::Commands);
            }),
            ("light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                s.samples();
            }),
            ("dark", |s| {
                s.ui.forced = Some(DEFAULT_DARK);
                s.samples();
            }),
            ("settings-light", |s| {
                settings_scene(s, Mode::Light, settings::Section::Appearance)
            }),
            ("settings-dark", |s| {
                settings_scene(s, Mode::Dark, settings::Section::Appearance)
            }),
            ("settings-hotkeys-light", |s| {
                settings_scene(s, Mode::Light, settings::Section::Hotkeys)
            }),
            ("settings-hotkeys-dark", |s| {
                settings_scene(s, Mode::Dark, settings::Section::Hotkeys)
            }),
            ("settings-editor-light", |s| {
                settings_scene(s, Mode::Light, settings::Section::Editor)
            }),
            ("settings-editor-dark", |s| {
                settings_scene(s, Mode::Dark, settings::Section::Editor)
            }),
            ("settings-workspace-light", |s| {
                settings_scene(s, Mode::Light, settings::Section::Workspace)
            }),
            ("settings-workspace-dark", |s| {
                settings_scene(s, Mode::Dark, settings::Section::Workspace)
            }),
            ("settings-folder", settings::scenes::folder),
            ("settings-folder-trouble", settings::scenes::trouble),
            ("math-offer", settings::scenes::math_offer),
            ("config-appearance", settings::scenes::config_appearance),
            ("config-appearance-light", |s| {
                settings::scenes::config_appearance(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("config-general", settings::scenes::config_general),
            ("config-general-light", |s| {
                settings::scenes::config_general(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("config-hotkeys", settings::scenes::config_hotkeys),
            ("config-hotkeys-light", |s| {
                settings::scenes::config_hotkeys(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("sentences-saving-on", settings::scenes::saving_on),
            ("sentences-saving-off", settings::scenes::saving_off),
            ("sentences-saving-lower", settings::scenes::saving_lower),
            ("sentences-saving-light", |s| {
                settings::scenes::saving_on(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("sentences-keys-on", settings::scenes::keys_on),
            ("sentences-keys-off", settings::scenes::keys_off),
            ("sentences-keys-lower", settings::scenes::keys_lower),
            ("sentences-keys-light", |s| {
                settings::scenes::keys_on(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("sentences-folder-on", settings::scenes::folder_on),
            ("sentences-folder-off", settings::scenes::folder_off),
            ("sentences-folder-lower", settings::scenes::folder_lower),
            ("sentences-folder-light", |s| {
                settings::scenes::folder_on(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("sentences-justfile-on", settings::scenes::justfile_on),
            ("sentences-justfile-off", settings::scenes::justfile_off),
            ("sentences-justfile-lower", settings::scenes::justfile_lower),
            ("sentences-justfile-light", |s| {
                settings::scenes::justfile_on(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("sentences-search", settings::scenes::search_word),
            ("settings-appearance-lower", |s| {
                settings::scenes::saving_lower(s);
                s.ui.section = settings::Section::Appearance;
            }),
            ("settings-hotkeys-lower", |s| {
                settings::scenes::saving_lower(s);
                s.ui.section = settings::Section::Hotkeys;
            }),
            ("settings-dependencies-lower", |s| {
                settings::scenes::saving_lower(s);
                s.ui.section = settings::Section::Dependencies;
            }),
            ("settings-about-lower", |s| {
                settings::scenes::saving_lower(s);
                s.ui.section = settings::Section::About;
            }),
            ("config-list", settings::scenes::config_list),
            ("config-list-light", |s| {
                settings::scenes::config_list(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("config-folder", settings::scenes::config_folder),
            ("config-folder-light", |s| {
                settings::scenes::config_folder(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("config-broken", settings::scenes::config_broken),
            ("config-broken-light", |s| {
                settings::scenes::config_broken(s);
                s.ui.forced = Some(DEFAULT_LIGHT);
            }),
            ("settings-hotkeys-daily-off", |s| {
                settings_workspace_scene(s, settings::Section::Hotkeys);
                s.ui.hotkey_filter = rune::TextEdit::new("to");
            }),
            ("settings-about", |s| {
                settings_scene(s, Mode::Light, settings::Section::About)
            }),
            ("settings-credits", |s| {
                settings_scene(s, Mode::Dark, settings::Section::Credits)
            }),
            ("settings-search-light", |s| {
                settings_scene(s, Mode::Light, settings::Section::Hotkeys);
                s.ui.search = rune::TextEdit::new("tab");
            }),
            ("settings-search-dark", |s| {
                settings_scene(s, Mode::Dark, settings::Section::Hotkeys);
                s.ui.search = rune::TextEdit::new("tab");
            }),
            ("preview", preview::showcase),
            ("preview-media", preview::media),
            ("other-file", other_file::scene),
            ("typst-setup", preview::typst_setup_scene),
            ("settings-dependencies", |s| {
                settings_scene(s, Mode::Dark, settings::Section::Dependencies)
            }),
            ("preview-math", preview::math),
            ("daily", daily::scene),
            ("daily-new-tab", |s| {
                daily::scene(s);
                let tab = session::Tab::Blank(0);
                s.tabs.push(tab);
                s.active = Some(tab);
            }),
            ("file-icons", |s| {
                s.workspace_scene(false);
                let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
                    return;
                };
                for (name, text) in [("Lab.typ", "= Lab\n"), ("Paper.tex", "\\section{Paper}\n")] {
                    let _ = std::fs::write(root.join(name), text);
                }
                s.rescan();
                for name in ["Lab.typ", "Paper.tex"] {
                    let _ = s.open_file(&root.join(name));
                }
            }),
            ("typst", preview::typst_scene),
            ("helix", |s| helix::scene(s, helix::Mode::Normal, "")),
            ("helix-select", |s| helix::scene(s, helix::Mode::Select, "")),
            ("helix-space", |s| helix::scene(s, helix::Mode::Normal, " ")),
            ("helix-match", |s| helix::scene(s, helix::Mode::Normal, "m")),
            ("editor-find", editor_find::showcase),
            ("preview-heading", |s| preview::showcase_at(s, "# Live")),
            ("preview-inline", |s| preview::showcase_at(s, "**stro")),
            ("preview-list", |s| preview::showcase_at(s, "- [x] A fin")),
            ("preview-code", |s| preview::showcase_at(s, "let name")),
            ("preview-quote", |s| {
                preview::showcase_at(s, "Callouts take")
            }),
            ("preview-light", |s| {
                s.ui.forced = Some(DEFAULT_LIGHT);
                preview::showcase(s);
            }),
            ("preview-dark", |s| {
                s.ui.forced = Some(DEFAULT_DARK);
                preview::showcase(s);
            }),
        ],
        ..AppSpec::without_init("Hibi Native", (1050.0, 720.0), view)
    };
    let mut app = spec
        .with_state(state)
        .on_close_request(|s, tx| {
            s.commit_typed_title(tx);
            if s.defer_exit() {
                CloseResponse::Defer
            } else {
                s.flush_writes();
                CloseResponse::Close
            }
        })
        .on_quit_request(|s, tx| {
            s.commit_typed_title(tx);
            if s.defer_exit() {
                QuitResponse::Defer
            } else {
                s.flush_writes();
                QuitResponse::Quit
            }
        })
        .on_quit(|s, _| {
            backups::quit(s);
            s.typeset.stop();
        })
        .font_smoothing(FontSmoothing::WindfoilChromium)
        // Kept for a restart to update, which opens the window where it was.
        .on_placement(|s, placement, _| {
            s.update.placement = Some(placement);
            false
        });
    if let Some(placement) = placement {
        app = app.window_placement(placement);
    }
    for item in menu {
        app = app.menu_item(item);
    }
    // The settings replace the menu's key equivalents when a shortcut changes.
    *slot.borrow_mut() = Some(app.handle());
    #[cfg(target_os = "macos")]
    let app = app.titlebar(rune::Titlebar::new(TITLEBAR_HEIGHT).traffic_lights(12.0, 11.0));
    app
}
