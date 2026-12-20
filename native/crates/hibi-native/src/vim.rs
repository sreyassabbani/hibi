//! Source-view Vim commands over the same text buffer and undo stack used by Hibi.
mod substitute;

use std::ops::Range;
use std::path::{Component, Path};

use hibi_theme::metrics;
use rune::{El, Key, KeyEvent, Mods, TextEdit, Tx, col};
use rune_kit::{Dialog, Kit, TextInput};

use crate::{State, commands, editing, editor_find};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Insert,
    Visual {
        origin: usize,
        cursor: usize,
        whole_line: bool,
    },
}

#[derive(Default)]
pub struct Buffer {
    mode: Option<Mode>,
    pending: String,
    count: usize,
    operator_count: usize,
}

#[derive(Default)]
pub struct Vim {
    register: String,
    linewise: bool,
    command: Option<TextEdit>,
}

impl Vim {
    pub fn command_open(&self) -> bool {
        self.command.is_some()
    }
}

impl Buffer {
    fn mode(&self, start_in_insert: bool) -> Mode {
        self.mode.unwrap_or(if start_in_insert {
            Mode::Insert
        } else {
            Mode::Normal
        })
    }

    fn reset(&mut self) {
        self.pending.clear();
        self.count = 0;
        self.operator_count = 0;
    }
}

pub fn status(s: &State, i: usize) -> Option<String> {
    let prefs = s.ui.prefs.editor;
    if !prefs.vim || !prefs.vim_status || !s.in_source(i) {
        return None;
    }
    let vim = &s.notes[i].vim;
    let mode = match vim.mode(prefs.vim_insert) {
        Mode::Normal => "NORMAL",
        Mode::Insert => "INSERT",
        Mode::Visual {
            whole_line: false, ..
        } => "VISUAL",
        Mode::Visual {
            whole_line: true, ..
        } => "VISUAL LINE",
    };
    let count = (vim.count > 0)
        .then(|| vim.count.to_string())
        .unwrap_or_default();
    Some(if vim.pending.is_empty() && count.is_empty() {
        mode.to_owned()
    } else {
        format!("{mode}   {}{count}", vim.pending)
    })
}

fn next(text: &str, at: usize) -> usize {
    at + text[at..].chars().next().map_or(0, char::len_utf8)
}

