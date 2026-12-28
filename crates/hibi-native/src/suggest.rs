//! The list of suggestions under the caret that typing `/`, `@` or `[[` opens: its drawing, its keys
//! and its place. The note field keeps keyboard focus throughout.

use std::rc::Rc;

use hibi_theme::{Colors, metrics};
use rune::{Cx, El, Key, KeyEvent, Mods, ScrollSpec, Tx, col, row, spacer, text};
use rune_kit::{Kit, Placement, popover};

use crate::session::State;
use crate::{UI, color, ui};

const ROW: f32 = 30.0;

/// Where a trigger stands: the buffer, its revision and a byte in it.
pub type Spot = (u64, u64, usize);

#[derive(Default)]
pub struct Menu {
    /// Escape closed the menu for this trigger.
    pub dismissed: Option<Spot>,
    pub selected: usize,
    /// Where the caret was after the latest edit. A menu that only opens on typing asks for
    /// it, so moving the caret past an old trigger doesn't open one.
    pub typed: Option<Spot>,
}

/// The selection moved or the text changed.
pub fn changed(s: &mut State) {
    s.suggest.selected = 0;
    s.suggest.dismissed = None;
}

/// One menu's keys, which tell its elements apart.
pub struct Look {
    pub menu: &'static str,
    pub list: &'static str,
    pub highlight: &'static str,
    /// What rows' keys start with.
    pub row: &'static str,
    /// Its accessibility name.
    pub name: &'static str,
}

pub struct Item {
    pub id: String,
    pub label: String,
    /// Shown muted at the right.
    pub detail: Option<String>,
}

pub enum Pressed {
    /// Moved the selection, or closed the menu.
    Handled,
    Accept(usize),
    Other,
}

/// The arrows, Enter, Tab and Escape, for a menu of `len` rows whose trigger is at `spot`.
pub fn key(
    menu: &mut Menu,
    look: &Look,
    spot: Spot,
    len: usize,
    event: &KeyEvent,
    tx: &mut Tx,
) -> Pressed {
    if event.mods != Mods::NONE || len == 0 {
        return Pressed::Other;
    }
    let selected = menu.selected.min(len - 1);
    match event.key {
        Key::Escape => menu.dismissed = Some(spot),
        Key::Up | Key::Down => {
            menu.selected = if event.key == Key::Up {
                (selected + len - 1) % len
            } else {
                (selected + 1) % len
            };
            let y = menu.selected.saturating_sub(4) as f32 * ROW;
            tx.scroll_to_instant(look.list, 0.0, y);
        }
        Key::Enter | Key::Tab => return Pressed::Accept(selected),
        _ => return Pressed::Other,
    }
    Pressed::Handled
}

#[allow(clippy::too_many_arguments)]
pub fn overlay(
    s: &State,
    cx: &Cx<State>,
    theme: &Colors,
    kit: &Kit,
    look: &Look,
    items: Vec<Item>,
    accept: impl Fn(&mut State, usize, &mut Tx) + 'static,
    overlays: &mut Vec<El>,
) {
    overlay_with_preview(s, cx, theme, kit, look, items, None, accept, overlays);
}

#[allow(clippy::too_many_arguments)]
pub fn overlay_with_preview(
    s: &State,
    cx: &Cx<State>,
    theme: &Colors,
    kit: &Kit,
    look: &Look,
    items: Vec<Item>,
    preview: Option<String>,
    accept: impl Fn(&mut State, usize, &mut Tx) + 'static,
    overlays: &mut Vec<El>,
) {
    if items.is_empty() {
        return;
    }
    let Some(rect) = cx.caret(s.editor()) else {
        return;
    };
    let selected = s.suggest.selected.min(items.len() - 1);
    let accept = Rc::new(accept);
    let rows = items.into_iter().enumerate().map(|(position, item)| {
        let accept = accept.clone();
        let label = item.detail.as_ref().map_or_else(
            || item.label.clone(),
            |detail| format!("{} {detail}", item.label),
        );
        let row = row()
            .key(format!("{}-{}", look.row, item.id))
            .role("option")
            .label(label)
            .a11y_selected(selected == position)
            .h(ROW)
            .shrink_by(0.0)
            .w_full()
            .px(metrics::SPACE_2)
            .center_y()
            .radius(metrics::RADIUS_CONTROL)
            .hover(kit.c.hover)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut State, tx: &mut Tx| accept(s, position, tx))
            .child(
                text(item.label)
                    .font(UI)
                    .color(color(theme.ink))
                    .truncate()
                    .shrink()
                    .min_w(0.0),
            )
            .children(item.detail.map(|detail| {
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(metrics::SPACE_2)
                    .child(spacer())
                    .child(if look.row == "wiki" {
                        let len = detail.len();
                        ui::path(text(detail).font(UI), 0..len, theme)
                            .elide_head()
                            .shrink()
                            .min_w(0.0)
                    } else {
                        text(detail).font(UI).color(color(theme.muted))
                    })
            }));
        if position == selected {
            ui::selected(row, look.highlight, kit.c.pressed, metrics::RADIUS_CONTROL)
        } else {
            row
        }
    });
    let menu = col()
        .key(look.menu)
        .role("listbox")
        .label(look.name)
        .w(280.0)
        .max_h(252.0)
        .clip_rounded(metrics::RADIUS_POPOVER)
        .padding(metrics::MENU_PADDING)
        .child(
            col()
                .key(look.list)
                .w_full()
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(rows),
        )
        .children(preview.filter(|p| !p.is_empty()).map(|excerpt| {
            col()
                .w_full()
                .shrink_by(0.0)
                .mt(metrics::SPACE_1)
                .border_sides([1.0, 0.0, 0.0, 0.0], color(theme.border))
                .px(metrics::SPACE_2)
                .py(metrics::SPACE_2)
                .child(
                    text(excerpt)
                        .key("wiki-preview")
                        .font(UI)
                        .w_full()
                        .wrap()
                        .max_lines(2)
                        .color(color(theme.muted)),
                )
        }));
    let menu = popover::raised(kit, menu, metrics::RADIUS_POPOVER);
    overlays.push(popover::anchored_rect(
        kit,
        menu,
        rect,
        Placement::BottomStart,
        4.0,
    ));
}
