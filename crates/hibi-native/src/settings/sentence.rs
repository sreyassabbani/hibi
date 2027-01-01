//! A setting's options as words of one sentence under its name. A word is a button drawn as part
//! of the text: it wraps with the sentence, opens a menu where it stands, or does one thing.
//!
//! A new option is one declaration:
//!
//! ```ignore
//! Sentence::new("setting-autosave-says", low)
//!     .say("saves ")
//!     .word(Word::new("autosave.delay", "Save after", "2 seconds").choices(choices))
//!     .say(" after you stop typing")
//!     .build(s, theme, k, overlays)
//! ```
//!
//! Text is lowercased with the rest of the interface. Names (of folders, remotes, programs and
//! people) say so with `as_written`.

use std::rc::Rc;

use hibi_theme::{Colors, type_scale};
use rune::{Color, El, Link, LinkPaint, Span, SpanBox, SpanStyle, TextStyle, Tx, el, text};
use rune_kit::{Kit, Menu, MenuItem};

use crate::session::State;
use crate::{SANS, color, ui};

/// The menu of the word that is open.
const MENU: &str = "word-menu";

type Run = Rc<dyn Fn(&mut State, &mut Tx)>;

/// The word whose menu is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    id: String,
    /// Where it was drawn, in window points.
    at: [f32; 4],
}

/// One entry of a word's menu, worded as the sentence reads with it.
pub(crate) struct Choice {
    label: String,
    checked: bool,
    written: bool,
    /// What the label can't say, in faint text under it.
    note: Option<String>,
    /// Why it can't be chosen.
    blocked: bool,
    /// Starts a group of its own, and is something to do rather than a value.
    apart: bool,
    run: Run,
}

impl Choice {
    pub(crate) fn new(
        label: impl Into<String>,
        checked: bool,
        run: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            checked,
            written: false,
            note: None,
            blocked: false,
            apart: false,
            run: Rc::new(run),
        }
    }

    /// The label is a name.
    pub(crate) fn as_written(mut self) -> Self {
        self.written = true;
        self
    }

    pub(crate) fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into()).filter(|n: &String| !n.is_empty());
        self
    }

    pub(crate) fn blocked(mut self, blocked: bool) -> Self {
        self.blocked = blocked;
        self
    }

    /// An action under the values, such as running the chosen recipe.
    pub(crate) fn action(
        label: impl Into<String>,
        run: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> Self {
        let mut choice = Self::new(label, false, run);
        choice.apart = true;
        choice
    }
}

enum Press {
    Choose(Vec<Choice>),
    Do(Run),
}

pub(crate) struct Word {
    id: String,
    /// The setting it is, which is how it is announced.
    name: String,
    value: String,
    written: bool,
    help: Option<String>,
    about: Option<&'static str>,
    press: Press,
}

impl Word {
    /// `id` is the setting, which search marks and the menu's entries are keyed by.
    pub(crate) fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            value: value.into(),
            written: false,
            help: None,
            about: None,
            press: Press::Choose(Vec::new()),
        }
    }

    pub(crate) fn choices(mut self, choices: impl IntoIterator<Item = Choice>) -> Self {
        self.press = Press::Choose(choices.into_iter().collect());
        self
    }

    /// A word that does one thing, such as opening a dialog.
    pub(crate) fn does(mut self, run: impl Fn(&mut State, &mut Tx) + 'static) -> Self {
        self.press = Press::Do(Rc::new(run));
        self
    }

    pub(crate) fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    /// The value is a name.
    pub(crate) fn as_written(mut self) -> Self {
        self.written = true;
        self
    }

    /// A tooltip for what the sentence leaves out, already cased. An empty one is none.
    pub(crate) fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into()).filter(|help: &String| !help.is_empty());
        self
    }

    /// A tooltip for when nothing else has one: what would surprise someone about the value.
    pub(crate) fn about(mut self, about: &'static str) -> Self {
        self.about = Some(about);
        self
    }
}

enum Part {
    Said(String),
    Code(String),
    Word(Word),
}

pub(crate) struct Sentence {
    key: String,
    lower: bool,
    ink: Option<Color>,
    parts: Vec<Part>,
}

impl Sentence {
    pub(crate) fn new(key: impl Into<String>, lower: bool) -> Self {
        Self {
            key: key.into(),
            lower,
            ink: None,
            parts: Vec::new(),
        }
    }

    /// A line that isn't in the usual grey, such as one saying what is wrong.
    pub(crate) fn tint(mut self, ink: Color) -> Self {
        self.ink = Some(ink);
        self
    }

    pub(crate) fn say(mut self, words: &str) -> Self {
        self.parts
            .push(Part::Said(ui::case_names(self.lower, words)));
        self
    }

    /// A name or path inside the sentence, as written.
    pub(crate) fn name(mut self, name: impl Into<String>) -> Self {
        self.parts.push(Part::Said(name.into()));
        self
    }

    /// Code inside the sentence, in a chip.
    pub(crate) fn code(mut self, code: impl Into<String>) -> Self {
        self.parts.push(Part::Code(code.into()));
        self
    }