fn previous(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn line(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let end = text[at..].find('\n').map_or(text.len(), |n| n + at);
    start..end
}

fn line_start(text: &str, range: Range<usize>) -> usize {
    range.start + (text[range.clone()].len() - text[range].trim_start().len())
}

fn line_tail(text: &str, range: &Range<usize>) -> usize {
    range.end
        - usize::from(
            text.as_bytes().get(range.end.saturating_sub(1)) == Some(&b'\r')
                && range.start < range.end,
        )
}

fn contents(text: &str, at: usize) -> u8 {
    match text[at..].chars().next() {
        None => 0,
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    }
}

fn word(text: &str, mut at: usize, motion: char) -> usize {
    let start = contents(text, at);
    match motion {
        'b' => {
            at = previous(text, at);
            while at > 0 && contents(text, at) == 0 {
                at = previous(text, at);
            }
            let kind = contents(text, at);
            while at > 0 && contents(text, previous(text, at)) == kind {
                at = previous(text, at);
            }
        }
        'e' => {
            at = next(text, at);
            while at < text.len() && contents(text, at) == 0 {
                at = next(text, at);
            }
            let kind = contents(text, at);
            while next(text, at) < text.len() && contents(text, next(text, at)) == kind {
                at = next(text, at);
            }
        }
        _ => {
            while at < text.len() && contents(text, at) == start && start != 0 {
                at = next(text, at);
            }
            while at < text.len() && contents(text, at) == 0 {
                at = next(text, at);
            }
        }
    }
    at
}

fn inner_word(text: &str, mut at: usize) -> Range<usize> {
    let kind = contents(text, at);
    while at > 0 && contents(text, previous(text, at)) == kind {
        at = previous(text, at);
    }
    let mut end = at;
    while end < text.len() && contents(text, end) == kind {
        end = next(text, end);
    }
    at..end
}

fn motion(text: &str, at: usize, command: char, count: usize) -> Option<usize> {
    let row = line(text, at);
    Some(match command {
        '0' => row.start,
        '^' => line_start(text, row),
        '$' => line_tail(text, &row),
        'G' => text
            .match_indices('\n')
            .map(|(n, _)| n + 1)
            .last()
            .unwrap_or(0),
        'g' => text
            .match_indices('\n')
            .map(|(n, _)| n + 1)
            .nth(count.saturating_sub(2))
            .filter(|_| count > 1)
            .unwrap_or(0),
        'h' => text[row.start..at]
            .char_indices()
            .rev()
            .nth(count - 1)
            .map_or(row.start, |(n, _)| row.start + n),
        'l' => text[at..line_tail(text, &row).max(at)]
            .char_indices()
            .nth(count)
            .map_or(line_tail(text, &row), |(n, _)| at + n),
        'w' | 'b' | 'e' => (0..count).fold(at, |cursor, _| word(text, cursor, command)),
        'j' | 'k' => {
            let col = text[row.start..at].chars().count();
            let mut target = row;
            for _ in 0..count {
                let probe = if command == 'j' {
                    next(text, target.end)
                } else {
                    previous(text, target.start)
                };
                target = line(text, probe);
            }
            text[target.clone()]
                .char_indices()
                .nth(col)
                .map_or(line_tail(text, &target), |(n, _)| target.start + n)
        }
        _ => return None,
    })
}

fn through_line(text: &str, range: Range<usize>) -> Range<usize> {
    line(text, range.start).start..next(text, line(text, range.end).end)
}

fn select(edit: &mut TextEdit, mode: Mode, at: usize) -> Mode {
    match mode {
        Mode::Visual {
            origin, whole_line, ..
        } => {
            let origin = edit.text.floor_char_boundary(origin.min(edit.text.len()));
            let range = if whole_line {
                through_line(&edit.text, origin.min(at)..origin.max(at))
            } else {
                origin.min(at)..next(&edit.text, origin.max(at))
            };
            if at < origin {
                edit.set_selection(range.end, range.start);
            } else {
                edit.set_selection(range.start, range.end);
            }
            Mode::Visual {
                origin,
                cursor: at,
                whole_line,
            }
        }
        _ => {
            edit.set_caret(at);
            mode
        }
    }
}

fn apply_operator(
    vim: &mut Vim,
    edit: &mut TextEdit,
    op: char,
    range: Range<usize>,
    linewise: bool,
) -> bool {
    if range.is_empty() {
        return false;
    }
    vim.register = edit.text[range.clone()].to_owned();
    vim.linewise = linewise;
    if op == 'y' {
        edit.set_caret(range.start);
        return false;
    }
    let replacement = if linewise && op == 'c' && range.end < edit.text.len() {
        "\n"
    } else {
        ""
    };
    let start = range.start;
    editing::replace(edit, range, replacement);
    edit.set_caret(start);
    true
}

pub fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let prefs = s.ui.prefs.editor;
    if !prefs.vim || s.modal() || s.ui.open || !tx.focus_within(s.editor()) {
        return false;
    }
    let Some(i) = s.active_note().filter(|&i| s.in_source(i)) else {
        return false;
    };
    let note = &mut s.notes[i];
    let mode = note.vim.mode(prefs.vim_insert);
    let edit = &mut note.edit;
    if event.key == Key::Escape && !edit.is_composing() {
        if mode == Mode::Insert && edit.anchor == edit.focus {
            edit.set_caret(
                previous(&edit.text, edit.focus).max(line(&edit.text, edit.focus).start),
            );
        } else {
            edit.set_caret(edit.anchor.min(edit.focus));
        }
        note.vim.mode = Some(Mode::Normal);
        note.vim.reset();
        return true;
    }
    if mode == Mode::Insert || edit.is_composing() || event.mods.cmd || event.mods.alt {
        return false;
    }
    if event.mods == Mods::CTRL {
        if event.key == Key::Command('r') {
            let changed = edit.history_len().1 > 0;
            edit.redo();
            if changed {
                s.edited(i, tx);
            }
            return true;
        }
        return false;
    }
    if event.mods.ctrl {
        return false;
    }
    let command = match &event.key {
        Key::Text(ch) if ch.chars().count() == 1 => ch.chars().next().unwrap(),
        Key::Command(ch) => *ch,
        Key::Left => 'h',
        Key::Down => 'j',
        Key::Up => 'k',
        Key::Right => 'l',
        Key::Home => '0',
        Key::End => '$',
        Key::Backspace => 'h',
        _ => return true,
    };
    if command.is_ascii_digit() && (command != '0' || note.vim.count > 0) {
        note.vim.count = (note.vim.count * 10 + command.to_digit(10).unwrap() as usize).min(9999);
        return true;
    }

    let held = note.vim.count.max(1);
    let count = held
        .saturating_mul(note.vim.operator_count.max(1))
        .min(9999);
    let pending = std::mem::take(&mut note.vim.pending);
    note.vim.reset();
    let at = match mode {
        Mode::Visual { cursor, .. } => edit.text.floor_char_boundary(cursor.min(edit.text.len())),
        _ => edit.focus,
    };
    let mut changed = false;
    if let Some(op @ ('c' | 'd' | 'y')) = pending.chars().next() {
        let linewise = command == op && pending.len() == 1;
        let range = if linewise {
            let end = motion(&edit.text, at, 'j', count.saturating_sub(1)).unwrap();
            Some(through_line(&edit.text, at..end))
        } else if pending.len() > 1 {
            (command == 'w').then(|| inner_word(&edit.text, at))
        } else if command == 'i' {
            note.vim.pending = format!("{op}i");
            note.vim.operator_count = count;
            return true;
        } else {
            motion(&edit.text, at, command, count).map(|end| {
                let far = at.max(end);
                let far = if command == 'e' {
                    next(&edit.text, far)
                } else {
                    far
                };
                at.min(end)..far
            })
        };
        if let Some(range) = range {
            changed = apply_operator(&mut s.vim, edit, op, range, linewise);
            note.vim.mode = Some(if op == 'c' {
                Mode::Insert
            } else {
                Mode::Normal
            });
        }
    } else if pending == "g" && command == 'g' {
        let to = motion(&edit.text, at, 'g', count).unwrap();
        note.vim.mode = Some(select(edit, mode, to));
    } else if command != 'g'
        && let Some(next) = motion(&edit.text, at, command, count)
    {
        note.vim.mode = Some(select(edit, mode, next));
    } else if let Mode::Visual { whole_line, .. } = mode
        && matches!(command, 'c' | 'd' | 'x' | 'y')
    {
        let range = edit.anchor.min(edit.focus)..edit.anchor.max(edit.focus);
        changed = apply_operator(&mut s.vim, edit, command, range, whole_line);
        note.vim.mode = Some(if command == 'c' {
            Mode::Insert
        } else {
            Mode::Normal
        });
    } else {
        let row = line(&edit.text, at);
        match command {
            'c' | 'd' | 'y' | 'g' => {
                note.vim.pending.push(command);
                note.vim.operator_count = held;
            }
            'i' | 'I' | 'a' | 'A' | 'o' | 'O' => {
                note.vim.mode = Some(Mode::Insert);
                let to = match command {
                    'I' => line_start(&edit.text, row),
                    'a' => next(&edit.text, at).min(line_tail(&edit.text, &row)),
                    'A' => line_tail(&edit.text, &row),
                    'o' | 'O' => {
                        let insert = if command == 'o' {
                            line_tail(&edit.text, &row)
                        } else {
                            row.start
                        };
                        let eol = if edit.text.contains("\r\n") {
                            "\r\n"
                        } else {
                            "\n"
                        };
                        editing::replace(edit, insert..insert, eol);
                        changed = true;
                        if command == 'o' {
                            insert + eol.len()
                        } else {
                            insert
                        }
                    }
                    _ => at,
                };
                edit.set_caret(to);
            }
            'v' | 'V' => {
                let whole_line = command == 'V';
                let mode = if matches!(mode, Mode::Visual { whole_line: old, .. } if old == whole_line)
                {
                    Mode::Normal
                } else {
                    Mode::Visual {
                        origin: at,
                        cursor: at,
                        whole_line,
                    }
                };
                note.vim.mode = Some(select(edit, mode, at));
            }
            'x' => {
                let end = motion(&edit.text, at, 'l', count).unwrap();
                changed = apply_operator(&mut s.vim, edit, 'd', at..end.max(at), false);
            }
            'u' => {
                changed = edit.history_len().0 > 0;
                for _ in 0..count {
                    edit.undo();
                }
            }
            'p' | 'P' if !s.vim.register.is_empty() => {
                let mut contents = s
                    .vim
                    .register
                    .repeat(count.min(1024 * 1024 / s.vim.register.len()).max(1));
                let to = if s.vim.linewise {
                    if command == 'P' {
                        row.start
                    } else if row.end < edit.text.len() {
                        next(&edit.text, row.end)
                    } else {
                        contents.insert(0, '\n');
                        row.end
                    }
                } else if command == 'P' {
                    at
                } else {
                    next(&edit.text, at).min(line_tail(&edit.text, &row))
                };
                if s.vim.linewise && to < edit.text.len() && !contents.ends_with('\n') {
                    contents.push('\n');
                }
                editing::replace(edit, to..to, &contents);
                changed = true;
            }
            '/' | '?' => editor_find::open(s, tx),
            ':' => {
                let mut input = TextEdit::default();
                if matches!(mode, Mode::Visual { .. }) {
                    input.insert("'<,'>");
                }
                s.vim.command = Some(input);
                tx.focus_when_shown("vim-command", false);
            }
            _ => {}
        }
    }
    if changed {
        s.edited(i, tx);
    }
    true
}

