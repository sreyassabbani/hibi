//! The local parse against a full one: named edits, then random ones.
use super::reaches_further;
use crate::{
    blocks::BlockTree,
    session::{Note, Origin, State},
    undo_tree::Splice,
};
use hibi_lezer_md::Parser;

fn note(state: &mut State, source: &str) -> usize {
    state.add("test.md".into(), Origin::Draft, source.into());
    state.notes.len() - 1
}

/// Replaces `removed` bytes at `at` and says whether that stayed local. Either way the nodes
/// and the block index must end up as a full parse gives them.
fn splice(n: &mut Note, parser: &Parser, at: usize, removed: usize, inserted: &str) -> bool {
    n.nodes();
    n.edit.text.replace_range(at..at + removed, inserted);
    let local = n.reparse_paragraph(
        Splice {
            at,
            removed,
            inserted: inserted.len(),
        },
        parser,
    );
    if !local {
        n.reparse(parser);
        return false;
    }
    // A parser of its own, so it can't share what the local parse cached.
    let full = Parser::default().parse(&n.edit.text).unwrap();
    let text = &n.edit.text;
    assert_eq!(n.nodes(), full, "{at}+{removed} {inserted:?} gave {text:?}");
    assert_eq!(
        *n.tree_index(),
        BlockTree::new(&full),
        "{at}+{removed} {inserted:?} gave {text:?}"
    );
    true
}

/// Applies `find` → `replace` once, at the first `find` in `source`, where `|` marks the part
/// that stays.
fn case(source: &str, before: &str, removed: &str, inserted: &str) -> bool {
    let mut state = State::load(None).unwrap();
    let i = note(&mut state, source);
    let at = source.find(before).expect("a place") + before.len();
    assert!(source[at..].starts_with(removed), "{removed:?}");
    splice(
        &mut state.notes[i],
        &state.parser,
        at,
        removed.len(),
        inserted,
    )
}

#[test]
fn edits_inside_a_paragraph_stay_local() {
    let source = "# Title\n\nA **bold** word and a [link](to.md) here 🌱.\n\n- item\n";
    for (before, removed, inserted) in [
        ("wor", "d", ""),
        ("wo", "r", ""),
        ("word", "", " "),
        ("word", "", "7"),
        ("word", "", ", and; (more)! \"quoted\"?"),
        ("word", "", "é 漢字 👍"),
        ("here ", "🌱", ""),
        ("A ", "**bold** word", "plain"),
        ("A ", "", "*"),
        ("word", "", " $x$ #tag ==mark== [[note]]"),
        ("word", "", "\n"),
        ("word ", "", "\n\n"),
        ("here 🌱.", "", "\n"),
        ("here 🌱.", "", "  "),
        ("", "", ""),
    ] {
        let before = if before.is_empty() { "A **" } else { before };
        assert!(
            case(source, before, removed, inserted),
            "{before:?} -{removed:?} +{inserted:?} parsed the whole note"
        );
    }
    // The first and last lines of a note, lines of one paragraph, and Windows line ends.
    assert!(case("one two\n", "one", "", "s"));
    assert!(case("one two", "two", "", " three"));
    assert!(case("first\nsecond\nthird\n", "sec", "o", "0"));
    assert!(case("a\r\n\r\nbeta\r\n\r\nc\r\n", "be", "t", ""));
    assert!(case("---\ntitle: a\n---\n\nText\n", "Te", "x", ""));
    // Below the paragraph: the next line of it, a new one, and taking a line break back.
    assert!(case("one\n\n\ntwo\n", "one\n", "", "more"));
    assert!(case("one\n", "one\n", "", "New"));
    assert!(case("one\n\n", "one\n\n", "", "New"));
    assert!(case("one\n\n\n- item\n", "one\n", "", "x"));
    assert!(case("one\n\n", "one", "\n", ""));
}

