//! The keymap, as tables of text, keys and what Helix makes of them.
//!
//! `⟨abc⟩` is a selection with its cursor on `c`, `⟩abc⟨` one with its cursor on `a`, and
//! `⟨⟩` an empty one at the end. With several selections the primary is `⟪…⟫`. Keys are
//! written as Helix writes macros: `<esc>`, `<ret>`, `<C-a>`, `<A-;>`, and a space is itself.
use rune::TextEdit;

use super::engine::{Action, Ask, Buffer, Engine, K, Memory, Mode};
use super::range::{Range, Selection};
use crate::modes::Registers;

struct Harness {
    edit: TextEdit,
    buffer: Buffer,
    registers: Registers,
    memory: Memory,
    actions: Vec<Action>,
    prompt: Option<(Ask, String)>,
}

fn parse(marked: &str) -> (String, Selection) {
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut primary = 0;
    let mut open: Option<(usize, bool)> = None;
    for ch in marked.chars() {
        let (starts_forward, ends_forward) = (matches!(ch, '⟨' | '⟪'), matches!(ch, '⟩' | '⟫'));
        if !starts_forward && !ends_forward {
            text.push(ch);
            continue;
        }
        if matches!(ch, '⟪' | '⟫') {
            primary = ranges.len();
        }
        match open.take() {
            None => open = Some((text.len(), starts_forward)),
            // The first marker is the anchor of a forward selection, the head of a backward one.
            Some((first, forward)) => ranges.push(if forward {
                Range::new(first, text.len())
            } else {
                Range::new(text.len(), first)
            }),
        }
    }
    assert!(open.is_none() && !ranges.is_empty(), "unmarked: {marked:?}");
    (text, Selection { ranges, primary })
}

fn show(edit: &TextEdit) -> String {
    let selection = Selection::read(edit);
    let mut out = edit.text.clone();
    let several = selection.ranges.len() > 1;
    for (i, r) in selection.ranges.iter().enumerate().rev() {
        let double = several && i == selection.primary;
        let (open, close) = if double {
            ('⟪', '⟫')
        } else {
            ('⟨', '⟩')
        };
        let forward = r.forward() || r.from() == r.to();
        // A one-character selection looks the same either way unless it faces back.
        let (first, last) = if forward {
            (open, close)
        } else {
            (close, open)
        };
        out.insert(r.to(), last);
        out.insert(r.from(), first);
    }
    out
}

fn keys(typed: &str) -> Vec<K> {
    let mut keys = Vec::new();
    let mut rest = typed;
    while let Some(first) = rest.chars().next() {
        let named = rest.strip_prefix('<').and_then(|tail| {
            let (name, after) = tail.split_once('>')?;
            let key = match name {
                "esc" => K::Esc,
                "ret" => K::Enter,
                "tab" => K::Tab,
                "lt" => K::Char('<'),
                "gt" => K::Char('>'),
                _ if name.len() == 3 && name.starts_with("C-") => K::Ctrl(name.chars().nth(2)?),
                _ if name.len() == 3 && name.starts_with("A-") => K::Alt(name.chars().nth(2)?),
                _ => return None,
            };
            Some((key, after))
        });
        match named {
            Some((key, after)) => {
                keys.push(key);
                rest = after;
            }
            None => {
                keys.push(K::Char(first));
                rest = &rest[first.len_utf8()..];
            }
        }
    }
    keys
}

impl Harness {
    fn new(marked: &str) -> Self {
        let (text, selection) = parse(marked);
        let mut edit = TextEdit::new(&text);
        selection.write(&mut edit);
        Self {
            edit,
            buffer: Buffer::default(),
            registers: Registers::default(),
            memory: Memory::default(),
            actions: Vec::new(),
            prompt: None,
        }
    }

    fn engine<R>(&mut self, f: impl FnOnce(&mut Engine) -> R) -> R {
        let mut engine = Engine {
            edit: &mut self.edit,
            buf: &mut self.buffer,
            registers: &mut self.registers,
            memory: &mut self.memory,
            page: 10,
            indent: "  ",
            start_in_insert: false,
            actions: Vec::new(),
        };
        let result = f(&mut engine);
        self.actions.append(&mut engine.actions);
        result
    }

