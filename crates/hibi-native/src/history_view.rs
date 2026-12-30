//! How History shows the selected version: what returning to it changes, or the version itself,
//! rendered as a tab draws it or as its source.

use hibi_lezer_md::{Parser, Span as Node};
use hibi_theme::{Colors, metrics};
use rune::{El, Icon, ScrollSpec, TextEdit, col, text, text_input};
use rune_kit::{Kit, ScrollBar};

use crate::preview::Preview;
use crate::session::Origin;
use crate::{BODY, State, UI, color, icons};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Changes,
    Rendered,
    Source,
}

/// Longer versions are only shown as source: the renderer draws all of its text at once.
const RENDER_LIMIT: usize = 256 * 1024;

impl Mode {
    pub const ALL: [Self; 3] = [Self::Changes, Self::Rendered, Self::Source];

    /// The footer button's key, name, icon and the digit that picks it with ⌘.
    pub fn button(self) -> (&'static str, &'static str, &'static Icon, char) {
        match self {
            Self::Changes => ("history-show-changes", "Changes", &icons::DIFF, '1'),
            Self::Rendered => ("history-show-rendered", "Rendered", &icons::FILE_TEXT, '2'),
            Self::Source => ("history-show-source", "Source", &icons::CODE, '3'),
        }
    }

    /// The element that scrolls in this mode.
    pub fn scroller(self) -> &'static str {
        match self {
            Self::Changes => "history-diff/scroll",
            Self::Rendered => "history-rendered",
            Self::Source => "history-source",
        }
    }
}

/// The text of the selected version.
pub struct Version {
    edit: TextEdit,
    nodes: Vec<Node>,
}

impl Version {
    pub fn new(text: &str, parser: &Parser) -> Self {
        Self {
            nodes: parser.parse(text).unwrap_or_default(),
            edit: TextEdit::new(text),
        }
    }
}

/// `version` of note `index`, rendered or as source. `mode` is not [`Mode::Changes`].
pub fn page(s: &State, index: usize, version: &Version, mode: Mode, theme: &Colors, k: &Kit) -> El {
    let source = &version.edit.text;
    let rendered = mode == Mode::Rendered;
    if rendered && source.len() > RENDER_LIMIT {
        return col().w_full().padding(metrics::SPACE_4).child(
            text("This version is too long to render. Show its source instead.")
                .key("history-preview")
                .font(UI)
                .color(color(theme.muted))
                .wrap(),
        );
    }
    let mut images = s.images.share();
    let preview = if rendered {
        Preview::excerpt(
            s,
            source,
            &version.nodes,
            match &s.notes[index].origin {
                Origin::File(path) => Some(path.as_path()),
                _ => None,
            },
            usize::MAX..usize::MAX,
            &mut images,
            theme,
        )
    } else {
        Preview::source_of(s, index, source, &version.nodes, theme)
    };
    let field = text_input(&version.edit, BODY)
        .key("history-version-text")
        .label("Version")
        .read_only(true)
        .w_full()
        .color(color(theme.ink));
    col()
        .key("history-preview")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            col()
                .key(mode.scroller())
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        .px(metrics::SPACE_4)
                        .py(metrics::SPACE_3)
                        .child(preview.decorate(field, theme).inert()),
                )
                .scroll_bar(k),
        )
}
