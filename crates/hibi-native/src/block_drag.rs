//! A grip in the formatted editor's gutter. Rune owns pointer capture and the drag preview.

use hibi_theme::Colors;
use hibi_theme::metrics;
use rune::{Cursor, DragPayload, El, PointerEvent, Transition, Tx, col, el};
use rune_kit::Kit;

use crate::blocks::Move;
use crate::panes::Pane;
use crate::prefs::Keybindings;
use crate::session::{Note, State};
use crate::{color, icons, ui};

const GRIP_WIDTH: f32 = 22.0;
const GRIP_HEIGHT: f32 = 26.0;
const GUTTER: f32 = GRIP_WIDTH + crate::preview::CODE_PADDING + 6.0;

pub fn enabled(keys: Keybindings) -> bool {
    keys == Keybindings::Standard
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pane: Pane,
    index: usize,
    node: usize,
    model: u64,
    revision: u64,
}

impl Block {
    fn new(pane: Pane, index: usize, node: usize, note: &Note) -> Self {
        Self {
            pane,
            index,
            node,
            model: note.edit.model_id(),
            revision: note.edit.content_revision(),
        }
    }

    fn valid(self, s: &State) -> bool {
        enabled(s.editing_keys())
            && s.formatted_pane(self.pane, self.index)
            && s.notes[self.index].edit.model_id() == self.model
            && s.notes[self.index].edit.content_revision() == self.revision
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Handle {
    block: Block,
    top: f32,
}

#[derive(Clone, Copy, PartialEq)]
struct Drop {
    block: Block,
    target: usize,
    after: bool,
    y: f32,
}

/// The block whose grip was clicked, and where it is in the gutter's column.
#[derive(Clone, Copy, PartialEq)]
struct Selected {
    handle: Handle,
    y: f32,
    height: f32,
}

#[derive(Default)]
pub struct Ui {
    hover: Option<Handle>,
    selected: Option<Selected>,
    drop: Option<Drop>,
}

impl Ui {
    /// Lets go of the selected block. Returns whether there was one.
    pub fn deselect(&mut self) -> bool {
        self.selected.take().is_some()
    }
}

pub fn gutter(s: &State, pane: Pane, index: usize, field: El, theme: &Colors, kit: &Kit) -> El {
    let padding = s.ui.prefs.editor.padding as f32;
    if !enabled(s.editing_keys()) || !s.formatted_pane(pane, index) {
        return col().w_full().px(padding).child(field);
    }
    let padding = padding.max(GUTTER);
    let here = |handle: &Handle| handle.block.pane == pane && handle.block.valid(s);
    let selected = s.block_drag.selected.filter(|sel| here(&sel.handle));
    let mut root = col()
        .w_full()
        .px(padding)
        .children(selected.map(|sel| {
            let outset = crate::preview::CODE_PADDING;
            el().key("block-selected")
                .pin(
                    Some(padding - outset),
                    Some(sel.y),
                    Some(padding - outset),
                    None,
                )
                .h(sel.height)
                .radius(metrics::RADIUS_CONTROL)
                .fill(color(theme.ink).alpha(0.08))
                .transition(Transition::opacity())
                .a11y_hidden()
        }))
        .child(field)
        .on_pointer_move_local(move |s: &mut State, point, tx| {
            let on_grip = s.block_drag.hover.is_some_and(|handle| {
                handle.block.pane == pane
                    && handle.block.valid(s)
                    && (padding - GUTTER..padding - GUTTER + GRIP_WIDTH).contains(&point.x)
                    && (handle.top..handle.top + GRIP_HEIGHT).contains(&point.y)
            });
            if s.modal() || point.pressing || s.block_drag.drop.is_some() || on_grip {
                tx.live_only();
                return;
            }
            track(pane, index, padding, point, tx);
        })
        .on_hover_change(move |s: &mut State, inside, tx| {
            if !inside && s.block_drag.hover.is_some_and(|h| h.block.pane == pane) {
                s.block_drag.hover = None;
            } else {
                tx.live_only();
            }
        })
        .accepts_payload(move |s: &State, payload| {
            !s.modal()
                && payload.downcast_ref::<Block>().is_some_and(|block| {
                    block.pane == pane && block.index == index && block.valid(s)
                })
        })
        .on_payload_hover(move |s: &mut State, hover, tx| {
            if let (Some(&block), Some(point)) = (hover.downcast_ref::<Block>(), hover.point()) {
                track_drop(block, padding, point, false, tx);
            } else {
                set_drop(s, None, tx);
            }
        })
        .on_payload_drop_as::<State, Block>(move |_, &block, point, tx| {
            track_drop(block, padding, point, true, tx);
        });

    if let Some(drop) = s
        .block_drag
        .drop
        .filter(|d| d.block.pane == pane && d.block.valid(s))
    {
        root = root.child(
            el().key("block-drop")
                .pin(Some(padding), Some(drop.y), Some(padding), None)
                .h(1.0)
                .fill(color(theme.accent))
                .animate_layout()
                .frame_motion(ui::glide())
                .transition(Transition::opacity())
                .a11y_hidden(),
        );
    }
    let hover = s.block_drag.hover.filter(here);
    let held = selected
        .map(|sel| sel.handle)
        .filter(|held| hover.is_none_or(|hover| hover.block != held.block));
    if !s.modal() {
        root = root
            .children(held.map(|handle| grip(s, "block-grip-selected", handle, padding, kit)))
            .children(hover.map(|handle| grip(s, "block-grip", handle, padding, kit)));
    }
    root
}

fn grip(s: &State, key: &'static str, handle: Handle, padding: f32, kit: &Kit) -> El {
    let block = handle.block;
    let on = s
        .block_drag
        .selected
        .is_some_and(|sel| sel.handle.block == block);
    ui::tool(key, "Select or drag block", &icons::GRIP_VERTICAL, on, kit)
        .size(GRIP_WIDTH, GRIP_HEIGHT)
        .absolute(padding - GUTTER, handle.top)
        .transition(Transition::opacity())
        .cursor(Cursor::Grab)
        .on_drag_payload(move |s: &State| {
            (block.valid(s) && !s.modal()).then(|| DragPayload::new(block))
        })
        .drag_preview_label(drag_label(&s.notes[block.index], block))
        .on_payload_drag_end(|s: &mut State, _, _| {
            s.block_drag = Ui::default();
        })
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if block.valid(s) {
                select(s, handle, tx);
            }
        })
}