    /// Presses keys, typing those insert mode leaves to the text field and filling prompts.
    fn press(&mut self, typed: &str) -> &mut Self {
        for key in keys(typed) {
            if let Some((ask, mut entered)) = self.prompt.take() {
                match key {
                    K::Enter => self.engine(|e| e.answer(ask, &entered)),
                    K::Char(c) => {
                        entered.push(c);
                        self.prompt = Some((ask, entered));
                    }
                    _ => panic!("{key:?} in a prompt"),
                }
                continue;
            }
            if !self.engine(|e| e.press(key)) {
                match key {
                    K::Char(c) => self.edit.insert(&c.to_string()),
                    K::Enter => self.edit.insert("\n"),
                    _ => panic!("{key:?} was not handled"),
                }
            }
            if let Some(Action::Prompt(ask)) = self.actions.last() {
                self.prompt = Some((*ask, String::new()));
                self.actions.pop();
            }
        }
        self
    }

    fn mode(&mut self) -> Mode {
        self.engine(|e| e.mode())
    }
}

#[track_caller]
fn check(cases: &[(&str, &str, &str)]) {
    for &(before, typed, after) in cases {
        let got = show(&Harness::new(before).press(typed).edit);
        assert_eq!(got, after, "{before:?} then {typed:?}");
    }
}

#[test]
fn characters_and_lines() {
    check(&[
        ("⟨h⟩ello", "l", "h⟨e⟩llo"),
        ("⟨h⟩ello", "h", "⟨h⟩ello"),
        ("⟨h⟩ello", "3l", "hel⟨l⟩o"),
        ("ab⟨\n⟩cd", "l", "ab\n⟨c⟩d"),
        ("ab\n⟨c⟩d", "h", "ab⟨\n⟩cd"),
        ("a⟨b⟩c\ndef", "j", "abc\nd⟨e⟩f"),
        // The column is kept across a shorter line.
        ("abc⟨d⟩\nx\nefgh", "j", "abcd\nx⟨\n⟩efgh"),
        ("abc⟨d⟩\nx\nefgh", "jj", "abcd\nx\nefg⟨h⟩"),
        ("abcd\nx\nefg⟨h⟩", "2k", "abc⟨d⟩\nx\nefgh"),
        ("⟨a⟩\nb\nc\nd", "3j", "a\nb\nc\n⟨d⟩"),
        ("one two⟨ ⟩x\nthree", "gh", "⟨o⟩ne two x\nthree"),
        ("⟨o⟩ne\ntwo", "gl", "on⟨e⟩\ntwo"),
        ("  in⟨d⟩ented", "gs", "  ⟨i⟩ndented"),
        ("one\ntwo\nthr⟨e⟩e", "gg", "⟨o⟩ne\ntwo\nthree"),
        ("⟨o⟩ne\ntwo\nthree\n", "ge", "one\ntwo\n⟨t⟩hree\n"),
        ("⟨o⟩ne\ntwo\nthree", "2gg", "one\n⟨t⟩wo\nthree"),
        ("⟨o⟩ne\ntwo\nthree", "3G", "one\ntwo\n⟨t⟩hree"),
        // `G` needs a count.
        ("⟨o⟩ne\ntwo", "G", "⟨o⟩ne\ntwo"),
    ]);
}

#[test]
fn words_select_what_they_cross() {
    check(&[
        ("⟨h⟩ello world", "w", "⟨hello ⟩world"),
        ("⟨h⟩ello world", "ww", "hello ⟨world⟩"),
        ("⟨h⟩ello world", "e", "⟨hello⟩ world"),
        ("hello worl⟨d⟩", "b", "hello ⟩world⟨"),
        ("⟨f⟩oo.bar baz", "w", "⟨foo⟩.bar baz"),
        ("⟨f⟩oo.bar baz", "W", "⟨foo.bar ⟩baz"),
        ("⟨f⟩oo.bar baz", "E", "⟨foo.bar⟩ baz"),
        ("foo.bar ba⟨z⟩", "B", "foo.bar ⟩baz⟨"),
        ("⟨o⟩ne two three four", "2w", "one ⟨two ⟩three four"),
        // A word motion starts over from the cursor.
        ("⟨o⟩ne two", "we", "one⟨ two⟩"),
        // Line endings are stepped over, not selected.
        ("on⟨e⟩\ntwo three", "w", "one\n⟨two ⟩three"),
    ]);
}

