//! What Settings says about `config.json`: a tooltip on a value that comes from it, a way back
//! on one changed since, and one list of the changes. Nothing is locked.

use std::path::Path;

use hibi_theme::{Colors, metrics, type_scale};
use hibi_workspace::settings::{Difference, Kind, Place, Source, Wanted, general, workspace};
use rune::{El, TextStyle, Tx, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};
use serde_json::Value;

use super::{Section, change};
use crate::session::State;
use crate::workspace::folder_name;
use crate::{SANS, color, commands, icons, ui};

const FROM: &str = "From your config file";

/// A path as settings and as `differences` name it.
fn id(place: &Place) -> String {
    match place {
        Place::General(key) => (*key).to_owned(),
        Place::Hotkey(command) => format!("hotkeys.{command}"),
        Place::Workspace(_, name) => format!("workspace.{name}"),
    }
}

fn source(s: &State, place: &Place) -> Source {
    match place {
        Place::Workspace(key, name) => s.ui.prefs.workspaces.source(key, name),
        general => s.ui.prefs.source(&id(general)),
    }
}

/// The config file's value at `place`, in words.
fn says(s: &State, place: &Place, value: &Value) -> String {
    let low = s.ui.prefs.lowercase_ui;
    let kind = match place {
        Place::General(key) => general(key).map(|row| row.setting.kind),
        Place::Workspace(_, name) => workspace(name).map(|setting| setting.kind),
        Place::Hotkey(_) => Some(Kind::Hotkeys),
    };
    let default = || ui::case_names(low, "the default");
    match (kind, value) {
        (Some(Kind::Hotkeys), Value::String(keys)) => match keys.parse::<rune::Shortcut>() {
            Ok(shortcut) => shortcut.keycaps().concat(),
            Err(_) => ui::case_names(low, "no shortcut"),
        },
        (_, Value::Null) => default(),
        (_, Value::Bool(on)) => ui::case_names(low, if *on { "on" } else { "off" }),
        (Some(Kind::Scheme(_)), Value::String(scheme)) => hibi_theme::colorscheme(scheme)
            .map_or_else(|| scheme.clone(), |scheme| scheme.name.to_owned()),
        (Some(Kind::Path), Value::String(path)) => super::display_path(Path::new(path)),
        (_, Value::String(text)) => match text.as_str() {
            "\t" => ui::case_names(low, "tabs"),
            "  " => ui::case_names(low, "2 spaces"),
            "    " => ui::case_names(low, "4 spaces"),
            "typst" => "Typst".into(),
            "latex" => "LaTeX".into(),
            _ => text.clone(),
        },
        (_, value) => value.to_string(),
    }
}

/// The config file's value at `place`, when it states one.
fn stated(s: &State, place: &Place) -> Option<Value> {
    let prefs = &s.ui.prefs;
    match place {
        Place::General(key) => prefs.config().value(key).cloned(),
        Place::Hotkey(command) => (prefs.config().hotkeys.get(command)).map(|k| k.clone().into()),
        Place::Workspace(key, name) => prefs.workspaces.config_value(key, name).cloned(),
    }
}

/// `control` as the config file leaves it: as it is, with a tooltip when the value is the
/// file's, or with a way back beside it when it was changed since.
pub(super) fn control(s: &State, k: &Kit, place: Place, control: El) -> El {
    let low = s.ui.prefs.lowercase_ui;
    match source(s, &place) {
        Source::Config => holder()
            .key(format!("from-config-{}", id(&place)))
            .help(ui::case_names(low, FROM))
            .description(ui::case_names(low, FROM))
            .child(control),
        Source::Changed => {
            let value = stated(s, &place).unwrap_or_default();
            let tip = format!(
                "{} {}",
                ui::case_names(low, "Your config file says"),
                says(s, &place, &value)
            );
            holder().child(back(s, k, place, tip, None)).child(control)
        }
        _ => control,
    }
}

