//! The On this page view: the open note's headings.

use hibi_theme::{Colors, metrics, type_scale};
use rune::{El, Family, TextStyle, Tx, col, text};
use rune_kit::{Kit, shell::SidebarRow};

use super::{SELECTION, message};
use crate::{State, color, icons, note_index, ui};

pub(super) fn view(s: &State, theme: &Colors, k: &Kit) -> El {
    let Some(index) = s.active_note() else {
        return message(
            &icons::LIST_TREE,
            "No note open",
            "Open a note to see its headings.",
            k,
        );
    };
    let note = &s.notes[index];
    let headings = note
        .headings
        .get_or_init(|| note_index::headings(&note.edit.text, note.nodes()));
    if headings.is_empty() {
        return message(
            &icons::LIST_TREE,
            "No headings",
            "Add headings to this note to see them here.",
            k,
        );
    }
    let current = headings.partition_point(|heading| heading.offset <= note.edit.focus);
    let mut parents = Vec::new();
    let mut list = col().w_full();
    for (position, heading) in headings.iter().enumerate() {
        let offset = heading.offset;
        while parents.last().is_some_and(|&level| level >= heading.level) {
            parents.pop();
        }
        let level = text(format!("H{}", heading.level))
            .font(
                TextStyle::new(type_scale::XS, 500.0).family(Family::Named(type_scale::FONT_MONO)),
            )
            .color(k.c.icon_muted)
            .a11y_hidden();
        let selected = position + 1 == current;
        let mut item = SidebarRow::new(&heading.label)
            .avatar(level)
            .height(metrics::SIDEBAR_ROW_HEIGHT)
            .selected(selected)
            .on_select(move |s: &mut State, tx: &mut Tx| {
                if s.active_note() == Some(index) {
                    if s.notes[index].edit.range() != (offset, offset) {
                        s.mark_location();
                        s.notes[index].edit.set_caret(offset);
                    }
                    tx.focus(s.editor(), false);
                }
            })
            .build(k)
            .key(format!("outline-heading-{offset}"))
            .radius(0.0)
            .pl(metrics::SPACE_4 + parents.len() as f32 * metrics::SPACE_3)
            .pr(metrics::SPACE_3);
        if selected {
            item = ui::selected(item, SELECTION, color(theme.active), 0.0);
        }
        list = list.child(item);
        parents.push(heading.level);
    }
    list
}