#[test]
fn finding_characters_crosses_lines() {
    check(&[
        ("⟨o⟩ne two", "ft", "⟨one t⟩wo"),
        ("⟨o⟩ne two", "tt", "⟨one ⟩two"),
        ("one tw⟨o⟩", "Fe", "on⟩e two⟨"),
        ("one tw⟨o⟩", "Te", "one⟩ two⟨"),
        ("⟨a⟩b\ncd", "fc", "⟨ab\nc⟩d"),
        ("cd\nab⟨e⟩", "Fc", "⟩cd\nabe⟨"),
        ("⟨a⟩.b.c", "2f.", "⟨a.b.⟩c"),
        ("⟨a⟩b\ncd", "f<ret>", "⟨ab\n⟩cd"),
        ("⟨a⟩bc", "fz", "⟨a⟩bc"),
        ("⟨a⟩.b.c", "f.<A-.>", "a⟨.b.⟩c"),
    ]);
}

#[test]
fn shaping_a_selection() {
    check(&[
        ("⟨hello⟩", ";", "hell⟨o⟩"),
        ("⟨hel⟩lo", "<A-;>", "⟩hel⟨lo"),
        ("⟩hel⟨lo", "<A-:>", "⟨hel⟩lo"),
        ("one\nt⟨w⟩o\nthree\n", "x", "one\n⟨two\n⟩three\n"),
        (
            "one\nt⟨w⟩o\nthree\nfour\n",
            "xx",
            "one\n⟨two\nthree\n⟩four\n",
        ),
        (
            "one\nt⟨w⟩o\nthree\nfour\n",
            "2x",
            "one\n⟨two\nthree\n⟩four\n",
        ),
        ("one\nt⟨wo\nth⟩ree\n", "X", "one\n⟨two\nthree\n⟩"),
        ("on⟨e⟩\ntwo", "%", "⟨one\ntwo⟩"),
        ("⟨h⟩ello", "vll", "⟨hel⟩lo"),
        ("hel⟨l⟩o", "vhh", "h⟩ell⟨o"),
        ("⟨h⟩ello world", "vww", "⟨hello world⟩"),
        ("⟨o⟩ne two", "vft", "⟨one t⟩wo"),
        ("⟨o⟩ne\ntwo", "vj", "⟨one\nt⟩wo"),
        ("⟨  padded  ⟩", "_", "  ⟨padded⟩  "),
    ]);
}

#[test]
fn delete_change_and_replace() {
    check(&[
        ("⟨h⟩ello", "d", "⟨e⟩llo"),
        ("⟨h⟩ello world", "wd", "⟨w⟩orld"),
        ("one\nt⟨w⟩o\nthree\n", "xd", "one\n⟨t⟩hree\n"),
        ("⟨hello⟩ world", "cbye<esc>", "bye⟨ ⟩world"),
        // Changing whole lines leaves an empty line to type on, indented like them.
        ("a\n  b⟨b⟩\nc\n", "xcX<esc>", "a\n  X⟨\n⟩c\n"),
        ("⟨abc⟩d", "rx", "⟨xxx⟩d"),
        ("⟨aB c⟩", "~", "⟨Ab C⟩"),
        ("⟨aBc⟩", "`", "⟨abc⟩"),
        ("⟨aBc⟩", "<A-`>", "⟨ABC⟩"),
    ]);
}

