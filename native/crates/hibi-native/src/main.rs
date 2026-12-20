mod commands;
#[cfg(target_os = "macos")]
mod control_tab;
mod editing;
mod editor_find;
mod files;
mod icons;
mod links;
mod menus;
mod note_index;
mod other_file;
mod palette;
mod prefs;
mod preview;
mod session;
mod settings;
#[cfg(test)]
mod settings_tests;
mod shell;
mod sidebar;
mod status;
#[cfg(test)]
mod tests;
mod ui;
mod workspace;

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use hibi_theme::{Colors, DEFAULT_DARK, DEFAULT_LIGHT, Mode, Rgba8, metrics, type_scale};
use rune::{
    App, AppSpec, CaretStyle, CloseResponse, Color, Cx, El, Family, FontSmoothing, QuitResponse,
    ScrollSpec, TextStyle, Tx, col, text_input,
};

use preview::Preview;
use session::State;

const GEIST: &[u8] = include_bytes!("../../../assets/fonts/Geist-Variable.ttf");
const GEIST_MONO: &[u8] = include_bytes!("../../../assets/fonts/GeistMono-Variable.ttf");
const SANS: Family = Family::Named(type_scale::FONT_UI);
const UI: TextStyle = TextStyle::new(type_scale::UI, 400.0).family(SANS).lh(18.0);
const BODY: TextStyle = TextStyle::new(type_scale::EDITOR, 400.0)
    .family(SANS)
    .lh(type_scale::EDITOR * preview::LEADING);
const EDITOR: &str = "note-editor";
const DEFAULT_THEME: &str = "catppuccin-frappe";
const TITLEBAR_HEIGHT: f32 = 36.0;

fn color(value: Rgba8) -> Color {
    Color::srgba_u8(value.r, value.g, value.b, value.a)
}

fn document(s: &State, index: usize, theme: &Colors, kit: &rune_kit::Kit) -> El {
    let note = &s.notes[index];
    let preview = if s.source || !note.is_formatted() {
        s.images.clear();
        Preview::default()
    } else {
        Preview::document(s, index, theme)
    };
    let editor = text_input(&note.edit, BODY)
        .key(EDITOR)
        .label("Note")
        .reveal_caret_on_focus(true)
        .spellcheck(s.ui.prefs.editor.spell_check && !s.source)
        .w_full()
        .color(color(theme.ink))
        .caret_color(color(theme.caret))
        .selection_color(color(theme.selection))
        .caret_style(if s.ui.prefs.editor.smooth_cursor {
            CaretStyle::new().pulse(Duration::from_millis(1200))
        } else {
            CaretStyle::new()
        })
        .return_inserts_newline(true)
        .on_edit(move |s: &mut State| &mut s.notes[index].edit)
        .on_input_change(move |s: &mut State, tx: &mut Tx| {
            s.notes[index].reparse(&s.parser);
            s.edited(index, tx);
        })
        .on_input_selection(|_: &mut State, _| {})
        .on_any_press(move |_: &mut State, button, point, tx: &mut Tx| {
            preview::press(index, button, point, tx);
        });
    let editor = preview
        .decorate(editor, theme)
        .text_highlights(editor_find::highlights(s, index, kit));

    col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .children(editor_find::bar(s, index, kit))
        .child(page(s, index, editor, theme, kit))
}

/// A Typst document's typeset pages. ⌘⇧] switches to its source.
fn typst_document(s: &State, index: usize, theme: &Colors, kit: &rune_kit::Kit) -> El {
    page(
        s,
        index,
        preview::typeset::pages(s, index, theme),
        theme,
        kit,
    )
}

/// The scrolling column a note's content sits in.
fn page(s: &State, index: usize, content: El, theme: &Colors, kit: &rune_kit::Kit) -> El {
    col()
        .key("document")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .fill(color(theme.background))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .items_center()
        .child(
            col()
                .w_full()
                .max_w(800.0)
                .px(s.ui.prefs.editor.padding as f32)
                .py(metrics::SPACE_6)
                .children(workspace::notice(s, index, theme, kit))
                .child(content),
        )
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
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
        settings::screen(s, scheme, &kit, &mut overlays)
    } else {
        match s.active_note() {
            Some(i) if s.notes[i].is_typst() && !s.source => typst_document(s, i, theme, &kit),
            Some(i) => document(s, i, theme, &kit),
            None => match s.active {
                Some(session::Tab::Other(i)) => other_file::page(s, i, theme, &kit),
                _ => shell::welcome(s, theme, &kit),
            },
        }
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
            shell::header(s, cx, theme, &kit)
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
                .children((!s.zen).then(|| sidebar::sidebar(s, theme, &kit)))
                // The bar belongs to the page, so the sidebar runs the window's full height.
                .child(
                    col()
                        .key("page")
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .child(body)
                        .children(shell::footer(s, theme)),
                ),
        )
    };
    if s.confirm_quit {
        shell::confirm_quit(&kit, &mut overlays);
    } else {
        palette::overlay(s, cx, theme, &kit, &mut overlays);
        menus::overlay(s, &kit, &mut overlays);
    }
    rune_kit::root(base, overlays)
}