    pub(crate) fn word(mut self, word: Word) -> Self {
        self.parts.push(Part::Word(word));
        self
    }

    pub(crate) fn build(self, s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
        let ink = color(theme.ink);
        let accent = color(theme.accent);
        let lower = self.lower;
        let case = |text: String, written: bool| {
            if written {
                text
            } else {
                ui::case_names(lower, text)
            }
        };
        let mut said = String::new();
        let mut spans = Vec::new();
        let mut families = Vec::new();
        let mut chips = Vec::new();
        let mut links = Vec::new();
        let mut does: Vec<(String, Run)> = Vec::new();
        let mut menu = None;
        for part in self.parts {
            let start = said.len();
            match part {
                Part::Said(words) => said.push_str(&words),
                Part::Code(code) => {
                    said.push_str(&code);
                    let range = start..said.len();
                    spans.push(
                        Span::new(range.start, range.end)
                            .mono()
                            .size(type_scale::XS)
                            .color(ink),
                    );
                    families
                        .push(SpanStyle::new(range.start, range.end).family(type_scale::FONT_MONO));
                    let chip = SpanBox::new()
                        .bg(color(theme.muted).alpha(0.14))
                        .pad(4.0)
                        .radius(4.0);
                    chips.push((range, chip));
                }
                Part::Word(word) => {
                    let value = case(word.value, word.written);
                    said.push_str(&value);
                    let mut span = Span::new(start, said.len())
                        .color(ink)
                        .underline(ink.alpha(0.3));
                    if crate::settings::points_at(s, &word.id) {
                        span = span.bg(accent.alpha(0.28), 2.0);
                    }
                    spans.push(span);
                    let label = format!("{}, {value}", ui::case_names(lower, word.name));
                    let mut link = Link::new(start..said.len(), word.id.clone())
                        .role("button")
                        .label(label)
                        .hover(LinkPaint::new().bg(ink.alpha(0.09)).underline(ink))
                        .pressed(LinkPaint::new().bg(ink.alpha(0.15)).underline(ink))
                        .focused(LinkPaint::new().ring(accent, 1.5).underline(ink.alpha(0.3)));
                    let about = word.about.map(|about| ui::case_names(lower, about));
                    if let Some(help) = word.help.or(about) {
                        link = link.help(help);
                    }
                    links.push(link);
                    match word.press {
                        Press::Do(run) => does.push((word.id, run)),
                        Press::Choose(choices) => {
                            if let Some(open) = s.ui.word.as_ref().filter(|w| w.id == word.id) {
                                menu = Some((open.clone(), choices));
                            }
                        }
                    }
                }
            }
        }
        if let Some((open, choices)) = menu {
            let items = choices.into_iter().map(|choice| {
                let label = case(choice.label, choice.written);
                (
                    label,
                    choice.note.map(|n| ui::case_names(lower, n)),
                    choice.checked,
                    choice.blocked,
                    choice.apart,
                    choice.run,
                )
            });
            show_menu(&open, items.collect(), k, overlays);
        }
        let mut sentence = text(said)
            .key(self.key)
            .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(20.0))
            .color(self.ink.unwrap_or(color(theme.muted)))
            .wrap_anywhere()
            .spans(spans)
            .span_styles(families)
            .span_boxes(chips);
        for link in links {
            sentence = sentence.link(link);
        }
        sentence.on_link(move |s: &mut State, id: &str, tx: &mut Tx| {
            if let Some((_, run)) = does.iter().find(|(word, _)| word == id) {
                run(s, tx);
            } else if let Some(at) = tx.link_rect() {
                s.ui.word = Some(Opened { id: id.into(), at });
            }
        })
    }
}

type Entry = (String, Option<String>, bool, bool, bool, Run);

fn show_menu(open: &Opened, entries: Vec<Entry>, k: &Kit, overlays: &mut Vec<El>) {
    let [x, y, w, h] = open.at;
    // Stands where the word is drawn, under the key the menu hangs from.
    overlays.push(
        el().key(format!("{MENU}-trigger"))
            .pin(Some(x), Some(y), None, None)
            .size(w, h)
            .a11y_hidden(),
    );
    let mut menu = Menu::new(MENU)
        .open(true)
        .gutter(4.0)
        .focus_return(open.id.as_str())
        .on_close(|s: &mut State| s.ui.word = None);
    for (i, (label, note, checked, blocked, apart, run)) in entries.into_iter().enumerate() {
        if apart {
            menu = menu.separator();
        }
        let mut item = MenuItem::new(label).key(format!("{MENU}-{i}"));
        if !apart {
            item = item.checked(checked);
        }
        if let Some(note) = note {
            item = item.description(note).wrap(true);
        }
        menu = menu.item(item.aria_disabled(blocked).on_select_tx(
            move |s: &mut State, tx: &mut Tx| {
                s.ui.word = None;
                run(s, tx);
            },
        ));
    }
    menu.max_width(300.0)
        .build_overlay(&ui::menu_kit(k), overlays);
}