#[test]
fn entering_and_leaving_insert_mode_keeps_the_selection() {
    check(&[
        ("⟨a⟩bc", "iX<esc>", "X⟩a⟨bc"),
        ("⟨ab⟩c", "iX<esc>", "X⟩ab⟨c"),
        ("⟨a⟩bc", "aX<esc>", "⟨aX⟩bc"),
        ("⟨ab⟩c", "aXY<esc>", "⟨abXY⟩c"),
        ("  ab⟨c⟩d\n", "IX<esc>", "  X⟨a⟩bcd\n"),
        ("⟨a⟩b\ncd", "AX<esc>", "abX⟨\n⟩cd"),
        ("  a⟨b⟩\ncd", "oX<esc>", "  ab\n  X⟨\n⟩cd"),
        ("ab\nc⟨d⟩", "OX<esc>", "ab\nX⟨\n⟩cd"),
        ("  a⟨b⟩", "OX<esc>", "  X⟨\n⟩  ab"),
        // A count opens that many lines, the first of them primary.
        ("⟨a⟩\nb", "2oX<esc>", "a\nX⟪\n⟫X⟨\n⟩b"),
        // An empty visit changes nothing.
        ("⟨ab⟩c", "i<esc>", "⟩ab⟨c"),
    ]);
}

#[test]
fn yank_and_paste() {
    check(&[
        ("⟨ab⟩c", "yp", "ab⟨ab⟩c"),
        ("⟨ab⟩c", "yP", "⟨ab⟩abc"),
        ("⟨a⟩b", "y2p", "a⟨aa⟩b"),
        // Whole lines go on lines of their own, wherever the cursor is in one.
        ("o⟨n⟩e\ntwo\n", "xyjp", "one\ntwo\n⟨one\n⟩"),
        ("one\nt⟨w⟩o\n", "xykP", "⟨two\n⟩one\ntwo\n"),
        ("o⟨n⟩e\ntwo\n", "xy;p", "one\n⟨one\n⟩two\n"),
        // Also from and after a last line with no line ending.
        ("on⟨e⟩", "xyp", "one\n⟨one⟩"),
        ("a\nb⟨b⟩", "xyggp", "a\n⟨bb\n⟩bb"),
        ("⟨x⟩\ny", "xyjp", "x\ny\n⟨x⟩"),
        ("⟨ab⟩ cd", "yw;R", "ab⟨ab⟩cd"),
        ("⟨one⟩ two", "\"ayl\"ap", "one ⟨one⟩two"),
        // The black hole register keeps nothing, and `Alt-d` doesn't yank.
        ("⟨a⟩bc", "y\"_dp", "b⟨a⟩c"),
        // `b` goes without being yanked, so `p` pastes the `a` after the cursor on `c`.
        ("⟨a⟩bc", "yl<A-d>p", "ac⟨a⟩"),
    ]);
}

#[test]
fn lines_are_joined_and_indented() {
    check(&[
        ("⟨o⟩ne\n  two\nthree", "J", "⟨o⟩ne two\nthree"),
        ("⟨one\ntwo\nthree⟩\n", "J", "⟨one two three⟩\n"),
        ("o⟨n⟩e\n\ntwo", "J", "o⟨n⟩e\ntwo"),
        ("⟨a⟩b\ncd", ">", "  ⟨a⟩b\ncd"),
        ("⟨a⟩b", "2>", "    ⟨a⟩b"),
        ("\t⟨a⟩\n\tb", ">", "\t\t⟨a⟩\n\tb"),
        // One level is what the note already indents by.
        ("    ⟨a⟩\n", "<lt>", "⟨a⟩\n"),
        ("    ⟨a⟩\n  b", "<lt>", "⟨a⟩\n  b"),
        // The empty line stays empty, and the selection stays on its own text.
        ("⟨  a\n\n  b⟩", "<gt>", "  ⟨  a\n\n    b⟩"),
    ]);
}

#[test]
fn numbers_increment() {
    check(&[
        ("v⟨1⟩9.", "<C-a>", "v⟨20⟩."),
        ("⟨1⟩0", "<C-x>", "⟨9⟩"),
        ("x -⟨3⟩", "5<C-a>", "x ⟨2⟩"),
        ("⟨0⟩09", "<C-a>", "⟨010⟩"),
        ("0x⟨f⟩f", "<C-a>", "0x⟨f⟩f"),
        ("⟨0xff⟩", "<C-a>", "⟨0x100⟩"),
        ("⟨a⟩", "<C-a>", "⟨a⟩"),
    ]);
}