#[test]
fn edits_that_reach_further_parse_the_whole_note() {
    let text = "Above\n\nwords here\n\nBelow\n";
    for inserted in [
        "- ", "1. ", "# ", "> ", "    ", "  ", "```\n", "<!-- ", "<div>", "$$\n",
    ] {
        let local = case(text, "Above\n\n", "", inserted);
        assert!(!local, "{inserted:?} stayed local");
    }
    for inserted in [
        " |\n|-|", "\n---", "\n===", "\n$$", "\n...", "\n- x", "\n\n  y", "\n```",
    ] {
        let local = case(text, "words here", "", inserted);
        assert!(!local, "{inserted:?} stayed local");
    }
    let reference = "Above\n\n/url\n\nBelow\n";
    assert!(!case(reference, "Above\n\n", "", "[a]: "));
    // Enter at the start of a paragraph, below a block that takes blank lines in.
    for above in ["- ```\n  code", "1. $$\n   x", "plain"] {
        let source = format!("{above}\n\nwords\n");
        assert!(
            !case(&source, &format!("{above}\n\n"), "", "\n"),
            "{above:?}"
        );
    }
    // Emptying a paragraph, joining two, and editing outside any.
    assert!(!case(text, "Above\n\n", "words here", ""));
    assert!(!case(text, "Above\n", "\n", ""));
    assert!(!case(text, "Above\n", "", "- x"));
    assert!(!case("one\n\n- item\n", "one\n", "", "x"));
    assert!(!case("- item\n", "it", "", "x"));
    assert!(!case("> quote\n", "qu", "", "x"));
    assert!(!case("```\ncode\n```\n", "co", "", "x"));
    assert!(!case("# Head\n", "He", "", "x"));
    // A closing line further down would turn all of this into front matter.
    assert!(!case("---\n\nhello\n\n...\n", "hello", "", ": 1"));
}

#[test]
fn only_marks_that_reach_further_are_named() {
    assert!(reaches_further("  $$") && reaches_further("--- ") && reaches_further("..."));
    assert!(!reaches_further("a $$") && !reaches_further("--- a") && !reaches_further("$5"));
}

struct Random(u64);

