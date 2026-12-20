//! The Dependencies page (`DependencySettings.tsx`): the programs Hibi runs, and where they are.

use hibi_theme::{Colors, metrics};
use hibi_workspace::tools::Origin;
use rune::{El, FileDialogOptions, Tx, col, row, text};
use rune_kit::{Button, Kit};

use super::{change, group, setting};
use crate::preview::typeset::compiler;
use crate::session::State;
use crate::{UI, color};

fn choose(_: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Choose the Typst program".into(),
        ..Default::default()
    };
    tx.open_files(options, |s: &mut State, result, _| match result {
        Ok(Some(paths)) => {
            let path = paths.into_iter().next();
            change(s, |prefs| prefs.typst = path);
            s.typeset.look_again();
        }
        Ok(None) => {}
        Err(err) => s.ui.error = Some(format!("Couldn’t open the file picker. {err}")),
    });
}

pub fn page(s: &State, theme: &Colors, k: &Kit) -> El {
    let found = compiler(s, s.active_note());
    let chosen = s.ui.prefs.typst.is_some();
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
        None => "Not found. Install Typst, then check again, or choose the program.".into(),
    };
    let button = |key: &'static str, label: &str, run: fn(&mut State, &mut Tx)| {
        Button::new(label).on_press(run).build(k).key(key)
    };
    let buttons = row()
        .gap(metrics::SPACE_2)
        .children(chosen.then(|| {
            button("typst-automatic", "Find automatically", |s, _| {
                change(s, |prefs| prefs.typst = None);
                s.typeset.look_again();
            })
        }))
        .children(
            (!chosen).then(|| button("typst-check", "Check again", |s, _| s.typeset.look_again())),
        )
        .child(button("typst-choose", "Choose…", choose));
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
            vec![setting(theme, "setting-typst", "Typst", status, buttons)],
        ))
}
