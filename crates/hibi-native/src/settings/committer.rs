//! Who backups commit as: a word in the sentence of the General page and of a folder's backups,
//! which opens a dialog.

use hibi_theme::{Colors, metrics};
use hibi_workspace::settings::{Committer, Place};
use rune::{El, Tx, col, el, row};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, TextInput};

use super::sentence::{Sentence, Word};
use super::{change, group, setting_with_detail, subheading};
use crate::session::State;
use crate::{color, ui};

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

pub(super) fn section(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let place = Place::General("backups.committer");
    let word = Word::new("backups.committer", "Committer for backups", "");
    let word = match &s.ui.prefs.committer {
        Some(committer) => word.value(committer.clone()).as_written(),
        None => word.value("each repository’s own name"),
    };
    let word = word
        .help(super::from_config::word_help(s, &place))
        .does(ask);
    let says = Sentence::new("committer-says", low)
        .say("Commits as ")
        .word(word)
        .build(s, theme, k, overlays);
    let back = super::from_config::beside_word(
        s,
        k,
        place,
        "backups.committer",
        "Committer for backups",
        el(),
    );
    let row = setting_with_detail(
        theme,
        "setting-committer",
        &ui::case_names(low, "Committer for backups"),
        Some(says),
        back,
    );
    col()
        .w_full()
        .child(subheading(theme, &ui::case_names(low, "Backups")))
        .child(group(theme, "committer-group", vec![row]))
}

const ASKED: &str = "committer-ask";

/// Opens the dialog.
pub fn ask(s: &mut State, tx: &mut Tx) {
    reset(s);
    s.ui.naming_committer = true;
    tx.focus_when_shown(ASKED, false);
}

/// Puts the field back to what is in effect.
fn reset(s: &mut State) {
    s.ui.committer = rune::TextEdit::new(s.ui.prefs.committer.as_deref().unwrap_or_default());
    s.ui.committer_error = None;
}

fn close(s: &mut State) {
    s.ui.naming_committer = false;
    reset(s);
}

fn agree(s: &mut State, _: &mut Tx) {
    save(s);
    if s.ui.committer_error.is_none() {
        close(s);
    }
}

pub fn dialog(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    if !s.ui.naming_committer {
        return;
    }
    let low = s.ui.prefs.lowercase_ui;
    let field = TextInput::new(&s.ui.committer)
        .label(ui::case_names(low, "Committer for backups"))
        .placeholder("Name <email@example.com>")
        .width(None)
        .on_edit(|s: &mut State| &mut s.ui.committer)
        .on_submit(agree)
        .build(k)
        .key(ASKED);
    let detail = match s.ui.committer_error {
        Some(error) => super::detail_text(theme, ui::case_names(low, error))
            .key("committer-ask-error")
            .color(color(theme.status_danger)),
        None => super::detail_text(
            theme,
            ui::case_names(
                low,
                "For every folder’s backups. Empty uses each repository’s own.",
            ),
        ),
    };
    let actions = row()
        .w_full()
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new(ui::case_names(low, "Cancel"))
                .on_press(|s: &mut State, _: &mut Tx| close(s))
                .build(k)
                .key("committer-cancel"),
        )
        .child(
            Button::new(ui::case_names(low, "Save"))
                .variant(ButtonVariant::Contrast)
                .on_press(agree)
                .build(k)
                .key("committer-save"),
        );
    let content = col()
        .w_full()
        .px(metrics::SPACE_4)
        .pb(metrics::SPACE_4)
        .gap(metrics::SPACE_3)
        .child(field)
        .child(detail)
        .child(actions);
    Dialog::new("committer-dialog", ui::case_names(low, "Commit backups as"))
        .open(true)
        .width(420.0)
        .fit()
        .close_button(true)
        // The word that asked, which Rune can’t find for itself among a sentence’s.
        .focus_return("backups.committer")
        .on_close_tx(|s: &mut State, _: &mut Tx| close(s))
        .child(content)
        .build(k, overlays);
}