/// Marks the block as selected, over everything it draws.
fn select(s: &State, handle: Handle, tx: &mut Tx) {
    let block = handle.block;
    let text = &s.notes[block.index].edit.text;
    let range = s.notes[block.index].blocks().range(block.node);
    let end = range.start + text[range.clone()].trim_end().len();
    let next = text[end..].find('\n').map(|i| end + i + 1);
    let key = block.pane.editor();
    tx.text_line(key, range.start, move |_: &mut State, first, tx| {
        let Some(first) = first else { return };
        // A table or formula draws below its line, so a block ends where the next line starts.
        tx.text_line(key, next.unwrap_or(end), move |s: &mut State, last, tx| {
            let last = last.unwrap_or(first).rect;
            let bottom = last[1] + if next.is_some() { 0.0 } else { last[3] };
            let selected = Selected {
                handle,
                y: handle.top + (GRIP_HEIGHT - first.rect[3]) / 2.0,
                height: (bottom - first.rect[1]).max(first.rect[3]),
            };
            if s.block_drag.selected == Some(selected) {
                tx.live_only();
            } else {
                tx.animated();
            }
            s.block_drag.selected = Some(selected);
        });
    });
}

fn drag_label(note: &Note, block: Block) -> String {
    let range = note.blocks().range(block.node);
    let first_line = note.edit.text[range]
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Block");
    let mut chars = first_line.chars();
    let mut label: String = chars.by_ref().take(56).collect();
    if chars.next().is_some() {
        label.push('…');
    }
    label
}

