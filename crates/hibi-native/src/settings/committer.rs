//! Who backups commit as, on the General page.

use hibi_theme::Colors;
use hibi_workspace::settings::{Committer, Place};
use rune::{El, Tx, col, text};
use rune_kit::{Kit, TextInput};

use super::{change, group, setting_with_detail, subheading};
use crate::session::State;
use crate::{UI, color, ui};

const WRITE_IT: &str = "Write it as Name <email@example.com>.";

fn save(s: &mut State) {
    let text = s.ui.committer.text.trim().to_owned();
    if !text.is_empty() && Committer::parse(&text).is_none() {
        s.ui.committer_error = Some(WRITE_IT);
        return;
    }
    s.ui.committer_error = None;
    let value = (!text.is_empty()).then_some(text);
    if value != s.ui.prefs.committer && change(s, |prefs| prefs.committer = value) {
        s.backups.changed();
    }
}

pub(super) fn section(s: &State, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let field = TextInput::new(&s.ui.committer)
        .label(ui::case(low, "Committer for backups"))
        .placeholder("Name <email@example.com>")
        .width(Some(260.0))
        .on_edit(|s: &mut State| &mut s.ui.committer)
        .on_submit(|s: &mut State, _: &mut Tx| save(s))
        .on_blur(|s: &mut State, _: &mut Tx| save(s))
        .build(k)
        .key("committer");
    let detail = match s.ui.committer_error {
        Some(error) => text(ui::case(low, error))
            .key("committer-error")
            .font(UI)
            .color(color(theme.status_danger))
            .wrap(),
        None => super::detail_text(theme, ui::case(low, "Empty uses each repository’s own.")),
    };
    let row = setting_with_detail(
        theme,
        "setting-committer",
        &ui::case(low, "Committer for backups"),
        Some(detail),
        super::from_config::control(s, k, Place::General("backups.committer"), field),
    );
    col()
        .w_full()
        .child(subheading(theme, &ui::case(low, "Backups")))
        .child(group(theme, "committer-group", vec![row]))
}