impl Random {
    fn below(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % below.max(1)
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

/// What goes in a line of prose.
const WORDS: &[&str] = &[
    "a",
    "word",
    "Two",
    "7",
    "10.",
    "é",
    "漢字",
    "🌿",
    "👍🏽",
    "*em*",
    "**strong**",
    "_u_",
    "~~gone~~",
    "`code`",
    "[link](x.md)",
    "![i](y.png)",
    "[[Note|alias]]",
    "![[embed]]",
    "==mark==",
    "$x$",
    "$$y$$",
    "#tag",
    "[^1]",
    "<b>",
    "</b>",
    "<!--c-->",
    "https://a.b/c",
    "a@b.c",
    "&amp;",
    "\\*",
    "a | b",
    ".",
    ",",
    "!",
    "?",
    ":",
    "(",
    ")",
    "[",
    "]",
    "*",
    "**",
    "`",
    "$",
    "|",
    "<",
    "=",
    "-",
    "+",
    "#",
    ">",
    "\"",
    "'",
];

/// Whole blocks of every other kind.
const BLOCKS: &[&str] = &[
    "# Heading *one*",
    "## Two ##",
    "Setext\n===",
    "Setext\n---",
    "- item\n- *two*",
    "- item\n\n  more of it",
    "1. one\n2. two",
    "- [ ] task",
    "> quoted\n> lines",
    "> [!note] Callout\n> body",
    "```rs\nlet a = 1;\n\nlet b = 2;\n```",
    "```\nunclosed",
    "~~~\ntilde\n~~~",
    "    indented\n\n    code",
    "| a | b |\n| - | :-: |\n| 1 | 2 |",
    "<div>\nhtml\n</div>",
    "<!-- open\n\ncomment -->",
    "<!-- unclosed",
    "<script>\n\n</script>",
    "[ref]: /url \"title\"",
    "[^1]: a footnote",
    "$$\nx^2\n$$",
    "$$\nunclosed",
    "- $$\n  in an item\n  $$",
    "***",
    "---",
    "...",
    "key: value",
    "-->",
    "```",
    "$$",
    "- ",
    ">",
    // Containers holding blocks that take in blank lines or look ahead.
    "- ```\n  code",
    "- ~~~\n\n  more",
    "- $$\n  x",
    "1. $$\n\n   y",
    "> $$",
    "> ```",
    "> - $$\n> x",
    "- <!--\n  x",
    "- <div>\n  x",
    "-     code",
    "- a\n  - b\n    - ```",
    "-",
    "- a\n\n\n",
    "- [ref]: /x",
    "$$$",
    "\t- tab",
];

/// What an edit can put in.
const TYPED: &[&str] = &[
    "a", "b", "word", " ", " ", "  ", "\n", "\n", "\n\n", "\r\n", "\t", "    ", "1", "0", ".", ",",
    ";", "-", "+", "*", "_", "#", ">", "<", "=", "~", "`", "```", "|", "[", "]", "(", ")", "!",
    "?", ":", "\"", "'", "\\", "/", "&", "$", "$$", "---", "...", "é", "漢", "🌿", "\u{a0}",
    "\u{feff}", "- ", "1. ", "# ", "> ", "[[", "]]", "==", "<!--", "-->", "<div>", "</", "]: ",
    "www.a.b", "@",
];

fn prose(random: &mut Random) -> String {
    let mut text = String::new();
    for line in 0..1 + random.below(3) {
        if line > 0 {
            text.push('\n');
        }
        for word in 0..1 + random.below(7) {
            if word > 0 && random.below(8) > 0 {
                text.push(' ');
            }
            // Mostly plain words, so the first one rarely starts another block.
            let from = if word == 0 && random.below(6) > 0 {
                &WORDS[..9]
            } else {
                WORDS
            };
            text.push_str(random.pick(from));
        }
    }
    text
}

fn document(random: &mut Random) -> String {
    let mut text = String::new();
    match random.below(12) {
        0 => text.push_str("---\ntitle: a\n---\n\n"),
        1 => text.push_str("---\n\n"),
        2 => text.push('\n'),
        _ => {}
    }
    for block in 0..1 + random.below(8) {
        if block > 0 {
            text.push_str(random.pick(&["\n\n", "\n\n", "\n\n", "\n", "\n\n\n", "\n  \n"]));
        }
        if random.below(3) == 0 {
            text.push_str(random.pick(BLOCKS));
        } else {
            text.push_str(&prose(random));
        }
    }
    if random.below(2) == 0 {
        text.push('\n');
    }
    if random.below(10) == 0 {
        text = text.replace('\n', "\r\n");
    }
    text
}

/// A character boundary of `text`, at or before `at`.
fn boundary(text: &str, at: usize) -> usize {
    text.floor_char_boundary(at.min(text.len()))
}

#[test]
fn random_edits_match_a_full_parse() {
    let edits: usize = std::env::var("HIBI_FUZZ").map_or(20_000, |n| n.parse().unwrap());
    let seed = std::env::var("HIBI_SEED").map_or(7, |n| n.parse().unwrap());
    let mut random = Random(seed);
    let mut state = State::load(None).unwrap();
    let i = note(&mut state, "");
    let (n, parser) = (&mut state.notes[i], &state.parser);
    let mut local = 0;
    for edit in 0..edits {
        if edit % 40 == 0 {
            n.edit.text = document(&mut random);
            n.reparse(parser);
        }
        let len = n.edit.text.len();
        // Mostly inside a paragraph, often at one of its ends.
        let paragraphs: Vec<_> = n
            .nodes()
            .iter()
            .filter(|n| n.kind == "Paragraph")
            .map(|n| (n.from, n.to))
            .collect();
        let (from, to) = if paragraphs.is_empty() || random.below(5) == 0 {
            (0, len)
        } else {
            paragraphs[random.below(paragraphs.len())]
        };
        let at = match random.below(8) {
            0 => from,
            1 => to,
            _ => from + random.below(to - from + 1),
        };
        // Sometimes just below it, as after Enter.
        let at = if random.below(8) == 0 {
            to + random.below(4)
        } else {
            at
        };
        let at = boundary(&n.edit.text, at);
        let removed = match random.below(10) {
            0..=4 => 0,
            5..=7 => 1,
            8 => random.below(8),
            _ => random.below(30),
        };
        let mut end = boundary(&n.edit.text, at + removed);
        if removed > 0 && end == at {
            end = n.edit.text.ceil_char_boundary((at + 1).min(len));
        }
        let inserted = match random.below(10) {
            0 if end > at => String::new(),
            1 => prose(&mut random),
            _ => random.pick(TYPED).to_owned(),
        };
        local += usize::from(splice(n, parser, at, end - at, &inserted));
    }
    println!("{local} of {edits} edits stayed local");
    assert!(local > edits / 5, "only {local} of {edits} stayed local");
}
