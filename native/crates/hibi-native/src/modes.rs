//! What the Vim and Helix keybindings share: offsets and lines in the buffer, text objects,
//! registers, the block cursor, the command line and prompts, file commands and the status label.
pub mod cursor;

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Component, Path};

use hibi_theme::metrics;
use rune::{El, KeyEvent, TextEdit, Tx, col};
use rune_kit::{Dialog, Kit, TextInput};

use crate::prefs::Keybindings;
use crate::session::{Origin, State};
use crate::{commands, helix, vim};

// Offsets and lines.

pub fn next(text: &str, at: usize) -> usize {
    at + text[at..].chars().next().map_or(0, char::len_utf8)
}

pub fn previous(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// The end of the grapheme at `at`. A CRLF is one grapheme.
pub fn next_grapheme(text: &str, at: usize) -> usize {
    if at >= text.len() {
        return text.len();
    }
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let end = text[at..].find('\n').map_or(text.len(), |n| n + at + 1);
    rune::text::segmenter::grapheme_indices(&text[start..end])
        .map(|(i, _)| start + i)
        .find(|&boundary| boundary > at)
        .unwrap_or(end)
}

/// The start of the grapheme before `at`.
pub fn prev_grapheme(text: &str, at: usize) -> usize {
    if at == 0 {
        return 0;
    }
    let start = text[..previous(text, at)].rfind('\n').map_or(0, |n| n + 1);
    rune::text::segmenter::grapheme_indices(&text[start..at])
        .last()
        .map_or(start, |(i, _)| start + i)
}

/// The line holding `at`, without its `\n`. A `\r` before it is part of the line.
pub fn line(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let end = text[at..].find('\n').map_or(text.len(), |n| n + at);
    start..end
}

/// The first character of a line that isn't a space.
pub fn line_start(text: &str, range: Range<usize>) -> usize {
    range.start + (text[range.clone()].len() - text[range].trim_start().len())
}

/// Where a line's text ends, before the `\r` of a CRLF.
pub fn line_tail(text: &str, range: &Range<usize>) -> usize {
    range.end
        - usize::from(
            text.as_bytes().get(range.end.saturating_sub(1)) == Some(&b'\r')
                && range.start < range.end,
        )
}

/// The offsets around `at` whose characters `class` puts together, which is how a word is
/// selected. `at` must be a character boundary.
pub fn run(text: &str, mut at: usize, class: impl Fn(&str, usize) -> u8) -> Range<usize> {
    let kind = class(text, at);
    while at > 0 && class(text, previous(text, at)) == kind {
        at = previous(text, at);
    }
    let mut end = at;
    while end < text.len() && class(text, end) == kind {
        end = next(text, end);
    }
    at..end
}

// Registers.

/// The register commands use when none is named.
pub const UNNAMED: char = '"';

#[derive(Clone, Default)]
pub struct Register {
    /// One value per selection it was filled from.
    pub values: Vec<String>,
    /// Holds whole lines, which paste on lines of their own.
    pub linewise: bool,
}

#[derive(Default)]
pub struct Registers(HashMap<char, Register>);

impl Registers {
    pub fn get(&self, name: char) -> Option<&Register> {
        self.0
            .get(&name)
            .filter(|r| r.values.iter().any(|value| !value.is_empty()))
    }

    /// Fills a register. `_` discards.
    pub fn set(&mut self, name: char, values: Vec<String>, linewise: bool) {
        if name != '_' {
            self.0.insert(name, Register { values, linewise });
        }
    }
}

// The command line and the other prompts.

/// What a prompt is asking for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Command,
    Helix(helix::Ask),
}

pub struct Prompt {
    pub ask: Ask,
    pub input: TextEdit,
}

/// State the two keybindings share across notes.
#[derive(Default)]
pub struct Shared {
    pub registers: Registers,
    pub prompt: Option<Prompt>,
    pub helix: helix::Memory,
}

impl Shared {
    pub fn command_open(&self) -> bool {
        self.prompt.is_some()
    }
}

pub fn prompt(s: &mut State, ask: Ask, prefill: &str, tx: &mut Tx) {
    let mut input = TextEdit::default();
    if !prefill.is_empty() {
        input.insert(prefill);
    }
    s.modes.prompt = Some(Prompt { ask, input });
    tx.focus_when_shown(prompt_key(s), false);
}

