//! The Dependencies page (`DependencySettings.tsx`): the programs Hibi runs, and where they are.

use hibi_theme::{Colors, metrics};
use hibi_workspace::tools::Origin;
use rune::{El, FileDialogOptions, Tx, col, row, text};
use rune_kit::{Button, Kit};

use super::{change, group, setting};
use crate::preview::typeset::{Engine, compiler};
use crate::session::State;
use crate::{UI, color};

fn choose(tx: &mut Tx, engine: Engine) {
    let options = FileDialogOptions {
        title: format!("Choose the {} program", engine.label()),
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
    let label = engine.label();
    let key = engine.command();
    let found = compiler(s, s.active_note(), engine);
    let chosen = engine.chosen(&s.ui.prefs).is_some();
    let status = match &found {
        Some(tool) => {
            let origin = match tool.origin {
                Origin::Chosen => "Chosen by you",
                Origin::Project => "From this project’s environment",
                Origin::System => "Found on this computer",
            };
            format!("{origin}: {}", tool.path.display())
        }
        None if chosen => "There is no program at the path you chose.".into(),
        None => format!("Install {label}, then check again, or choose the program."),
    };
    let buttons = row()
        .gap(metrics::SPACE_2)
        .children(chosen.then(|| {
            Button::new("Find automatically")
                .on_press(move |s: &mut State, _: &mut Tx| {
                    change(s, |prefs| *engine.pref(prefs) = None);
                    s.typeset.look_again();
                })
                .build(k)
                .key(format!("{key}-automatic"))
        }))
        .children((!chosen).then(|| {
            Button::new("Check again")
                .on_press(|s: &mut State, _: &mut Tx| s.typeset.look_again())
                .build(k)
                .key(format!("{key}-check"))
        }))
        .child(
            Button::new("Choose…")
                .on_press(move |_: &mut State, tx: &mut Tx| choose(tx, engine))
                .build(k)
                .key(format!("{key}-choose")),
        );
    setting(theme, &format!("setting-{key}"), label, status, buttons)
}

pub fn page(s: &State, theme: &Colors, k: &Kit) -> El {
    col()
        .key("dependencies")
        .w_full()
        .gap(metrics::SPACE_4)
        .child(
            text(
                "Hibi runs these programs from this computer. A project’s own version comes first.",
            )
            .font(UI)
            .color(color(theme.muted))
            .wrap(),
        )
        .child(group(
            theme,
            "dependencies-group",
            vec![
                dependency(s, theme, k, Engine::Typst),
                dependency(s, theme, k, Engine::Latex),
                dependency(s, theme, k, Engine::Pandoc),
            ],
        ))
}
