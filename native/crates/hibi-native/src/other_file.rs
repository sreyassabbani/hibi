//! The page for a file that isn't text: a picture, or a way to open it elsewhere.

use hibi_theme::{Colors, metrics, type_scale};
use rune::{El, TextStyle, Tx, col, icon, row, text};
use rune_kit::{Button, Kit};

use crate::session::State;
use crate::{SANS, UI, color, icons, preview};

pub fn page(s: &State, index: usize, theme: &Colors, k: &Kit) -> El {
    let path = &s.others[index];
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let page = col()
        .key("other-file")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .center()
        .padding(metrics::SPACE_6)
        .gap(metrics::SPACE_3)
        .fill(color(theme.background));
    if let Some(picture) = preview::picture(s, path) {
        return page.child(
            picture
                .key("other-picture")
                .role("img")
                .label(name.into_owned()),
        );
    }
    let open = path.clone();
    let look = path.clone();
    let shown = path.clone();
    page.child(
        icon(&icons::FILE, 32.0)
            .color(color(theme.muted))
            .a11y_hidden(),
    )
    .child(
        text(name.into_owned())
            .font(TextStyle::new(type_scale::HEADING, 500.0).family(SANS))
            .color(color(theme.ink)),
    )
    .child(
        text("Hibi can’t open this type of file.")
            .font(UI)
            .color(color(theme.muted)),
    )
    .child(
        row()
            .gap(metrics::SPACE_2)
            .pt(metrics::SPACE_2)
            .child(
                Button::new("Open in default app")
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        if let Err(err) = tx.open_path(&open) {
                            s.error = Some(format!("Couldn’t open {}. {err:?}", open.display()));
                        }
                    })
                    .build(k)
                    .key("open-elsewhere"),
            )
            .child(
                Button::new("Quick Look")
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        if let Err(err) = tx.quick_look_path(&look) {
                            s.error = Some(format!("Couldn’t show {}. {err:?}", look.display()));
                        }
                    })
                    .build(k)
                    .key("quick-look"),
            )
            .child(
                Button::new("Show in Finder")
                    .on_press(move |s: &mut State, tx: &mut Tx| s.reveal(&shown, tx))
                    .build(k)
                    .key("show-in-finder"),
            ),
    )
}

/// A capture of a file Hibi can't open.
pub fn scene(s: &mut State) {
    s.workspace_scene(false);
    if let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) {
        let _ = std::fs::write(root.join("Seeds.numbers"), [0u8, 159, 146, 150]);
        s.rescan();
        let _ = s.open_file(&root.join("Seeds.numbers"));
    }
}
