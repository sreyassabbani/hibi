//! The keymap: what each key does in normal and select mode (`helix-term/src/keymap/default.rs`
//! and the commands it names). It works on the note's buffer alone, and asks its caller for
//! anything that belongs to the app.
use std::collections::HashMap;

use rune::TextEdit;

use super::change::{self, Change};
use super::motion::{self, Word, line_end, line_of, line_offset};
use super::object;
use super::range::{Range, Selection};
use crate::editing;
use crate::modes::{
    Registers, UNNAMED, line, line_start, line_tail, next_grapheme, prev_grapheme,
};

mod edits;
mod insert;
mod select;

pub use insert::Session;

/// A key press, as the keymap names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum K {
    Char(char),
    Ctrl(char),
    Alt(char),
    Esc,
    Enter,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Select,
}

/// A prompt whose answer comes back to [`Engine::answer`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask {
    Search { back: bool },
    Select,
    Split,
    Keep,
    Remove,
}

impl Ask {
    /// The prompt's title and placeholder.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Search { back: false } => ("Search", "Regular expression"),
            Self::Search { back: true } => ("Search backward", "Regular expression"),
            Self::Select => ("Select", "Select every match of"),
            Self::Split => ("Split", "Split on"),
            Self::Keep => ("Keep", "Keep selections matching"),
            Self::Remove => ("Remove", "Remove selections matching"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    After,
    Before,
    Replace,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Top,
    Center,
    Bottom,
}

/// Something only the app can do.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    Prompt(Ask),
    CommandLine,
    QuickOpen,
    SearchWorkspace,
    Palette,
    Outline,
    Explorer,
    Copy(String),
    Paste(Place, usize),
    NextTab,
    PreviousTab,
    LastTab,
    /// `gt`, `gc`, `gb`: go to the line at that edge of the view.
    Window(Edge),
    /// `zt`, `zz`, `zb`: scroll the cursor's line to that edge.
    Align(Edge),
    Message(String),
}

/// One note's keymap state.
#[derive(Default)]
pub struct Buffer {
    pub mode: Option<Mode>,
    /// The keys of a command that is waiting for more.
    pub pending: String,
    pub count: usize,
    pub register: Option<char>,
    session: Option<Session>,
    /// The columns `j` and `k` are heading for.
    goal: Vec<usize>,
    /// Selections `x` made that hold the unterminated last line, which copies as a whole line.
    tail: Vec<Range>,
    /// The last `f` or `t`, for `Alt-.`.
    found: Option<(char, char, usize)>,
    /// What the status bar says about the last key.
    pub message: Option<String>,
}

/// What a macro replays.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Step {
    Key(K),
    Insert(String),
    Answer(Ask, String),
}

/// What `.` repeats: the key that entered insert mode, and what was typed there.
struct Repeat {
    count: usize,
    key: K,
    text: String,
}

/// What Helix remembers across notes.
#[derive(Default)]
pub struct Memory {
    recording: Option<(char, Vec<Step>)>,
    macros: HashMap<char, Vec<Step>>,
    repeat: Option<Repeat>,
    /// The macros being replayed, and `.`. Nothing is recorded meanwhile.
    replaying: Vec<char>,
}

impl Memory {
    /// The register a macro is being recorded to.
    pub fn recording(&self) -> Option<char> {
        self.recording.as_ref().map(|(name, _)| *name)
    }
}

pub struct Engine<'a> {
    pub edit: &'a mut TextEdit,
    pub buf: &'a mut Buffer,
    pub registers: &'a mut Registers,
    pub memory: &'a mut Memory,
    /// Lines that fit in the view, for paging.
    pub page: usize,
    /// What `>` inserts in a note with no indented lines yet.
    pub indent: &'static str,
    pub start_in_insert: bool,
    pub actions: Vec<Action>,
}

