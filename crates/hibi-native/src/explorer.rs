//! The workspace tree's own interactions, as in Electron's `Sidebar.tsx`: selecting several rows,
//! dragging them into folders, and the actions on a selection.
//!
//! A drop lands in the folder under the pointer: a folder row's own folder, a file row's parent,
//! or the workspace root below the last row. Unlike Electron, a closed folder also opens when the
//! pointer rests on it.

use std::path::PathBuf;

use hibi_theme::{Colors, metrics};
use rune::{
    DragPayload, El, Key, KeyEvent, Mods, PayloadHover, PayloadHoverPhase, PointerPress, Tx,
    WakeKey, row, text,
};
use rune_kit::Kit;

use crate::menus::{self, Target};
use crate::session::State;
use crate::{UI, color, ui};

const EXPAND_WAKE: WakeKey = WakeKey::new(0x4849_4254);
/// How long the pointer rests on a closed folder before it opens.
const EXPAND_AFTER: f64 = 0.6;

/// The rows being dragged, from the workspace they were picked up in.
pub struct Dragged {
    root: PathBuf,
    pub paths: Vec<String>,
}

/// The drop target under a dragged row.
struct Over {
    /// The row under the pointer, or empty for the space below the rows.
    row: String,
    /// Where a drop goes. Empty is the workspace root.
    folder: String,
    /// Whether the dragged entries can go there.
    valid: bool,
    since: f64,
}

#[derive(Default)]
pub struct Explorer {
    over: Option<Over>,
}

impl State {
    /// Where a drop on `row` goes: into a folder, or beside a file.
    fn drop_folder(&self, row: &str) -> String {
        if self.is_folder(row) {
            row.to_owned()
        } else {
            row.rsplit_once('/')
                .map_or_else(String::new, |(parent, _)| parent.to_owned())
        }
    }

    /// The entries a drag or a menu on `id` acts on: the whole selection if `id` is part of it.
    pub fn picked(&self, id: &str) -> Vec<String> {
        match &self.workspace {
            Some(ws) if ws.tree.is_selected(id) => ws.tree.selected().map(str::to_owned).collect(),
            _ => vec![id.to_owned()],
        }
    }

    fn accepts(&self, dragged: &Dragged, folder: &str) -> bool {
        self.workspace
            .as_ref()
            .is_some_and(|ws| ws.root == dragged.root)
            && !dragged.paths.iter().any(|path| {
                folder
                    .strip_prefix(path.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    }

    /// Where the drop highlight is: the folder a drop would go to, empty for the root.
    pub fn drop_target(&self) -> Option<&str> {
        let over = self.explorer.over.as_ref().filter(|over| over.valid)?;
        Some(&over.folder)
    }
}

/// A right click on a row outside the selection picks it, then the menu acts on the selection.
pub fn menu(s: &mut State, id: &str, at: PointerPress, _: &mut Tx) {
    if let Some(ws) = &mut s.workspace
        && !ws.tree.is_selected(id)
    {
        ws.tree.select(id);
    }
    let picked = s.picked(id);
    let target = if picked.len() > 1 {
        Target::Group(picked)
    } else {
        Target::Entry(id.to_owned())
    };
    menus::open(s, target, at);
}

/// Space adds the row under the cursor to the selection or takes it out. The tree would
/// otherwise open it, as Return does. Escape drops a group.
pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let space = matches!(&event.key, Key::Text(t) if t == " ");
    if s.modal()
        || event.mods != Mods::NONE
        || !(space || event.key == Key::Escape)
        || !tx.focus_within(crate::workspace::TREE)
    {
        return false;
    }
    let Some(ws) = &mut s.workspace else {
        return false;
    };
    let Some(cursor) = ws.tree.cursor().map(str::to_owned) else {
        return false;
    };
    if ws.tree.editing().is_some() {
        return false;
    }
    // Escape narrows a group back to the row under the cursor.
    if !space {
        let group = ws.tree.selected().nth(1).is_some();
        if group {
            ws.tree.select(&cursor);
        }
        return group;
    }
    let on = !ws.tree.is_selected(&cursor);
    ws.tree.set_selected(&cursor, on);
    true
}

/// The selection's fill. One selected row has the list's gliding highlight; in a group, each row
/// is filled, as in Electron.
pub fn mark(row: El, group: bool, active: rune::Color) -> El {
    if group {
        row.fill(active).hover(active).press(active)
    } else {
        ui::selected(row, crate::sidebar::SELECTION, active, 0.0)
    }
}

/// What a drag from row `id` carries.
pub fn drag(s: &State, id: &str) -> Option<DragPayload> {
    let ws = s.workspace.as_ref()?;
    (!s.modal()).then(|| {
        DragPayload::new(Dragged {
            root: ws.root.clone(),
            paths: s.picked(id),
        })
    })
}

fn hover(s: &mut State, id: &str, hover: &PayloadHover, tx: &mut Tx) {
    if hover.phase() == PayloadHoverPhase::Leave {
        if s.explorer.over.as_ref().is_some_and(|over| over.row == id) {
            s.explorer.over = None;
            tx.cancel_wake(EXPAND_WAKE);
        }
        return;
    }
    let Some(dragged) = hover.downcast_ref::<Dragged>() else {
        return;
    };
    let folder = if id.is_empty() {
        String::new()
    } else {
        s.drop_folder(id)
    };
    let valid = s.accepts(dragged, &folder);
    if s.explorer.over.as_ref().is_some_and(|over| over.row == id) {
        tx.live_only();
        return;
    }
    let since = tx.clock();
    // Only a closed folder under the pointer itself is waiting to open.
    let waiting = valid && folder == id && !folder.is_empty();
    if waiting {
        tx.wake_at_key(EXPAND_WAKE, since + EXPAND_AFTER);
    } else {
        tx.cancel_wake(EXPAND_WAKE);
    }
    s.explorer.over = Some(Over {
        row: id.to_owned(),
        folder,
        valid,
        since,
    });
    // Near an edge, bring the rows beyond it into reach.
    if let Some(ws) = &s.workspace
        && let Some(at) = ws.tree.visible_row(id)
    {
        for next in [at.checked_sub(1), Some(at + 1)].into_iter().flatten() {
            if let Some(next) = ws.tree.visible_id(next) {
                tx.scroll_into_view_in(crate::workspace::TREE, next.to_owned());
            }
        }
    }
}

/// Opens a closed folder the pointer has rested on.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if !tx.is_app_dragging() {
        return s.explorer.over.take().is_some();
    }
    let Some(over) = &s.explorer.over else {
        return false;
    };
    if !over.valid || over.row != over.folder || over.folder.is_empty() {
        return false;
    }
    if now < over.since + EXPAND_AFTER {
        tx.wake_at_key(EXPAND_WAKE, over.since + EXPAND_AFTER);
        return false;
    }
    let folder = over.folder.clone();
    match &mut s.workspace {
        Some(ws) if !ws.tree.is_expanded(&folder) => {
            ws.tree.set_expanded(&folder, true);
            true
        }
        _ => false,
    }
}