#[test]
fn text_objects_and_brackets() {
    check(&[
        ("one tw⟨o⟩ three", "miw", "one ⟨two⟩ three"),
        ("one tw⟨o⟩ three", "maw", "one ⟨two ⟩three"),
        ("one a.⟨b⟩ c", "miW", "one ⟨a.b⟩ c"),
        ("(he⟨l⟩lo)", "mi(", "(⟨hello⟩)"),
        ("(he⟨l⟩lo)", "ma)", "⟨(hello)⟩"),
        ("((a⟨b⟩))", "mi(", "((⟨ab⟩))"),
        ("(x(a⟨b⟩))", "2mi(", "(⟨x(ab)⟩)"),
        ("[a{b⟨c⟩}]", "mim", "[a{⟨bc⟩}]"),
        ("say \"hi y⟨o⟩u\" ok", "mi\"", "say \"⟨hi you⟩\" ok"),
        ("`co⟨d⟩e`", "ma`", "⟨`code`⟩"),
        ("a\n\nb⟨b⟩\ncc\n\nd", "mip", "a\n\n⟨bb\ncc\n⟩\nd"),
        ("a\n\nb⟨b⟩\ncc\n\nd", "map", "a\n\n⟨bb\ncc\n\n⟩d"),
        ("⟨(⟩a(b)c) d", "mm", "(a(b)c⟨)⟩ d"),
        ("(a(b)c⟨)⟩ d", "mm", "⟨(⟩a(b)c) d"),
        // Off a bracket, the end of the pair around it.
        ("(a ⟨b⟩ c)", "mm", "(a b c⟨)⟩"),
        ("⟨ab⟩c", "ms(", "⟨(ab)⟩c"),
        ("⟨ab⟩c", "ms]", "⟨[ab]⟩c"),
        ("⟨ab⟩c", "ms*", "⟨*ab*⟩c"),
        ("(a⟨b⟩c)", "md(", "a⟨b⟩c"),
        ("(a⟨b⟩c)", "mr([", "[a⟨b⟩c]"),
        ("\"a⟨b⟩\"", "mr\"'", "'a⟨b⟩'"),
        ("[(a⟨b⟩)]", "mdm", "[a⟨b⟩]"),
        ("a⟨b⟩c", "md(", "a⟨b⟩c"),
    ]);
}

#[test]
fn several_selections() {
    check(&[
        ("⟨a⟩bc\ndef", "C", "⟨a⟩bc\n⟪d⟫ef"),
        ("⟨a⟩bc\ndef\nghi", "2C", "⟨a⟩bc\n⟨d⟩ef\n⟪g⟫hi"),
        // A line too short for the column is passed over.
        ("abc⟨d⟩\nx\nefgh", "C", "abc⟨d⟩\nx\nefg⟪h⟫"),
        ("abc\nd⟨e⟩f", "<A-C>", "a⟪b⟫c\nd⟨e⟩f"),
        ("⟨ab⟩c\ndef", "C", "⟨ab⟩c\n⟪de⟫f"),
        ("⟨one two one⟩", "sone<ret>", "⟪one⟫ two ⟨one⟩"),
        ("⟨a1b22c⟩", "s[0-9]+<ret>", "a⟪1⟫b⟨22⟩c"),
        ("⟨a, b,c⟩", "S, ?<ret>", "⟪a⟫, ⟨b⟩,⟨c⟩"),
        ("⟨ab\ncd\n⟩", "<A-s>", "⟪ab⟫\n⟨cd⟩\n"),
        ("⟪a⟫ ⟨b⟩ ⟨c⟩", ")", "⟨a⟩ ⟪b⟫ ⟨c⟩"),
        ("⟪a⟫ ⟨b⟩ ⟨c⟩", "(", "⟨a⟩ ⟨b⟩ ⟪c⟫"),
        ("⟨a⟩ ⟪b⟫ ⟨c⟩", ",", "a ⟨b⟩ c"),
        ("⟨a⟩ ⟪b⟫ ⟨c⟩", "<A-,>", "⟨a⟩ b ⟪c⟫"),
        ("⟪a⟫ b ⟨c⟩", "<A-->", "⟨a b c⟩"),
        ("⟨aa⟩ ⟪bb⟫", "Ka<ret>", "⟨aa⟩ bb"),
        ("⟨aa⟩ ⟪bb⟫", "<A-K>a<ret>", "aa ⟨bb⟩"),
        // Every edit acts on every selection.
        ("⟪a⟫b\n⟨a⟩b", "d", "⟪b⟫\n⟨b⟩"),
        ("⟪a⟫b\n⟨a⟩b", "cX<esc>", "X⟪b⟫\nX⟨b⟩"),
        ("⟪a⟫\n⟨c⟩", "iX<esc>", "X⟫a⟪\nX⟩c⟨"),
        ("⟪a⟫\n⟨c⟩", "aX<esc>", "⟪aX⟫\n⟨cX⟩"),
        ("⟪a⟫b\n⟨c⟩d", "AX<esc>", "abX⟪\n⟫cdX⟨⟩"),
        ("⟪ab⟫ ⟨cd⟩", "~", "⟪AB⟫ ⟨CD⟩"),
        ("⟪a⟫.\n⟨b⟩.", "yp", "a⟪a⟫.\nb⟨b⟩."),
        ("a⟪=⟫1\nabc⟨=⟩2", "&", "a  ⟪=⟫1\nabc⟨=⟩2"),
        // Selections that come to overlap merge.
        ("⟪a⟫⟨b⟩c", "vl", "⟨abc⟩"),
    ]);
}