fn prompt_key(s: &State) -> &'static str {
    match s.ui.prefs.editor.keys {
        Keybindings::Helix => "helix-command",
        _ => "vim-command",
    }
}

fn dismiss(s: &mut State, tx: &mut Tx) {
    s.modes.prompt = None;
    s.focus_active(tx);
}

fn submit(s: &mut State, tx: &mut Tx) {
    let Some(prompt) = s.modes.prompt.take() else {
        return;
    };
    s.focus_active(tx);
    match prompt.ask {
        Ask::Command if s.ui.prefs.editor.keys == Keybindings::Helix => {
            helix::command(s, &prompt.input.text, tx)
        }
        Ask::Command => vim::command(s, &prompt.input.text, tx),
        Ask::Helix(ask) => helix::answer(s, ask, &prompt.input.text, tx),
    }
}

pub fn overlay(s: &State, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(prompt) = &s.modes.prompt else {
        return;
    };
    let helix = s.ui.prefs.editor.keys == Keybindings::Helix;
    let (title, placeholder) = match prompt.ask {
        Ask::Command if helix => ("Helix command", "Enter a command"),
        Ask::Command => ("Vim command", "Enter a command"),
        Ask::Helix(ask) => ask.words(),
    };
    let input = TextInput::new(&prompt.input)
        .label(title)
        .placeholder(placeholder)
        .width(None)
        .on_edit(|s: &mut State| &mut s.modes.prompt.as_mut().unwrap().input)
        .on_submit(submit)
        .build(kit)
        .key(prompt_key(s));
    let dialog = if helix {
        "helix-command-dialog"
    } else {
        "vim-command-dialog"
    };
    Dialog::new(dialog, title)
        .open(true)
        .width(425.0)
        .fit()
        .on_close_tx(dismiss)
        .child(col().padding(metrics::SPACE_4).child(input))
        .build(kit, overlays);
}

// Commands on files, named as both editors name them.

/// Runs `command` if it saves, opens or quits. Returns whether it was one.
pub fn file_command(s: &mut State, command: &str, tx: &mut Tx) -> bool {
    match command {
        "w" | "write" => s.save_active(tx),
        "e" | "edit" => commands::open(s, tx),
        "enew" => s.new_note(tx),
        "q" | "q!" | "quit" => close(s, tx),
        "wq" | "x" => {
            s.save_active(tx);
            if s.error.is_none()
                && s.active_note().is_some_and(|i| {
                    matches!(s.notes[i].origin, Origin::File(_)) && !s.notes[i].changed()
                })
            {
                close(s, tx);
            }
        }
        edit if edit.starts_with("e ") => open_relative(s, edit[2..].trim(), tx),
        "" => {}
        _ => return false,
    }
    true
}

pub fn open_relative(s: &mut State, path: &str, tx: &mut Tx) {
    let relative = Path::new(path);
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
        None => s.error = Some("Enter a file path relative to the current workspace.".into()),
    }
}

fn close(s: &mut State, tx: &mut Tx) {
    if s.notes.iter().any(|note| note.changed()) {
        s.confirm_quit = true;
    } else {
        tx.quit();
    }
}

// Keys and the status bar.

/// Handles a key for the chosen keybindings while a note has the keyboard.
pub fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    match s.ui.prefs.editor.keys {
        Keybindings::Standard => false,
        Keybindings::Vim => vim::key(s, event, tx),
        Keybindings::Helix => helix::key(s, event, tx),
    }
}

/// The mode's name, and the keys typed so far.
pub fn label(mode: &str, pending: &str, count: usize) -> String {
    let count = if count > 0 {
        count.to_string()
    } else {
        String::new()
    };
    if pending.is_empty() && count.is_empty() {
        mode.to_owned()
    } else {
        format!("{mode}   {pending}{count}")
    }
}

/// The status bar's mode item for note `i`, and its element key.
pub fn status(s: &State, i: usize) -> Option<(&'static str, String)> {
    if !s.ui.prefs.editor.mode_status {
        return None;
    }
    match s.ui.prefs.editor.keys {
        Keybindings::Standard => None,
        Keybindings::Vim => vim::status(s, i).map(|label| ("vim-mode", label)),
        Keybindings::Helix => helix::status(s, i).map(|label| ("helix-mode", label)),
    }
}