/// [`control`] for a value that is a word of a sentence. Only the way back takes room, beside
/// the row's own control, and it says which word it is for.
pub(crate) fn beside_word(
    s: &State,
    k: &Kit,
    place: Place,
    word: &str,
    name: &str,
    control: El,
) -> El {
    if source(s, &place) != Source::Changed {
        return control;
    }
    let low = s.ui.prefs.lowercase_ui;
    let value = stated(s, &place).unwrap_or_default();
    let tip = format!(
        "{}: {} {}",
        ui::case_names(low, name),
        ui::case_names(low, "your config file says"),
        says(s, &place, &value)
    );
    holder()
        .child(back(s, k, place, tip, Some(word.to_owned())))
        .child(control)
}

/// What a word's tooltip says when its value is the config file's.
pub(crate) fn word_help(s: &State, place: &Place) -> String {
    if source(s, place) == Source::Config {
        ui::case_names(s.ui.prefs.lowercase_ui, FROM)
    } else {
        String::new()
    }
}

fn holder() -> El {
    row().gap(metrics::SPACE_2).center_y()
}

/// The way back to the config file's value. One for a word marks it while the pointer is here.
fn back(s: &State, k: &Kit, place: Place, tip: String, word: Option<String>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let key = format!("go-back-{}", id(&place));
    let label = ui::case_names(low, "Go back to your config file’s value");
    let back = ui::tool(&key, &label, &icons::UNDO_2, false, k)
        .help(tip.clone())
        .description(tip)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.ui.marked = None;
            go_back(s, std::slice::from_ref(&place), tx)
        });
    match word {
        Some(word) => back.on_hover_change(move |s: &mut State, on, _: &mut Tx| {
            s.ui.marked = on.then(|| word.clone());
        }),
        None => back,
    }
}

fn go_back(s: &mut State, places: &[Place], tx: &mut Tx) {
    let before = s.ui.prefs.clone();
    if change(s, |prefs| {
        places.iter().for_each(|place| prefs.go_back(place))
    }) {
        super::took_effect(s, &before, tx);
    }
}

/// A difference as `config.json` spells it.
fn raw_key(place: &Place) -> String {
    match place {
        Place::Workspace(_, name) => (*name).to_owned(),
        _ => id(place),
    }
}

/// What Settings calls a difference, and the page or folder it belongs to.
fn name(place: &Place) -> (String, String) {
    let page = |section: Section| section.label().to_owned();
    match place {
        Place::General(key) => super::search::named(key).map_or_else(
            || ((*key).to_owned(), String::new()),
            |(section, label)| (label, page(section)),
        ),
        Place::Hotkey(command) => (
            commands::name(command).map_or_else(|| id(place), str::to_owned),
            page(Section::Hotkeys),
        ),
        Place::Workspace(folder, name) => (
            super::workspaces::label(name).to_owned(),
            folder_name(Path::new(folder)),
        ),
    }
}

fn count_line(count: usize) -> String {
    if count == 1 {
        "1 setting differs from your config file".into()
    } else {
        format!("{count} settings differ from your config file")
    }
}

/// What the file says that Settings has to mention, over every page.
pub(super) fn lines(s: &State, theme: &Colors) -> Option<El> {
    let low = s.ui.prefs.lowercase_ui;
    let config = s.ui.prefs.config();
    let count = s.ui.prefs.differences().len();
    let small = TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8);
    let note = |key: String, words: String| {
        text(words)
            .key(key)
            .font(small)
            .color(color(theme.muted))
            .wrap()
    };
    let mut lines = Vec::new();
    if let Some(why) = &config.broken {
        lines.push(note(
            "config-broken".into(),
            ui::case_names(low, format!("Your config file can’t be read. {why}")),
        ));
    }
    for (i, problem) in config.problems.iter().enumerate() {
        lines.push(note(
            format!("config-problem-{i}"),
            format!(
                "{} {problem}",
                ui::case_names(low, "Ignored in your config file:")
            ),
        ));
    }
    if count > 0 {
        // Not a call to action: muted until the pointer is on it.
        let words = ui::case_names(low, count_line(count));
        let under = if s.ui.differences_hovered {
            color(theme.muted)
        } else {
            rune::Color::TRANSPARENT
        };
        let underline = rune::Span::new(0, words.len()).underline(under);
        let line = text(words)
            .key("config-differences")
            .role("button")
            .focusable(true)
            .font(small)
            .color(color(theme.muted))
            .spans(vec![underline])
            .on_hover_change(|s: &mut State, on, _: &mut Tx| s.ui.differences_hovered = on)
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.ui.differences_open = true;
                tx.focus_when_shown("differences-close", false);
            });
        lines.push(row().child(line));
    }
    (!lines.is_empty()).then(|| {
        col()
            .key("config-lines")
            .w_full()
            .gap(metrics::SPACE_1)
            .mb(metrics::SPACE_4)
            .children(lines)
    })
}