#[test]
fn searching_uses_smart_case() {
    check(&[
        ("⟨a⟩bc abc", "/bc<ret>", "a⟨bc⟩ abc"),
        ("⟨a⟩bc abc", "/bc<ret>n", "abc a⟨bc⟩"),
        ("⟨a⟩bc abc", "/bc<ret>nn", "a⟨bc⟩ abc"),
        ("⟨a⟩bc abc", "/bc<ret>N", "abc a⟨bc⟩"),
        ("abc ⟨a⟩bc", "?bc<ret>", "a⟨bc⟩ abc"),
        ("⟨x⟩ ABC", "/abc<ret>", "x ⟨ABC⟩"),
        ("⟨x⟩ abc Abc", "/Abc<ret>", "x abc ⟨Abc⟩"),
        ("⟨x⟩ a1 a22", "/a[0-9]+<ret>n", "x a1 ⟨a22⟩"),
        ("⟨a⟩bc", "/zz<ret>", "⟨a⟩bc"),
        ("⟨a⟩bc", "/(<ret>", "⟨a⟩bc"),
        // `*` matches whole words when the selection is one.
        ("⟨foo⟩ food foo", "*n", "foo food ⟨foo⟩"),
        ("⟨foo⟩ food foo", "<A-*>n", "foo ⟨foo⟩d foo"),
        // In select mode a match is added.
        ("⟨a⟩b a a", "v*n", "⟨a⟩b ⟪a⟫ a"),
    ]);
}

#[test]
fn unicode_moves_as_the_characters_seen() {
    let family = "👨\u{200d}👩\u{200d}👧";
    for (before, typed, after) in [
        (format!("⟨{family}⟩x"), "l", format!("{family}⟨x⟩")),
        (format!("{family}⟨x⟩"), "h", format!("⟨{family}⟩x")),
        (format!("⟨{family}⟩x"), "d", "⟨x⟩".into()),
        ("e\u{301}⟨x⟩".into(), "h", "⟨e\u{301}⟩x".into()),
        ("⟨e\u{301}⟩x".into(), "rz", "⟨z⟩x".into()),
        ("⟨c⟩afe\u{301} ok".into(), "w", "⟨cafe\u{301} ⟩ok".into()),
        ("⟨é⟩🌿 ok".into(), "f ", "⟨é🌿 ⟩ok".into()),
        ("⟨é⟩🌿 ok".into(), "fk", "⟨é🌿 ok⟩".into()),
        ("⟨a⟩b\r\ncd".into(), "ll", "ab⟨\r\n⟩cd".into()),
        ("⟨a⟩b\r\ncd".into(), "lll", "ab\r\n⟨c⟩d".into()),
        ("ab⟨\r\n⟩cd".into(), "d", "ab⟨c⟩d".into()),
        ("a⟨b⟩\r\ncd".into(), "gl", "a⟨b⟩\r\ncd".into()),
        ("⟨a⟩b\r\ncd".into(), "j", "ab\r\n⟨c⟩d".into()),
        (
            "⟨a⟩b\r\ncd\r\n".into(),
            "xyp",
            "ab\r\n⟨ab\r\n⟩cd\r\n".into(),
        ),
        ("a⟨b⟩\r\ncd".into(), "oX<esc>", "ab\r\nX⟨\r\n⟩cd".into()),
        ("⟨a⟩b\r\n  cd".into(), "J", "⟨a⟩b cd".into()),
    ] {
        let got = show(&Harness::new(&before).press(typed).edit);
        assert_eq!(got, after, "{before:?} then {typed:?}");
    }
}

