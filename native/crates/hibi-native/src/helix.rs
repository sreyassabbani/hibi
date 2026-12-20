//! Helix's selection-first modal editing (<https://docs.helix-editor.com/keymap.html>). The
//! keymap is in [`engine`] and works on the buffer alone. This module feeds it keys and does
//! what it can't: prompts, the clipboard, scrolling, the app's own commands and the hints.
mod change;
mod engine;
mod hints;
mod motion;
mod object;
mod range;
#[cfg(test)]
mod tests;

use hibi_theme::{Colors, type_scale};
use rune::{Color, El, Key, KeyEvent, Mods, Tx};

use engine::{Action, Edge, Engine, K};
pub use engine::{Ask, Buffer, Memory, Mode};
pub use hints::overlay;

use crate::modes::{self, cursor};
use crate::prefs::Keybindings;
use crate::session::State;
use crate::{commands, palette, preview, sidebar};

/// The mode of note `i`.
fn mode(s: &State, i: usize) -> Mode {
    s.notes[i]
        .helix
        .mode
        .unwrap_or(if s.ui.prefs.editor.start_in_insert {
            Mode::Insert
        } else {
            Mode::Normal
        })
}

/// Whether the note in use takes keys as commands, so typing suggestions stay away.
pub fn commanding(s: &State) -> bool {
    s.ui.prefs.editor.keys == Keybindings::Helix
        && s.active_note().is_some_and(|i| mode(s, i) != Mode::Insert)
}

pub fn status(s: &State, i: usize) -> Option<String> {
    let buffer = &s.notes[i].helix;
    let name = match mode(s, i) {
        Mode::Normal => "NOR",
        Mode::Insert => "INS",
        Mode::Select => "SEL",
    };
    let mut pending = String::new();
    if let Some(register) = buffer.register {
        pending.extend(['"', register]);
    }
    pending.push_str(&buffer.pending.replace(' ', "␣"));
    let mut label = modes::label(name, &pending, buffer.count);
    let selections = s.notes[i].edit.carets().len();
    if selections > 1 {
        label.push_str(&format!("   {selections} sels"));
    }
    if let Some(register) = s.modes.helix.recording() {
        label.push_str(&format!("   recording {register}"));
    }
    if let Some(message) = &buffer.message {
        label.push_str("   ");
        label.push_str(message);
    }
    Some(label)
}

/// Draws the selection and block cursor at the text's height outside insert mode.
pub fn decorate(s: &State, i: usize, field: El, theme: &Colors) -> El {
    if s.ui.prefs.editor.keys != Keybindings::Helix || mode(s, i) == Mode::Insert {
        return field;
    }
    field
        .caret_color(Color::TRANSPARENT)
        .selection_color(Color::TRANSPARENT)
        .text_highlights(cursor::highlights(&s.notes[i].edit, theme))
}

/// The key as the keymap names it. `None` leaves it to the app and the text field.
fn name(event: &KeyEvent, tx: &Tx) -> Option<K> {
    let mods = event.mods;
    if mods.cmd || mods.logo || (mods.ctrl && event.key == Key::Tab) {
        return None;
    }
    let typed = match &event.key {
        Key::Text(text) => {
            let mut chars = text.chars();
            chars.next().filter(|_| chars.next().is_none())
        }
        Key::Command(c) => Some(*c),
        _ => None,
    };
    if mods.ctrl {
        return typed.map(|c| K::Ctrl(tx.key_base().unwrap_or(c).to_ascii_lowercase()));
    }
    if mods.alt
        && let Some(typed) = typed
    {
        // Option composes another character, so the key is named by what it types alone.
        let c = tx.key_base().map_or(typed, |base| match base {
            ';' if mods.shift => ':',
            '-' if mods.shift => '_',
            base if mods.shift => base.to_ascii_uppercase(),
            base => base,
        });
        return Some(K::Alt(c));
    }
    if mods.alt {
        return None;
    }
    Some(match event.key {
        Key::Escape => K::Esc,
        Key::Enter => K::Enter,
        Key::Tab => K::Tab,
        Key::Backspace => K::Backspace,
        Key::Delete => K::Delete,
        Key::Left => K::Left,
        Key::Right => K::Right,
        Key::Up => K::Up,
        Key::Down => K::Down,
        Key::Home => K::Home,
        Key::End => K::End,
        Key::PageUp => K::PageUp,
        Key::PageDown => K::PageDown,
        _ => K::Char(typed?),
    })
}

fn line_height() -> f32 {
    type_scale::EDITOR * preview::LEADING
}