/// The list of differences.
pub(super) fn dialog(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    if !s.ui.differences_open {
        return;
    }
    let low = s.ui.prefs.lowercase_ui;
    let found = s.ui.prefs.differences();
    let small = TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8);
    let mut list = col()
        .key("differences")
        .w_full()
        .max_h(320.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .px(metrics::SPACE_4);
    for (
        i,
        Difference {
            place,
            yours,
            config,
        },
    ) in found.iter().enumerate()
    {
        let (title, beside) = name(place);
        let title = text(ui::case_names(low, title))
            .key(format!("difference-{i}"))
            .font(crate::UI)
            .color(color(theme.ink))
            .truncate()
            .shrink()
            .min_w(0.0)
            // The key the file spells it with.
            .help(raw_key(place))
            .description(raw_key(place));
        let beside = (!beside.is_empty()).then(|| {
            text(ui::case_names(low, beside))
                .key(format!("difference-{i}-page"))
                .font(small)
                .color(color(theme.muted))
                .shrink_by(0.0)
        });
        let heading = row()
            .gap(metrics::SPACE_2)
            .items_baseline()
            .child(title)
            .children(beside);
        let words = format!(
            "{} {}. {} {}.",
            ui::case_names(low, "Your config file says"),
            says(s, place, config),
            ui::case_names(low, "Now"),
            says(s, place, yours),
        );
        let target = place.clone();
        list = list.child(
            row()
                .w_full()
                .py(metrics::SPACE_2)
                .gap(metrics::SPACE_3)
                .center_y()
                .child(
                    col().grow(1.0).min_w(0.0).gap(3.0).child(heading).child(
                        text(words)
                            .key(format!("difference-{i}-words"))
                            .font(small)
                            .color(color(theme.muted))
                            .wrap(),
                    ),
                )
                .child(
                    Button::new(ui::case_names(low, "Go back"))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            go_back(s, std::slice::from_ref(&target), tx);
                        })
                        .build(k)
                        .key(format!("difference-{i}-back")),
                ),
        );
    }
    let close = |s: &mut State, _: &mut Tx| s.ui.differences_open = false;
    let every: Vec<Place> = found.into_iter().map(|d| d.place).collect();
    let actions = row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .child(
            row()
                // A ghost button's label lines up with the list above it.
                .ml(-metrics::SPACE_3)
                .children(super::copy::buttons(
                    s,
                    k,
                    Wanted::Differences,
                    ButtonVariant::Ghost,
                )),
        )
        .child(spacer())
        .child(
            Button::new(ui::case_names(low, "Go back for all"))
                .disabled(every.is_empty())
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    go_back(s, &every, tx);
                    s.ui.differences_open = false;
                })
                .build(k)
                .key("differences-back-all"),
        )
        .child(
            Button::new(ui::case_names(low, "Done"))
                .on_press(close)
                .build(k)
                .key("differences-close"),
        );
    Dialog::new(
        "differences-dialog",
        ui::case_names(low, "Changed from your config file"),
    )
    .open(true)
    .width(580.0)
    .fit()
    .close_button(false)
    .on_close_tx(close)
    .child(col().w_full().child(list).child(actions))
    .build(k, overlays);
}
