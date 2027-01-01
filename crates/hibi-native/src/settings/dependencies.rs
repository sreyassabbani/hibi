//! The Dependencies page (`DependencySettings.tsx`): the programs Hibi runs, and where they are.

use std::path::{Path, PathBuf};

use hibi_theme::{Colors, metrics};
use hibi_workspace::settings::Place;
use hibi_workspace::tools::Origin;
use rune::{El, FileDialogOptions, Tx, row};
use rune_kit::{Button, IconButton, IconButtonVariant, Kit};

use super::{change, detail_text, group, path_detail, setting_with_detail};
use crate::preview::typeset::{Engine, compiler};
use crate::session::State;
use crate::{icons, ui};

pub(super) fn refresh(k: &Kit, engine: Engine, low: bool) -> El {
    let label = ui::case_names(low, format!("Check for {} again", engine.label()));
    IconButton::new(&icons::RESET)
        .variant(IconButtonVariant::Outline)
        .label(label.clone())
        .on_press(|s: &mut State, _: &mut Tx| s.typeset.look_again())
        .build(k)
        .help(label)
        .key(format!("{}-check", engine.command()))
}

fn choose(tx: &mut Tx, engine: Engine, directory: Option<PathBuf>) {
    let options = FileDialogOptions {
        title: format!("Choose the {} program", engine.label()),
        directory,
        ..Default::default()
    };
    tx.open_files(options, move |s: &mut State, result, _| match result {
        Ok(Some(paths)) => {
            let path = paths.into_iter().next();
            change(s, |prefs| *engine.pref(prefs) = path);
            s.typeset.look_again();
        }
        Ok(None) => {}
        Err(err) => s.ui.error = Some(format!("Couldn’t open the file picker. {err}")),
    });
}

fn dependency(s: &State, theme: &Colors, k: &Kit, engine: Engine) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let case = |text: &str| ui::case_names(low, text);
    let label = engine.label();
    let key = engine.command();
    let found = compiler(s, s.active_note(), engine);
    let chosen = engine.chosen(&s.ui.prefs);
    let path = found.as_ref().map(|tool| tool.path.as_path()).or(chosen);
    let directory = path.and_then(Path::parent).map(Path::to_owned);
    let status = match &found {
        Some(tool) => {
            let origin = match tool.origin {
                Origin::Chosen => "Chosen by you",
                Origin::Project => "From this project’s environment",
                Origin::System => "Found on this computer",
            };
            path_detail(theme, &format!("{}: ", case(origin)), &tool.path, "")
        }
        None => match chosen {
            Some(path) => path_detail(theme, &case("No executable at "), path, ""),
            None => detail_text(
                theme,
                case(&format!(
                    "Install {label}, then check again, or choose the program."
                )),
            ),
        },
    };
    let buttons = row()
        .gap(metrics::SPACE_2)
        .children(chosen.is_some().then(|| {
            Button::new(case("Find automatically"))
                .on_press(move |s: &mut State, _: &mut Tx| {
                    change(s, |prefs| *engine.pref(prefs) = None);
                    s.typeset.look_again();
                })
                .build(k)
                .key(format!("{key}-automatic"))
        }))
        .child(refresh(k, engine, low))
        .child(
            Button::new(case(if path.is_some() {
                "Change…"
            } else {
                "Choose…"
            }))
            .on_press(move |_: &mut State, tx: &mut Tx| choose(tx, engine, directory.clone()))
            .build(k)
            .key(format!("{key}-choose")),
        );
    setting_with_detail(
        theme,
        &format!("setting-{key}"),
        label,
        Some(status),
        super::from_config::control(
            s,
            k,
            Place::General(match engine {
                Engine::Typst => "tools.typst",
                Engine::Latex => "tools.tectonic",
                Engine::Pandoc => "tools.pandoc",
            }),
            buttons,
        ),
    )
}

pub fn page(s: &State, theme: &Colors, k: &Kit) -> El {
    group(
        theme,
        "dependencies-group",
        vec![
            dependency(s, theme, k, Engine::Typst),
            dependency(s, theme, k, Engine::Latex),
            dependency(s, theme, k, Engine::Pandoc),
        ],
    )
}