impl Engine<'_> {
    pub fn mode(&self) -> Mode {
        self.buf.mode.unwrap_or(if self.start_in_insert {
            Mode::Insert
        } else {
            Mode::Normal
        })
    }

    fn extending(&self) -> bool {
        self.mode() == Mode::Select
    }

    fn selection(&self) -> Selection {
        Selection::read(self.edit)
    }

    fn set(&mut self, selection: Selection) {
        selection.write(self.edit);
    }

    fn map(&mut self, f: impl FnMut(Range) -> Range) {
        let selection = self.selection().map(&self.edit.text, f);
        self.set(selection);
    }

    /// Puts each cursor where `to` says, extending the selection in select mode.
    fn go(&mut self, to: impl Fn(&str, Range) -> Option<usize>) {
        let extend = self.extending();
        let selection = self.selection();
        let text = &self.edit.text;
        let selection = selection.map(text, |r| {
            to(text, r).map_or(r, |at| r.put_cursor(text, at, extend))
        });
        self.set(selection);
    }

    fn eol(&self) -> &'static str {
        if self.edit.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    fn exit_select(&mut self) {
        if self.mode() == Mode::Select {
            self.buf.mode = Some(Mode::Normal);
        }
    }

    /// Handles a key. A key it returns false for is the text field's or the app's.
    pub fn press(&mut self, key: K) -> bool {
        if self.mode() == Mode::Insert {
            if key != K::Esc {
                return false;
            }
            self.leave_insert();
            return true;
        }
        // Chords without a command here belong to the app.
        match key {
            K::Ctrl(c) if !matches!(c, 'a' | 'b' | 'd' | 'f' | 'u' | 'x') => return false,
            K::Alt(c) if !";:,.-_`*CsKdc".contains(c) => return false,
            _ => {}
        }
        let stops = self.buf.pending.is_empty() && key == K::Char('Q');
        if !stops
            && self.memory.replaying.is_empty()
            && let Some((_, steps)) = &mut self.memory.recording
        {
            steps.push(Step::Key(key));
        }
        let goal = std::mem::take(&mut self.buf.goal);
        if key == K::Esc {
            if self.buf.pending.is_empty() && self.buf.count == 0 {
                self.exit_select();
            }
            self.reset();
        } else if self.buf.pending.is_empty() {
            self.command(key, goal);
        } else {
            self.follow(key);
        }
        true
    }

    fn reset(&mut self) {
        self.buf.pending.clear();
        self.buf.count = 0;
        self.buf.register = None;
    }

    fn wait(&mut self, key: char) {
        self.buf.pending.push(key);
    }

    /// The count typed, and whether one was.
    fn take_count(&mut self) -> (usize, bool) {
        let count = std::mem::take(&mut self.buf.count);
        (count.max(1), count > 0)
    }

    fn command(&mut self, key: K, goal: Vec<usize>) {
        if let K::Char(digit @ '0'..='9') = key
            && (digit != '0' || self.buf.count > 0)
        {
            let digit = digit.to_digit(10).unwrap() as usize;
            self.buf.count = (self.buf.count * 10 + digit).min(100_000);
            return;
        }
        let prefix = match key {
            K::Char(c @ ('g' | 'm' | 'z' | 'r' | 'f' | 'F' | 't' | 'T' | ' ' | '"' | '[' | ']')) => {
                Some(c)
            }
            _ => None,
        };
        if let Some(prefix) = prefix {
            self.wait(prefix);
            return;
        }
        let register = self.buf.register.take();
        let (count, counted) = self.take_count();
        match key {
            K::Char('h') | K::Left => self.go(|text, r| {
                Some((0..count).fold(r.cursor(text), |at, _| prev_grapheme(text, at)))
            }),
            K::Char('l') | K::Right => self.go(|text, r| {
                Some((0..count).fold(r.cursor(text), |at, _| next_grapheme(text, at)))
            }),
            K::Char('j') | K::Down => self.vertical(count as isize, goal),
            K::Char('k') | K::Up => self.vertical(-(count as isize), goal),
            K::Ctrl('d') => self.vertical((self.page / 2).max(1) as isize, goal),
            K::Ctrl('u') => self.vertical(-((self.page / 2).max(1) as isize), goal),
            K::Ctrl('f') | K::PageDown => self.vertical((self.page * count) as isize, goal),
            K::Ctrl('b') | K::PageUp => self.vertical(-((self.page * count) as isize), goal),
            K::Home => self.go(|text, r| Some(line(text, r.cursor(text)).start)),
            K::End => self.go(|text, r| Some(motion::last_of_line(text, r.cursor(text)))),
            K::Char('w') => self.word(Word::NextStart, false, count),
            K::Char('b') => self.word(Word::PrevStart, false, count),
            K::Char('e') => self.word(Word::NextEnd, false, count),
            K::Char('W') => self.word(Word::NextStart, true, count),
            K::Char('B') => self.word(Word::PrevStart, true, count),
            K::Char('E') => self.word(Word::NextEnd, true, count),
            K::Alt('.') => {
                if let Some((kind, target, count)) = self.buf.found {
                    self.find(kind, target, count);
                }
            }
            K::Char('G') => {
                if counted {
                    self.go_to_line(count);
                }
            }
            K::Char('v') => {
                self.buf.mode = Some(if self.extending() {
                    Mode::Normal
                } else {
                    Mode::Select
                });
            }
            K::Char(';') => {
                let selection = self.selection();
                let text = &self.edit.text;
                let selection = selection.map(text, |r| Range::point(r.cursor(text)));
                self.set(selection);
            }
            K::Alt(';') => self.map(|r| Range::new(r.head, r.anchor)),
            K::Alt(':') => self.map(|r| r.directed(true)),
            K::Char(',') => {
                let primary = self.selection().primary();
                self.set(Selection::single(primary));
            }
            K::Alt(',') => self.remove_primary(),
            K::Char('(') => self.rotate(-(count as isize)),
            K::Char(')') => self.rotate(count as isize),
            K::Char('x') => self.extend_lines(count),
            K::Char('X') => self.to_line_bounds(),
            K::Alt('x') => self.shrink_to_line_bounds(),
            K::Char('%') => {
                let all = Range::new(0, self.edit.text.len());
                self.set(Selection::single(all));
            }
            K::Char('C') => self.copy_on_lines(true, count),
            K::Alt('C') => self.copy_on_lines(false, count),
            K::Alt('s') => self.split_lines(),
            K::Char('_') => self.trim(),
            K::Char('&') => self.align(),
            K::Alt('-') => self.merge(),
            K::Alt('_') => self.merge_consecutive(),
            K::Char('s') => self.actions.push(Action::Prompt(Ask::Select)),
            K::Char('S') => self.actions.push(Action::Prompt(Ask::Split)),
            K::Char('K') => self.actions.push(Action::Prompt(Ask::Keep)),
            K::Alt('K') => self.actions.push(Action::Prompt(Ask::Remove)),
            K::Char('/') => self.ask_search(false, register),
            K::Char('?') => self.ask_search(true, register),
            K::Char('n') => (0..count).for_each(|_| self.search(false, register)),
            K::Char('N') => (0..count).for_each(|_| self.search(true, register)),
            K::Char('*') => self.search_selection(true, register),
            K::Alt('*') => self.search_selection(false, register),
            K::Char(':') => self.actions.push(Action::CommandLine),
            K::Char('i' | 'a' | 'I' | 'A' | 'o' | 'O') => {
                let K::Char(c) = key else { unreachable!() };
                self.insert(c, count);
            }
            K::Char('d') => self.delete(false, true, count, register),
            K::Char('c') => self.delete(true, true, count, register),
            K::Alt('d') => self.delete(false, false, count, register),
            K::Alt('c') => self.delete(true, false, count, register),
            K::Char('y') => {
                self.yank(register.unwrap_or(UNNAMED));
                self.exit_select();
            }
            K::Char('p') => self.paste(Place::After, count, register),
            K::Char('P') => self.paste(Place::Before, count, register),
            K::Char('R') => {
                self.paste(Place::Replace, count, register);
                self.exit_select();
            }
            K::Char('~') => self.transform(|text| {
                text.chars()
                    .flat_map(|c| {
                        if c.is_lowercase() {
                            c.to_uppercase().collect::<Vec<_>>()
                        } else if c.is_uppercase() {
                            c.to_lowercase().collect()
                        } else {
                            vec![c]
                        }
                    })
                    .collect()
            }),
            K::Char('`') => self.transform(str::to_lowercase),
            K::Alt('`') => self.transform(str::to_uppercase),
            K::Char('J') => self.join(),
            K::Char('>') => self.shift(true, count),
            K::Char('<') => self.shift(false, count),
            K::Char('u') => (0..count).for_each(|_| self.edit.undo()),
            K::Char('U') => (0..count).for_each(|_| self.edit.redo()),
            K::Ctrl('a') => self.increment(count as i64),
            K::Ctrl('x') => self.increment(-(count as i64)),
            K::Char('.') => self.repeat(),
            K::Char('Q') => self.record(register),
            K::Char('q') => self.replay(register, count),
            _ => {}
        }
    }

    /// The key after a prefix such as `g` or `m`.
    fn follow(&mut self, key: K) {
        let mut pending = std::mem::take(&mut self.buf.pending);
        let ch = match key {
            K::Char(c) => Some(c),
            K::Enter => Some('\n'),
            K::Tab => Some('\t'),
            _ => None,
        };
        let Some(ch) = ch else {
            self.reset();
            return;
        };
        match (pending.as_str(), ch) {
            ("\"", _) => {
                self.buf.register = Some(ch);
                return;
            }
            ("m", 's' | 'r' | 'd' | 'a' | 'i') => {
                pending.push(ch);
                self.buf.pending = pending;
                return;
            }
            // The character to replace; the replacement comes next.
            ("mr", _) => {
                pending.push(ch);
                self.buf.pending = pending;
                return;
            }
            _ => {}
        }
        self.buf.register = None;
        let (count, counted) = self.take_count();
        let mut keys = pending.chars();
        match (keys.next(), keys.next()) {
            (Some(kind @ ('f' | 'F' | 't' | 'T')), None) => {
                self.buf.found = Some((kind, ch, count));
                self.find(kind, ch, count);
            }
            (Some('r'), None) => self.replace(ch),
            (Some('g'), None) => self.goto(ch, count, counted),
            (Some(' '), None) => self.space(ch, count),
            (Some('z'), None) => self.actions.extend(match ch {
                't' => Some(Action::Align(Edge::Top)),
                'z' | 'c' => Some(Action::Align(Edge::Center)),
                'b' => Some(Action::Align(Edge::Bottom)),
                _ => None,
            }),
            (Some(side @ ('[' | ']')), None) => match ch {
                'p' => self.paragraph(side == ']', count),
                ' ' => self.add_lines(side == ']', count),
                _ => {}
            },
            (Some('m'), None) if ch == 'm' => {
                let extend = self.extending();
                let selection = self.selection();
                let text = &self.edit.text;
                let selection = selection.map(text, |r| {
                    object::matching(text, r)
                        .map_or(r, |at| r.put_cursor(text, at, extend))
                });
                self.set(selection);
            }
            (Some('m'), Some('s')) => self.surround_add(ch),
            (Some('m'), Some('d')) => self.surround_change(ch, None, count),
            (Some('m'), Some('r')) => {
                if let Some(from) = keys.next() {
                    self.surround_change(from, Some(ch), count);
                }
            }
            (Some('m'), Some(around @ ('a' | 'i'))) => self.object(ch, around == 'a', count),
            _ => {}
        }
    }

    fn goto(&mut self, ch: char, count: usize, counted: bool) {
        match ch {
            'g' if counted => self.go_to_line(count),
            'g' => self.go(|_, _| Some(0)),
            'e' => self.go(|text, _| Some(line_offset(text, motion::last_line(text)))),
            'h' => self.go(|text, r| Some(line(text, r.cursor(text)).start)),
            'l' => self.go(|text, r| Some(motion::last_of_line(text, r.cursor(text)))),
            's' => self.go(|text, r| motion::first_nonblank(text, r.cursor(text))),
            '|' => self.go(|text, r| {
                let row = line_of(text, r.cursor(text));
                Some(motion::at_column(text, row, count - 1))
            }),
            'j' => self.vertical(count as isize, Vec::new()),
            'k' => self.vertical(-(count as isize), Vec::new()),
            't' => self.actions.push(Action::Window(Edge::Top)),
            'c' => self.actions.push(Action::Window(Edge::Center)),
            'b' => self.actions.push(Action::Window(Edge::Bottom)),
            'n' => self.actions.push(Action::NextTab),
            'p' => self.actions.push(Action::PreviousTab),
            'a' => self.actions.push(Action::LastTab),
            _ => {}
        }
    }

    fn space(&mut self, ch: char, count: usize) {
        let clipboard = |place| Action::Paste(place, count);
        match ch {
            'f' | 'F' | 'b' => self.actions.push(Action::QuickOpen),
            '/' => self.actions.push(Action::SearchWorkspace),
            '?' => self.actions.push(Action::Palette),
            's' => self.actions.push(Action::Outline),
            'e' => self.actions.push(Action::Explorer),
            'y' => {
                self.yank('+');
                self.exit_select();
            }
            'Y' => {
                let primary = self.selection().primary();
                let value = self.edit.text[primary.from()..primary.to()].to_owned();
                self.actions.push(Action::Copy(value));
            }
            'p' => self.actions.push(clipboard(Place::After)),
            'P' => self.actions.push(clipboard(Place::Before)),
            'R' => self.actions.push(clipboard(Place::Replace)),
            _ => {}
        }
    }

    /// Takes the cursor to a line, counted from one.
    fn go_to_line(&mut self, number: usize) {
        self.go(|text, _| {
            let n = (number - 1).min(motion::last_line(text));
            Some(line_offset(text, n))
        });
    }

    /// Puts the cursor on the line holding `at`, keeping to its column.
    pub fn go_to_row(&mut self, at: usize) {
        self.go(|text, r| {
            let column = motion::column(text, r.cursor(text));
            Some(motion::at_column(text, line_of(text, at), column))
        });
    }

    fn vertical(&mut self, lines: isize, goal: Vec<usize>) {
        let selection = self.selection();
        let extend = self.extending();
        let text = &self.edit.text;
        let goal = if goal.len() == selection.ranges.len() {
            goal
        } else {
            selection
                .ranges
                .iter()
                .map(|r| motion::column(text, r.cursor(text)))
                .collect()
        };
        let last = line_of(text, text.len());
        let mut columns = goal.iter();
        let moved = selection.map(text, |r| {
            let column = *columns.next().unwrap();
            let row = line_of(text, r.cursor(text));
            let target = row.saturating_add_signed(lines).min(last);
            if target == row {
                return r;
            }
            r.put_cursor(text, motion::at_column(text, target, column), extend)
        });
        self.buf.goal = goal;
        self.set(moved);
    }

    fn word(&mut self, to: Word, long: bool, count: usize) {
        let extend = self.extending();
        let selection = self.selection();
        let text = &self.edit.text;
        let selection = selection.map(text, |r| {
            let word = motion::word(text, r, to, long, count);
            if extend {
                r.put_cursor(text, word.cursor(text), true)
            } else {
                word
            }
        });
        self.set(selection);
    }

    fn find(&mut self, kind: char, target: char, count: usize) {
        let extend = self.extending();
        let forward = matches!(kind, 'f' | 't');
        let till = matches!(kind, 't' | 'T');
        let selection = self.selection();
        let text = &self.edit.text;
        let selection = selection.map(text, |r| {
            motion::find(text, r, target, forward, till, count).map_or(r, |at| {
                if extend {
                    r.put_cursor(text, at, true)
                } else {
                    Range::point(r.cursor(text)).put_cursor(text, at, true)
                }
            })
        });
        self.set(selection);
    }

    fn paragraph(&mut self, forward: bool, count: usize) {
        let extend = self.extending();
        let selection = self.selection();
        let text = &self.edit.text;
        let empty = |n: usize| {
            let at = line_offset(text, n);
            at == line_end(text, at)
        };
        let last = line_of(text, text.len());
        let selection = selection.map(text, |r| {
            let cursor = r.cursor(text);
            let mut row = line_of(text, cursor);
            for _ in 0..count {
                if forward {
                    while row < last && !empty(row) {
                        row += 1;
                    }
                    while row < last && empty(row) {
                        row += 1;
                    }
                } else {
                    // From the middle of a paragraph, its own start is the first stop.
                    let at_start = cursor == line_offset(text, row);
                    if at_start {
                        row = row.saturating_sub(1);
                    }
                    while row > 0 && empty(row) {
                        row -= 1;
                    }
                    while row > 0 && !empty(row - 1) {
                        row -= 1;
                    }
                }
            }
            let to = line_offset(text, row);
            if extend {
                r.put_cursor(text, to, true)
            } else {
                Range::new(cursor, to)
            }
        });
        self.set(selection);
    }
}

/// The start of the line holding `at`, up to its first character that isn't a space or tab.
fn indentation(text: &str, at: usize) -> &str {
    let row = line(text, at);
    let rest = &text[row.clone()];
    &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
}