/// Runs `f` on the keymap for note `i`, then does what it asked of the app.
fn run<R>(s: &mut State, i: usize, tx: &mut Tx, f: impl FnOnce(&mut Engine) -> R) -> R {
    let height = s.view_rect()[3];
    let prefs = s.ui.prefs.editor;
    let note = &mut s.notes[i];
    let revision = note.edit.content_revision();
    note.helix.message = None;
    let mut engine = Engine {
        edit: &mut note.edit,
        buf: &mut note.helix,
        registers: &mut s.modes.registers,
        memory: &mut s.modes.helix,
        page: if height > 0.0 {
            (height / line_height()) as usize
        } else {
            20
        },
        indent: prefs.indent.text(),
        start_in_insert: prefs.start_in_insert,
        actions: Vec::new(),
    };
    let result = f(&mut engine);
    let actions = engine.actions;
    if note.edit.content_revision() != revision {
        s.edited(i, tx);
    }
    for action in actions {
        perform(s, i, action, tx);
    }
    result
}

fn perform(s: &mut State, i: usize, action: Action, tx: &mut Tx) {
    match action {
        Action::Prompt(ask) => modes::prompt(s, modes::Ask::Helix(ask), "", tx),
        Action::CommandLine => modes::prompt(s, modes::Ask::Command, "", tx),
        Action::QuickOpen => palette::quick_open(s, tx),
        Action::SearchWorkspace => sidebar::show_search(s, tx),
        Action::Palette => palette::command_palette(s, tx),
        Action::Outline => sidebar::show(s, sidebar::View::Outline, tx),
        Action::Explorer => sidebar::show(s, sidebar::View::Workspace, tx),
        Action::Copy(text) => tx.copy(text),
        Action::Paste(place, count) => tx.read_clipboard(move |s: &mut State, content, tx| {
            let text = content.text().to_owned();
            if !text.is_empty() {
                run(s, i, tx, |engine| {
                    engine.paste_values(&[text], place, count)
                });
            }
        }),
        Action::NextTab => s.cycle(1, tx),
        Action::PreviousTab => s.cycle(-1, tx),
        Action::LastTab => s.travel(-1, tx),
        Action::Window(edge) => go_to_edge(s, i, edge, tx),
        Action::Align(edge) => align(s, i, edge, tx),
        Action::Message(message) => s.notes[i].helix.message = Some(message),
    }
}

/// `gt`, `gc` and `gb`.
fn go_to_edge(s: &State, i: usize, edge: Edge, tx: &mut Tx) {
    let [x, y, w, h] = s.view_rect();
    let inset = line_height() * 1.5;
    let y = match edge {
        Edge::Top => y + inset,
        Edge::Center => y + h / 2.0,
        Edge::Bottom => y + h - inset,
    };
    tx.text_offset_at(s.editor(), x + w / 2.0, y, move |s: &mut State, at, tx| {
        if let Some(at) = at {
            run(s, i, tx, |engine| engine.go_to_row(at));
        }
    });
}

/// Where the primary cursor is.
fn cursor_offset(s: &State, i: usize) -> usize {
    cursor::positions(&s.notes[i].edit)[0]
}

/// Scrolls so that the cursor's line sits where `place` says, given the line's box and the
/// view's. `None` stays.
fn scroll_to_cursor(
    s: &State,
    i: usize,
    tx: &mut Tx,
    place: impl Fn([f32; 4], [f32; 4]) -> Option<f32> + 'static,
) {
    let editor = s.editor();
    tx.text_line(
        editor,
        cursor_offset(s, i),
        move |s: &mut State, line, tx| {
            let Some(line) = line else { return };
            let view = s.view_rect();
            if let Some(moved) = place(line.rect, view) {
                let to = (s.scrolled_to() + moved).max(0.0);
                tx.scroll_to_instant(s.pane().scroller(), 0.0, to);
            }
        },
    );
}

fn align(s: &State, i: usize, edge: Edge, tx: &mut Tx) {
    scroll_to_cursor(s, i, tx, move |[_, top, _, height], [_, y, _, h]| {
        Some(match edge {
            Edge::Top => top - y,
            Edge::Center => top + height / 2.0 - (y + h / 2.0),
            Edge::Bottom => top + height - (y + h),
        })
    });
}

/// Keeps the cursor in view after a key moves it.
fn reveal(s: &State, i: usize, tx: &mut Tx) {
    scroll_to_cursor(s, i, tx, |[_, top, _, height], [_, y, _, h]| {
        if h <= 0.0 {
            None
        } else if top < y {
            Some(top - y)
        } else if top + height > y + h {
            Some(top + height - (y + h))
        } else {
            None
        }
    });
}