fn track(pane: Pane, index: usize, padding: f32, point: PointerEvent, tx: &mut Tx) {
    let x = point.window_x + (padding + 1.0 - point.x).max(0.0);
    tx.text_offset_at(
        pane.editor(),
        x,
        point.window_y,
        move |s: &mut State, offset, tx| {
            let note = &s.notes[index];
            let blocks = note.blocks();
            let Some(node) = offset
                .and_then(|at| blocks.target(at))
                .filter(|&n| blocks.movable(n))
            else {
                if s.block_drag.hover.take().is_none() {
                    tx.live_only();
                }
                return;
            };
            let block = Block::new(pane, index, node, note);
            tx.text_line(
                pane.editor(),
                blocks.range(node).start,
                move |s: &mut State, line, tx| {
                    let handle = line.map(|line| Handle {
                        block,
                        top: line.rect[1] + (line.rect[3] - GRIP_HEIGHT) / 2.0
                            - (point.window_y - point.y),
                    });
                    if s.block_drag.hover == handle {
                        tx.live_only();
                    } else if s.block_drag.hover.is_none() || handle.is_none() {
                        tx.animated();
                    }
                    s.block_drag.hover = handle;
                },
            );
        },
    );
}

fn track_drop(block: Block, padding: f32, point: PointerEvent, commit: bool, tx: &mut Tx) {
    let key = block.pane.editor();
    let x = point.window_x.max(point.window_x - point.x + padding);
    tx.text_offset_at(key, x, point.window_y, move |s: &mut State, offset, tx| {
        let target = if block.valid(s) {
            offset.and_then(|at| s.notes[block.index].blocks().drop_sibling(block.node, at))
        } else {
            None
        };
        let Some(target) = target.filter(|&n| n != block.node) else {
            set_drop(s, None, tx);
            return;
        };
        let range = s.notes[block.index].blocks().range(target);
        tx.text_line(key, range.start, move |s: &mut State, first, tx| {
            let Some(first) = first else {
                set_drop(s, None, tx);
                return;
            };
            let last = s.notes[block.index]
                .edit
                .text
                .floor_char_boundary(range.end.saturating_sub(1));
            tx.text_line(key, last, move |s: &mut State, last, tx| {
                let blocks = s.notes[block.index].blocks();
                let top = first.rect[1];
                let last = last.unwrap_or(first).rect;
                let bottom = last[1] + last[3];
                let after = blocks.only_after(target) || point.window_y > (top + bottom) / 2.0;
                let y = if after { bottom } else { top };
                let y = y - (point.window_y - point.y);
                let drop = blocks.landing(block.node, target, after).map(|_| Drop {
                    block,
                    target,
                    after,
                    y,
                });
                if commit {
                    if let Some(drop) = drop {
                        move_beside(s, block, drop.target, drop.after, tx);
                    }
                } else {
                    set_drop(s, drop, tx);
                }
            });
        });
    });
}

fn set_drop(s: &mut State, drop: Option<Drop>, tx: &mut Tx) {
    if s.block_drag.drop == drop {
        tx.live_only();
    } else {
        tx.animated();
    }
    s.block_drag.drop = drop;
}

fn move_beside(s: &mut State, block: Block, target: usize, after: bool, tx: &mut Tx) {
    if !block.valid(s) || s.modal() {
        return;
    }
    let note = &s.notes[block.index];
    let edit = &note.edit;
    if let Some(moved) = note.blocks().move_beside(
        block.node,
        target,
        after,
        (edit.anchor, edit.focus),
        |text| s.parser.parse(text).ok(),
    ) {
        apply(s, block.pane, block.index, moved, tx);
    }
}

fn apply(s: &mut State, pane: Pane, index: usize, moved: Move, tx: &mut Tx) {
    let note = &mut s.notes[index];
    if note.edit.preedit().is_some() {
        return;
    }
    note.edit.undo_group(|edit| {
        edit.set_selection(0, edit.text.len());
        edit.insert(&moved.text);
        edit.set_selection(moved.anchor, moved.focus);
    });
    s.edited(index, tx);
    s.block_drag = Ui::default();
    s.activate(pane, tx);
    tx.focus(pane.editor(), false);
}