#[test]
fn modes_change_as_helix_says() {
    let mut h = Harness::new("⟨a⟩bc");
    assert_eq!(h.mode(), Mode::Normal);
    assert_eq!(h.press("v").mode(), Mode::Select);
    assert_eq!(h.press("<esc>").mode(), Mode::Normal);
    assert_eq!(h.press("vv").mode(), Mode::Normal);
    // Operators leave select mode.
    assert_eq!(h.press("vld").mode(), Mode::Normal);
    assert_eq!(h.press("vy").mode(), Mode::Normal);
    assert_eq!(h.press("c").mode(), Mode::Insert);
    assert_eq!(h.press("<esc>").mode(), Mode::Normal);
}

#[test]
fn an_insert_visit_is_one_undo_step() {
    check(&[
        ("⟨ab⟩ cd", "cXYZ<esc>u", "⟨ab⟩ cd"),
        ("⟨ab⟩ cd", "cXYZ<esc>uU", "XYZ⟨ ⟩cd"),
        ("a⟨b⟩", "oXY<esc>u", "a⟨b⟩"),
        ("⟨a⟩b", "iXY<esc>aZ<esc>u", "XY⟩a⟨b"),
        ("⟨a⟩b", "iXY<esc>aZ<esc>uu", "⟨a⟩b"),
        ("⟪a⟫1\n⟨a⟩2", "cXY<esc>u", "⟪a⟫1\n⟨a⟩2"),
        ("⟨a⟩b\n", "xdu", "⟨ab\n⟩"),
    ]);
}

#[test]
fn dot_repeats_the_last_insert() {
    check(&[
        ("⟨a⟩ b", "cX<esc>l.", "X X⟨⟩"),
        ("⟨a⟩\nb", "AX<esc>j.", "aX\nbX⟨⟩"),
        ("⟨a⟩\nb", "oX<esc>.", "a\nX\nX⟨\n⟩b"),
    ]);
}

#[test]
fn macros_replay_the_keys_and_the_typing() {
    check(&[
        ("⟨a⟩aaa", "QrzlQq", "zz⟨a⟩a"),
        ("⟨a⟩aaa", "QrzlQ3q", "zzzz⟨⟩"),
        ("⟨a⟩ a a", "QcZ<esc>lQqq", "Z Z Z⟨⟩"),
        ("⟨a⟩b ab ab", "Q/b<ret>rZQq", "aZ a⟨Z⟩ ab"),
        ("⟨a⟩aa", "\"mQrzlQ\"mq", "zz⟨a⟩"),
    ]);
}

#[test]
fn app_commands_are_asked_of_the_app() {
    for (typed, action) in [
        (" f", Action::QuickOpen),
        (" /", Action::SearchWorkspace),
        (" ?", Action::Palette),
        (" s", Action::Outline),
        (" y", Action::Copy("a".into())),
        (" p", Action::Paste(super::engine::Place::After, 1)),
        ("gn", Action::NextTab),
        ("gp", Action::PreviousTab),
        (":", Action::CommandLine),
    ] {
        let mut h = Harness::new("⟨a⟩");
        h.press(typed);
        assert!(h.actions.contains(&action), "{typed:?}: {:?}", h.actions);
        assert_eq!(h.edit.text, "a");
    }
}

#[test]
fn chords_without_a_command_are_left_to_the_app() {
    let mut h = Harness::new("⟨a⟩");
    for key in [K::Ctrl('k'), K::Ctrl('w'), K::Alt('q')] {
        assert!(!h.engine(|e| e.press(key)), "{key:?}");
    }
}