fn main() -> ExitCode {
    let path = std::env::var_os("HIBI_NOTE");
    let mut state = match State::load(path.as_deref().map(Path::new)) {
        Ok(state) => state,
        Err(err) => {
            eprintln!("Hibi: {err}");
            return ExitCode::FAILURE;
        }
    };
    // Keep scripted runs and demo scenes independent of the user's settings and workspace.
    let capture = rune::is_headless() || std::env::args_os().any(|arg| arg == "--scene");
    if !capture {
        let mut prefs = prefs::Prefs::load(prefs::Prefs::default_path());
        if let Some(home) = std::env::home_dir() {
            prefs.import_electron_hotkeys(&home.join("Library/Application Support"));
        }
        state.use_prefs(prefs);
        if let Some(dir) = hibi_workspace::Recents::default_directory() {
            state.use_recents(hibi_workspace::Recents::new(&dir));
        }
    }
    if path.is_none() && !capture {
        // HIBI_WORKSPACE opens a folder for this run. Otherwise reopen the last one.
        match std::env::var_os("HIBI_WORKSPACE") {
            Some(dir) => {
                if let Err(err) = state.open_workspace(Path::new(&dir)) {
                    eprintln!("Hibi: Couldn’t open workspace {dir:?}. {err}");
                }
            }
            None if state.ui.prefs.reopen_workspace => state.restore_workspace(),
            None => {}
        }
    }
    if let Ok(id) = std::env::var("HIBI_THEME") {
        if let Some(scheme) = hibi_theme::colorscheme(&id) {
            state.ui.forced = Some(scheme.id);
        } else {
            eprintln!("Hibi: Unknown theme {id:?}, using your saved colorscheme.");
        }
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

fn app(state: State) -> App<State> {
    let menu = commands::menu(&state.ui.keymap, false);
    let slot = state.ui.menu_slot.clone();
    let spec = AppSpec::<State> {
        min_size: Some((640.0, 420.0)),
        fonts: &[GEIST, GEIST_MONO],
        families: (type_scale::FONT_UI, type_scale::FONT_MONO),
        on_key: Some(commands::on_key),
        setup: Some(|s, waker| {
            s.images.attach_waker(waker.clone());
            s.typeset.attach_waker(waker.clone());
            s.attach_waker(waker);
        }),
        poll: Some(|s, now, tx| {
            // Settings keeps the window frame in step; the workspace drains file changes and autosaves.
            let synced = settings::poll(s, now, tx);
            let images = s.images.decoded() | s.typeset.receive();
            let workspace = s.poll(now, tx);
            sidebar::poll(s, now, tx) || workspace || synced || images
        }),
        scenes: &[
            ("samples", State::samples),
            ("recent", |s| {
                s.recent = vec!["Garden".into(), "Writing".into()];
                s.active = Some(session::Tab::Blank(0));
                s.tabs = vec![session::Tab::Blank(0)];
            }),
            ("workspace", |s| s.workspace_scene(false)),
            ("workspace-conflict", |s| s.workspace_scene(true)),
            ("outline", sidebar::outline_scene),
            ("backlinks", sidebar::backlinks_scene),
            ("search", sidebar::search::scene),
            ("file-menu", menus::scene),
            ("move-prompt", menus::prompt_scene),
            ("palette", |s| {
                s.samples();
                palette::show(s, palette::Mode::QuickOpen);
                palette::set_query(s, "n");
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
            ("typst", preview::typst_scene),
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
        .on_close_request(|s, _| {
            if s.defer_exit() {
                CloseResponse::Defer
            } else {
                CloseResponse::Close
            }
        })
        .on_quit_request(|s, _| {
            if s.defer_exit() {
                QuitResponse::Defer
            } else {
                QuitResponse::Quit
            }
        })
        .font_smoothing(FontSmoothing::WindfoilChromium);
    for item in menu {
        app = app.menu_item(item);
    }
    // The settings replace the menu's key equivalents when a shortcut changes.
    *slot.borrow_mut() = Some(app.handle());
    #[cfg(target_os = "macos")]
    let app = app.titlebar(rune::Titlebar::new(TITLEBAR_HEIGHT).traffic_lights(12.0, 11.0));
    app
}
