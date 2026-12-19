mod preview;

use std::path::Path;
use std::process::ExitCode;

use hibi_lezer_md::{Parser, Span as Node};
use hibi_theme::{Colors, DEFAULT_DARK, DEFAULT_LIGHT, Rgba8, metrics, type_scale};
use rune::{
    AppSpec, Color, Cx, El, Family, FontSmoothing, ScrollSpec, TextEdit, TextStyle, Tx, col, row,
    spacer, text, text_input,
};

use preview::Preview;

const GEIST: &[u8] = include_bytes!("../../../assets/fonts/Geist-Variable.ttf");
const GEIST_MONO: &[u8] = include_bytes!("../../../assets/fonts/GeistMono-Variable.ttf");
const SANS: Family = Family::Named(type_scale::FONT_UI);
const UI: TextStyle = TextStyle::new(type_scale::UI, 400.0).family(SANS).lh(18.0);
const BODY: TextStyle = TextStyle::new(type_scale::EDITOR, 400.0)
    .family(SANS)
    .lh(26.0);
const EDITOR: &str = "note-editor";
const SIDEBAR_WIDTH: f32 = 256.0;
const EDITOR_PADDING: f32 = 48.0;

const DEMO: &str = "# Field notes\n\n## A quieter desk\n\nKeep ideas close to where you find them. Start a paragraph, mark something **important**, or leave yourself a *small reminder*.\n\n## Next steps\n\n- Read the [Hibi guide](https://docs.hibi.garden/)\n- Try an inline command such as `git status`\n- Add a sentence to [[Reading list]]\n\n> Writing is a way of paying attention.\n";
const READING: &str = "# Reading list\n\n- The Shape of Design\n- A Pattern Language\n- The Practice of Everyday Life\n";

struct Note {
    title: String,
    original: String,
    edit: TextEdit,
    nodes: Vec<Node>,
}

impl Note {
    fn new(title: impl Into<String>, source: &str, parser: &Parser) -> Self {
        Self {
            title: title.into(),
            original: source.to_owned(),
            edit: TextEdit::new(source),
            nodes: parser.parse(source).unwrap_or_else(|err| {
                eprintln!("Hibi preview: {err}");
                Vec::new()
            }),
        }
    }

    fn active_lines(&self) -> std::ops::Range<usize> {
        let source = &self.edit.text;
        let start = self.edit.anchor.min(self.edit.focus);
        let end = self.edit.anchor.max(self.edit.focus);
        let from = source[..start].rfind('\n').map_or(0, |i| i + 1);
        let to = source[end..].find('\n').map_or(source.len(), |i| end + i);
        from..to
    }
}

struct State {
    parser: Parser,
    notes: Vec<Note>,
    active: usize,
    sidebar: bool,
    source: bool,
    dark: Option<bool>,
}

impl State {
    fn load(path: Option<&Path>) -> Result<Self, Box<dyn std::error::Error>> {
        let parser = Parser::new()?;
        let mut notes = vec![
            Note::new("Field notes", DEMO, &parser),
            Note::new("Reading list", READING, &parser),
        ];
        if let Some(path) = path {
            let source = std::fs::read_to_string(path)?;
            let title = path
                .file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            notes.insert(0, Note::new(title, &source, &parser));
        }
        Ok(Self {
            parser,
            notes,
            active: 0,
            sidebar: true,
            source: false,
            dark: None,
        })
    }

    fn reparse(&mut self) {
        let note = &mut self.notes[self.active];
        note.nodes = self.parser.parse(&note.edit.text).unwrap_or_else(|err| {
            eprintln!("Hibi preview: {err}");
            Vec::new()
        });
    }
}