fn dropped(s: &mut State, id: &str, dragged: &Dragged, tx: &mut Tx) {
    s.explorer.over = None;
    tx.cancel_wake(EXPAND_WAKE);
    let folder = if id.is_empty() {
        String::new()
    } else {
        s.drop_folder(id)
    };
    if !s.accepts(dragged, &folder) {
        return;
    }
    if let Err(stopped) = s.move_into(&dragged.paths, &folder, tx) {
        s.error = Some(stopped.message);
    }
    if !folder.is_empty()
        && let Some(ws) = &mut s.workspace
    {
        ws.tree.set_expanded(&folder, true);
    }
}

/// Lets `el`, the row `id` or the tree itself for an empty id, take a drop.
fn target(el: El, id: String) -> El {
    let (hovered, landed) = (id.clone(), id);
    el.accepts_payload(|_: &State, payload| payload.is::<Dragged>())
        .on_payload_hover(move |s: &mut State, event, tx| hover(s, &hovered, event, tx))
        .on_payload_drop_as(move |s: &mut State, dragged: &Dragged, _, tx| {
            dropped(s, &landed, dragged, tx);
        })
}

fn highlight(el: El, k: &Kit) -> El {
    el.border(1.0, k.c.text_accent)
}

/// A tree row with its drag and drop behavior.
pub fn row_el(s: &State, id: &str, el: El, picked: usize, k: &Kit, theme: &Colors) -> El {
    let selected = s
        .workspace
        .as_ref()
        .is_some_and(|ws| ws.tree.is_selected(id));
    let label = if selected && picked > 1 {
        format!("{picked} items")
    } else {
        crate::moves::leaf(id).to_owned()
    };
    let (fill, ink, border) = (color(theme.surface), color(theme.ink), color(theme.border));
    let mut el = target(el, id.to_owned())
        .drag_preview(move |_: &State| {
            row()
                .px(metrics::SPACE_3)
                .py(metrics::SPACE_1)
                .radius(metrics::RADIUS_CONTROL)
                .fill(fill)
                .border(1.0, border)
                .child(text(label.clone()).font(UI).color(ink))
        })
        // Beside the pointer, so the folder under it stays readable.
        .drag_ghost_offset(14.0, 14.0)
        .on_payload_drag_start({
            let id = id.to_owned();
            move |s: &mut State, _, _| {
                // Dragging a row outside the selection picks it instead.
                if let Some(ws) = &mut s.workspace
                    && !ws.tree.is_selected(&id)
                {
                    ws.tree.select(&id);
                }
            }
        })
        .on_payload_drag_end(|s: &mut State, _, tx| {
            s.explorer.over = None;
            tx.cancel_wake(EXPAND_WAKE);
        });
    if s.drop_target() == Some(id) {
        el = highlight(el.fill(k.c.hover), k);
    }
    el
}

/// The whole tree, which takes drops into the workspace root below its rows.
pub fn background(s: &State, tree: El, k: &Kit) -> El {
    let tree = target(tree, String::new());
    if s.drop_target() == Some("") {
        highlight(tree, k)
    } else {
        tree
    }
}
