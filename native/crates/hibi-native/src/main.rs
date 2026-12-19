mod commands;
mod preview;
mod session;
mod shell;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::process::ExitCode;

use hibi_theme::{Colors, DEFAULT_DARK, DEFAULT_LIGHT, Rgba8, metrics, type_scale};
use rune::{
    App, AppSpec, CloseResponse, Color, Cx, El, Family, FontSmoothing, QuitResponse, ScrollSpec,
    TextStyle, Tx, col, text_input,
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

fn document(s: &State, index: usize, theme: &Colors) -> El {
    let note = &s.notes[index];
    let preview = if s.source {
        Preview::default()
    } else {
        Preview::new(&note.edit.text, &note.nodes, note.active_lines(), theme)
    };
    let mut editor = text_input(&note.edit, BODY)
        .key(EDITOR)
        .label("Note")
        .w_full()
        .color(color(theme.ink))
        .caret_color(color(theme.caret))
        .selection_color(color(theme.selection))
        .return_inserts_newline(true)
        .conceal(preview.concealed)
        .replace_ranges(preview.replacements)
        .spans(preview.styles)
        .span_styles(preview.spacing)
        .strikes(preview.strikes)
        .line_fills(preview.fills)
        .on_edit(move |s: &mut State| &mut s.notes[index].edit)
        .on_input_change(move |s: &mut State, _| s.notes[index].reparse(&s.parser))
        .on_input_selection(|_: &mut State, _| {})
        .on_any_press(move |_: &mut State, button, point, tx: &mut Tx| {
            preview::press(index, button, point, tx);
        });
    for gap in &preview.gaps {
        editor = editor.line_widget(gap.at, gap.height, preview::gap_widget(gap, theme));
    }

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
                .px(metrics::EDITOR_PADDING)
                .py(metrics::SPACE_6)
                .child(editor),
        )
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let scheme = hibi_theme::colorscheme(s.theme).expect("bundled colorscheme");
    let theme = &scheme.colors;
    let kit = shell::kit(scheme);
    let body = match s.active_note() {
        Some(i) => document(s, i, theme),
        None => shell::welcome(s, theme),
    };

    let base = col()
        .w_full()
        .h_full()
        // Handle document shortcuts before the text field interprets modified arrows.
        .on_key_preview(commands::on_key)
        .fill(color(theme.background))
        .child(shell::header(s, cx, theme, &kit))
        .child(
            rune::row()
                .key("content")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(shell::sidebar(s, theme, &kit))
                .child(body),
        )
        .child(shell::footer(s, theme));
    let mut overlays = Vec::new();
    if s.confirm_quit {
        shell::confirm_quit(&kit, &mut overlays);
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
    if let Ok(id) = std::env::var("HIBI_THEME") {
        if let Some(scheme) = hibi_theme::colorscheme(&id) {
            state.theme = scheme.id;
        } else {
            eprintln!("Hibi: Unknown theme {id:?}, using {DEFAULT_THEME}.");
        }
    }
    app(state).run();
    ExitCode::SUCCESS
}

fn app(state: State) -> App<State> {
    let spec = AppSpec::<State> {
        min_size: Some((640.0, 420.0)),
        fonts: &[GEIST, GEIST_MONO],
        families: (type_scale::FONT_UI, type_scale::FONT_MONO),
        on_key: Some(commands::on_key),
        scenes: &[
            ("samples", State::samples),
            ("light", |s| {
                s.theme = DEFAULT_LIGHT;
                s.samples();
            }),
            ("dark", |s| {
                s.theme = DEFAULT_DARK;
                s.samples();
            }),
            ("preview", preview::showcase),
            ("preview-heading", |s| preview::showcase_at(s, "# Live")),
            ("preview-inline", |s| preview::showcase_at(s, "**stro")),
            ("preview-list", |s| preview::showcase_at(s, "- [x] A fin")),
            ("preview-code", |s| preview::showcase_at(s, "let name")),
            ("preview-quote", |s| {
                preview::showcase_at(s, "Callouts take")
            }),
            ("preview-light", |s| {
                s.theme = DEFAULT_LIGHT;
                preview::showcase(s);
            }),
            ("preview-dark", |s| {
                s.theme = DEFAULT_DARK;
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
    for item in commands::menu() {
        app = app.menu_item(item);
    }
    #[cfg(target_os = "macos")]
    let app = app.titlebar(rune::Titlebar::new(TITLEBAR_HEIGHT).traffic_lights(12.0, 11.0));
    app
}