fn color(value: Rgba8) -> Color {
    Color::srgba_u8(value.r, value.g, value.b, value.a)
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let id = if s.dark.unwrap_or_else(|| cx.system_dark()) {
        DEFAULT_DARK
    } else {
        DEFAULT_LIGHT
    };
    let theme = &hibi_theme::colorscheme(id).unwrap().colors;
    let note = &s.notes[s.active];
    let changed = note.edit.text != note.original;
    let mut tabs = row().key("tabs").grow(1.0).min_w(0.0).gap(2.0).center_y();
    for (index, tab) in s.notes.iter().enumerate() {
        tabs = tabs.child(note_button(tab, index, s.active, theme, "tab").max_w(180.0));
    }
    let leading = cx.chrome_insets().leading.max(metrics::SPACE_3);
    let file_controls = row()
        .w(if s.sidebar {
            SIDEBAR_WIDTH + metrics::SPACE_3 - metrics::SPACE_2 - leading
        } else {
            78.0
        })
        .center_y()
        .child(
            control(
                if s.sidebar {
                    "Hide files"
                } else {
                    "Show files"
                },
                theme,
            )
            .key("files-toggle")
            .on_press(|s: &mut State| s.sidebar = !s.sidebar),
        );
    let header = row()
        .key("toolbar")
        .w_full()
        .h(36.0)
        .pl(leading)
        .pr(cx.chrome_insets().trailing.max(metrics::SPACE_3))
        .gap(metrics::SPACE_2)
        .center_y()
        .window_drag()
        .fill(color(theme.surface))
        .child(file_controls)
        .child(tabs)
        .child(
            control(if s.source { "Preview" } else { "Source" }, theme)
                .key("source-toggle")
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.source = !s.source;
                    tx.focus(EDITOR, false);
                }),
        );

    let preview = if s.source {
        Preview::default()
    } else {
        Preview::new(&note.edit.text, &note.nodes, note.active_lines(), theme)
    };
    let editor = text_input(&note.edit, BODY)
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
        .on_edit(|s: &mut State| &mut s.notes[s.active].edit)
        .on_input_change(|s: &mut State, _| s.reparse())
        .on_input_selection(|_: &mut State, _| {});

    let document = col()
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
                .px(EDITOR_PADDING)
                .py(metrics::SPACE_6)
                .child(editor),
        );
    let mut content = row().w_full().grow(1.0).min_h(0.0);
    if s.sidebar {
        let mut sidebar = col()
            .key("files")
            .w(SIDEBAR_WIDTH)
            .h_full()
            .px(metrics::SPACE_2)
            .py(metrics::SPACE_3)
            .gap(2.0)
            .fill(color(theme.sidebar))
            .child(
                text("Files")
                    .font(UI)
                    .color(color(theme.muted))
                    .px(metrics::SPACE_2)
                    .h(24.0),
            );
        for (index, item) in s.notes.iter().enumerate() {
            sidebar = sidebar.child(note_button(item, index, s.active, theme, "file").w_full());
        }
        content = content.child(sidebar);
    }

    let footer = row()
        .key("status")
        .w_full()
        .h(metrics::STATUS_BAR_HEIGHT)
        .px(metrics::SPACE_3)
        .gap(metrics::SPACE_3)
        .center_y()
        .fill(color(theme.surface))
        .child(text("Edits aren’t saved").font(UI).color(color(theme.muted)))
        .child(spacer())
        .child(
            text(if changed { "Unsaved changes" } else { "" })
                .font(UI)
                .color(color(theme.muted)),
        );
    col()
        .w_full()
        .h_full()
        .child(header)
        .child(content.child(document))
        .child(footer)
}

fn control(label: &str, theme: &Colors) -> El {
    row()
        .role("button")
        .focusable(true)
        .h(metrics::CONTROL_HEIGHT)
        .px(metrics::CONTROL_PADDING_X)
        .center_y()
        .radius(metrics::RADIUS_CONTROL)
        .hover_fill(color(theme.hover))
        .child(text(label).font(UI).color(color(theme.ink)))
}

fn note_button(note: &Note, index: usize, active: usize, theme: &Colors, section: &str) -> El {
    control(&note.title, theme)
        .key(format!("{section}-{index}"))
        .fill(if index == active {
            color(theme.active)
        } else {
            Color::TRANSPARENT
        })
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.active = index;
            tx.focus(EDITOR, false);
        })
}