/// A note in source view with Helix keys, for captures: in normal mode, with several
/// selections in select mode, or waiting after a prefix.
pub fn scene(s: &mut State, mode: Mode, pending: &str) {
    use rune::Caret;

    s.ui.prefs.editor.keys = Keybindings::Helix;
    s.set_views(crate::panes::View::Source);
    let source = "# Field notes\n\nKeep the notes close 👋 to where you find them.\n\n\
        - one note\n- another note\n- a third note\n";
    s.add(
        "Helix.md".into(),
        crate::session::Origin::Sample,
        source.into(),
    );
    let note = &mut s.notes[0];
    note.edit.focused = true;
    note.helix.mode = Some(mode);
    note.helix.pending = pending.into();
    let mut found = source.match_indices("note").map(|(i, _)| i);
    if mode == Mode::Select {
        // The title's "notes", then each list line's "note".
        let first = found.next().unwrap();
        note.edit.set_carets(
            Caret::selection(first, first + 4),
            found.map(|at| Caret::selection(at, at + 4)),
        );
    } else {
        let at = source.find("close").unwrap();
        note.edit.set_selection(at, at + 6);
    }
}

/// Handles a key while a note has the keyboard.
pub fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.modal() || s.ui.open || !tx.focus_within(s.editor()) {
        return false;
    }
    let Some(i) = s.active_note() else {
        return false;
    };
    if s.notes[i].edit.is_composing() {
        return false;
    }
    let inserting = mode(s, i) == Mode::Insert;
    if inserting {
        if event.key == Key::Escape && event.mods == Mods::NONE {
            run(s, i, tx, |engine| engine.press(K::Esc));
            return true;
        }
        // Continuing lists and indenting act on one caret. With more, each just types.
        let edit = &mut s.notes[i].edit;
        if event.mods == Mods::NONE && edit.has_extra_carets() {
            let typed = match event.key {
                Key::Enter if edit.text.contains("\r\n") => "\r\n",
                Key::Enter => "\n",
                Key::Tab if s.ui.prefs.editor.tab_indents => s.ui.prefs.editor.indent.text(),
                _ => return false,
            };
            edit.insert(typed);
            s.edited(i, tx);
            return true;
        }
        return false;
    }
    // Pasting goes in at the cursor, not over the character under it.
    if event.is_command('v') {
        let edit = &mut s.notes[i].edit;
        let cursors = cursor::positions(edit);
        let carets = edit.carets();
        let single = carets.iter().zip(&cursors).all(|(c, &at)| {
            let (from, to) = c.range();
            to <= modes::next_grapheme(&edit.text, at) && from == at
        });
        if single {
            edit.set_carets(
                rune::Caret::caret(cursors[0]),
                cursors[1..].iter().map(|&at| rune::Caret::caret(at)),
            );
        }
        return false;
    }
    let Some(key) = name(event, tx) else {
        return false;
    };
    let before = s.notes[i].edit.caret_stamp();
    let handled = run(s, i, tx, |engine| engine.press(key));
    if s.active_note() == Some(i) && !s.notes[i].edit.caret_stamp().same_carets(&before) {
        reveal(s, i, tx);
    }
    // Option would otherwise type its character into the note.
    handled || (matches!(key, K::Alt(_)) && !s.ui.keymap.bound(event, tx))
}

/// The answer to one of the keymap's prompts.
pub fn answer(s: &mut State, ask: Ask, entered: &str, tx: &mut Tx) {
    if let Some(i) = s.active_note() {
        run(s, i, tx, |engine| engine.answer(ask, entered));
        reveal(s, i, tx);
    }
}

/// Runs a line entered at `:`.
pub fn command(s: &mut State, entered: &str, tx: &mut Tx) {
    let entered = entered.trim().trim_start_matches(':');
    let (command, argument) = entered.split_once(' ').unwrap_or((entered, ""));
    match command {
        "o" | "open" | "e" | "edit" if argument.is_empty() => commands::open(s, tx),
        "o" | "open" | "e" | "edit" => modes::open_relative(s, argument.trim(), tx),
        "n" | "new" => s.new_note(tx),
        "bn" | "buffer-next" => s.cycle(1, tx),
        "bp" | "buffer-previous" => s.cycle(-1, tx),
        "bc" | "buffer-close" => s.close_active(tx),
        "wq" | "x" | "write-quit" => {
            modes::file_command(s, "wq", tx);
        }
        _ => {
            if let Ok(line) = command.parse::<usize>()
                && let Some(i) = s.active_note()
            {
                run(s, i, tx, |engine| {
                    engine.buf.count = line;
                    engine.press(K::Char('G'))
                });
                reveal(s, i, tx);
            } else if !modes::file_command(s, entered, tx)
                && let Some(i) = s.active_note()
            {
                s.notes[i].helix.message = Some(format!("No such command: {entered}"));
            }
        }
    }
}
#[cfg(test)]
mod app_tests;