fn dismiss(s: &mut State, tx: &mut Tx) {
    s.vim.command = None;
    s.focus_active(tx);
}

fn submit(s: &mut State, tx: &mut Tx) {
    let Some(command) = s.vim.command.take() else {
        return;
    };
    s.focus_active(tx);
    let command = command.text.trim().trim_start_matches(':');
    match command {
        "w" | "write" => s.save_active(tx),
        "e" | "edit" => commands::open(s, tx),
        "enew" => s.new_note(tx),
        "q" | "q!" | "quit" => close(s, tx),
        "wq" | "x" => {
            s.save_active(tx);
            if s.error.is_none()
                && s.active_note().is_some_and(|i| {
                    matches!(s.notes[i].origin, crate::session::Origin::File(_))
                        && !s.notes[i].changed()
                })
            {
                close(s, tx);
            }
        }
        edit if edit.starts_with("e ") => {
            let relative = Path::new(edit[2..].trim());
            let file = s
                .workspace
                .as_ref()
                .filter(|_| {
                    !relative.as_os_str().is_empty()
                        && relative
                            .components()
                            .all(|part| matches!(part, Component::Normal(_)))
                })
                .and_then(|ws| {
                    ws.root
                        .join(relative)
                        .canonicalize()
                        .ok()
                        .filter(|path| path.starts_with(&ws.root))
                });
            match file {
                Some(path) => match s.open_file(&path) {
                    Ok(()) => s.focus_active(tx),
                    Err(err) => s.error = Some(format!("Couldn’t open the note. {err}")),
                },
                None => {
                    s.error = Some("Enter a file path relative to the current workspace.".into())
                }
            }
        }
        "" => {}
        ex if substitute::recognizes(ex) => {
            if let Some(i) = s.active_note().filter(|&i| s.in_source(i)) {
                let note = &mut s.notes[i];
                let visual = matches!(note.vim.mode(false), Mode::Visual { .. });
                let revision = note.edit.content_revision();
                match substitute::apply(&mut note.edit, ex, visual) {
                    Ok(()) => {
                        note.vim.mode = Some(Mode::Normal);
                        if note.edit.content_revision() != revision {
                            s.edited(i, tx);
                        }
                    }
                    Err(err) => s.error = Some(err),
                }
            }
        }
        _ => s.error = Some(format!("Unknown Vim command: {command}")),
    }
}

fn close(s: &mut State, tx: &mut Tx) {
    if s.notes.iter().any(|note| note.changed()) {
        s.confirm_quit = true;
    } else {
        tx.quit();
    }
}

pub fn overlay(s: &State, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(command) = &s.vim.command else {
        return;
    };
    let input = TextInput::new(command)
        .label("Vim command")
        .placeholder("Enter a command")
        .width(None)
        .on_edit(|s: &mut State| s.vim.command.as_mut().unwrap())
        .on_submit(submit)
        .build(kit)
        .key("vim-command");
    Dialog::new("vim-command-dialog", "Vim command")
        .open(true)
        .width(425.0)
        .fit()
        .on_close_tx(dismiss)
        .child(col().padding(metrics::SPACE_4).child(input))
        .build(kit, overlays);
}