fn main() -> ExitCode {
    let path = std::env::var_os("HIBI_NOTE");
    let state = match State::load(path.as_deref().map(Path::new)) {
        Ok(state) => state,
        Err(err) => {
            eprintln!("Hibi: {err}");
            return ExitCode::FAILURE;
        }
    };
    let spec = AppSpec::<State> {
        min_size: Some((640.0, 420.0)),
        fonts: &[GEIST, GEIST_MONO],
        families: (type_scale::FONT_UI, type_scale::FONT_MONO),
        scenes: &[
            ("light", |s| s.dark = Some(false)),
            ("dark", |s| s.dark = Some(true)),
        ],
        ..AppSpec::without_init("Hibi Native", (1050.0, 720.0), view)
    };
    let app = spec
        .with_state(state)
        .font_smoothing(FontSmoothing::WindfoilChromium);
    #[cfg(target_os = "macos")]
    let app = app
        .titlebar(rune::Titlebar::new(36.0))
        .chrome(rune::Chrome {
            full_size_content: true,
            traffic_lights: Some((18.0, 18.0)),
            drag_regions: true,
        });
    app.run();
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Ime, Key, KeyEvent, Runtime, text::TextSystem};
    use std::time::Instant;

    fn runtime(state: State) -> Runtime<State> {
        let mut fonts = TextSystem::default();
        fonts.add_font_bytes(GEIST);
        fonts.add_font_bytes(GEIST_MONO);
        fonts.set_families(type_scale::FONT_UI, type_scale::FONT_MONO);
        Runtime::with_text(state, view, (1050.0, 720.0), Env::new(false, 2.0), fonts)
    }

    #[test]
    fn edits_follow_the_selected_note_across_source_and_preview() {
        let mut rt = runtime(State::load(None).unwrap());
        rt.click("tab-1");
        rt.ime(Ime::Commit("é 🌿".into()));
        rt.frame(1.0 / 120.0);

        let edited = rt.state.notes[1].edit.text.clone();
        assert!(edited.contains("é 🌿"));
        assert_eq!(rt.state.notes[0].edit.text, DEMO);
        assert_eq!(
            rt.state.notes[1].nodes,
            rt.state.parser.parse(&edited).unwrap()
        );

        rt.click("source-toggle");
        assert!(rt.state.source);
        rt.click("file-0");
        assert_eq!(rt.state.active, 0);
        rt.click("tab-1");
        rt.click("source-toggle");
        assert!(!rt.state.source);
        assert_eq!(rt.state.notes[1].edit.text, edited);

        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: rune::Mods::CMD,
        });
        rt.frame(1.0 / 120.0);
        assert_eq!(rt.state.notes[1].edit.text, READING);
        assert_eq!(
            rt.state.notes[1].nodes,
            rt.state.parser.parse(READING).unwrap()
        );

        rt.click("files-toggle");
        assert!(!rt.state.sidebar);
        assert!(rt.find("file-0").is_none());
    }

    #[test]
    #[ignore = "manual timing sample, run in release mode with --nocapture"]
    fn typing_cpu_sample() {
        let path = std::env::var_os("HIBI_NOTE");
        let mut state = State::load(path.as_deref().map(Path::new)).unwrap();
        let note = &mut state.notes[0];
        let source = note.original.clone();
        let middle = source
            .char_indices()
            .take_while(|(i, _)| *i <= source.len() / 2)
            .last()
            .map_or(0, |(i, _)| i);
        note.edit.set_caret(middle);
        note.edit.focused = true;

        let mut rt = runtime(state);
        rt.frame(0.0);
        let mut timings = Vec::new();
        for _ in 0..100 {
            let started = Instant::now();
            rt.ime(Ime::Commit("a".into()));
            rt.frame(1.0 / 120.0);
            timings.push(started.elapsed());
            assert_eq!(rt.state.notes[0].edit.text.len(), source.len() + 1);
            let started = Instant::now();
            rt.key(KeyEvent::from(Key::Backspace));
            rt.frame(1.0 / 120.0);
            timings.push(started.elapsed());
            assert_eq!(rt.state.notes[0].edit.text, source);
        }
        timings.sort_unstable();
        println!(
            "{} bytes, {} edits, headless input + CPU frame p50 {:.2?}, p95 {:.2?}",
            source.len(),
            timings.len(),
            timings[timings.len() / 2],
            timings[timings.len() * 95 / 100]
        );
    }
}
