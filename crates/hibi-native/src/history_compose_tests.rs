use hibi_lezer_md::{Parser, Span as Node};

use super::*;
use crate::preview::Preview;

struct Read {
    text: String,
    nodes: Vec<Node>,
    preview: Preview,
}

impl Read {
    fn new(text: &str) -> Self {
        let nodes = Parser::new().unwrap().parse(text).unwrap();
        let theme = crate::prefs::Prefs::load(None).scheme(true).colors;
        let preview = Preview::new(text, &nodes, usize::MAX..usize::MAX, &theme);
        Self {
            text: text.to_owned(),
            nodes,
            preview,
        }
    }

    fn side(&self) -> Side<'_> {
        Side {
            text: &self.text,
            nodes: &self.nodes,
            concealed: &self.preview.concealed,
            replacements: &self.preview.replacements,
        }
    }
}

/// The page of two texts, after checking what must hold for any two.
#[track_caller]
fn composed(old: &str, new: &str) -> Composite {
    let (a, b) = (Read::new(old), Read::new(new));
    let page = compose(a.side(), b.side());
    for (age, read) in [(Age::Old, &a), (Age::New, &b)] {
        let own = compose(read.side(), read.side());
        assert_eq!(
            page.writing(age, a.side(), b.side()),
            own.writing(Age::New, read.side(), read.side()),
            "{age:?} of\n--- old\n{old}\n--- new\n{new}\n--- page\n{}",
            page.text
        );
    }
    let ranges = page
        .added
        .iter()
        .chain(&page.removed)
        .chain(&page.new_blocks)
        .chain(&page.old_blocks)
        .chain(&page.moved)
        .chain(page.formatted.iter().map(|f| &f.0))
        .chain(page.regions.iter().map(|r| &r.at));
    for range in ranges {
        assert!(
            page.text.get(range.clone()).is_some(),
            "{range:?} in {:?}",
            page.text
        );
    }
    page
}

fn said<'a>(page: &'a Composite, ranges: &[std::ops::Range<usize>]) -> Vec<&'a str> {
    ranges.iter().map(|r| &page.text[r.clone()]).collect()
}

/// The words added and removed in place, and the blocks added and removed whole.
#[track_caller]
fn marks(old: &str, new: &str) -> [Vec<String>; 4] {
    let page = composed(old, new);
    [
        &page.removed,
        &page.added,
        &page.old_blocks,
        &page.new_blocks,
    ]
    .map(|r| said(&page, r).into_iter().map(str::to_owned).collect())
}

fn strings(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| (*s).to_owned()).collect()
}

const NONE: Vec<String> = Vec::new();

#[test]
fn a_small_edit_is_marked_word_by_word() {
    let [removed, added, ..] = marks(
        "I rip through the packaging a week later.\n",
        "I tear through the packaging a month later.\n",
    );
    assert_eq!(removed, strings(&["rip", "week"]));
    assert_eq!(added, strings(&["tear", "month"]));
    let page = composed("the old cat\n", "the new cat\n");
    assert_eq!(page.text, "the old new cat\n");
}

#[test]
fn close_changes_join_into_one_phrase() {
    let [removed, added, ..] = marks(
        "They made and lost relationships, as wars came and passed, and the years went on.\n",
        "They made and lost friends, as they split atoms and the world, and the years went on.\n",
    );
    assert_eq!(
        removed,
        strings(&["relationships, as wars came and passed"])
    );
    assert_eq!(
        added,
        strings(&["friends, as they split atoms and the world"])
    );
}

#[test]
fn a_word_is_cut_only_to_show_its_ending() {
    let [removed, added, ..] = marks("She walked home today.\n", "She walks home today.\n");
    assert_eq!((removed, added), (strings(&["ed"]), strings(&["s"])));
    let [removed, added, ..] = marks("He has a cat at home.\n", "He has a car at home.\n");
    assert_eq!((removed, added), (strings(&["cat"]), strings(&["car"])));
    let [removed, added, ..] = marks("Hello world.\n", "Hello, world!\n");
    assert_eq!(removed, strings(&["."]));
    assert_eq!(added, strings(&[",", "!"]));
}

#[test]
fn a_rewritten_paragraph_is_the_old_one_then_the_new() {
    let old = "Geometry proofs, waves, and celestial mechanics filled every evening that spring.\n";
    let new = "Most nights were spent arguing with friends about which problems were worth it.\n";
    let [removed, added, gone, come] = marks(old, new);
    assert_eq!((removed, added), (NONE, NONE));
    assert_eq!(gone, strings(&[old.trim_end()]));
    assert_eq!(come, strings(&[new.trim_end()]));
    let page = composed(old, new);
    assert_eq!(page.text, format!("{old}\n{new}"));
    assert_eq!(page.regions.len(), 1);
    // Headings, items, quotes and rows of a list too.
    let [_, _, gone, come] = marks(
        "- one thing I wrote about the weather in the morning\n- kept\n",
        "- something else entirely, regarding how trains run late\n- kept\n",
    );
    assert_eq!((gone.len(), come.len()), (1, 1));
}

#[test]
fn blocks_added_and_removed_are_whole() {
    let [removed, added, gone, come] = marks(
        "First.\n\nThe second paragraph goes away.\n\nThird.\n",
        "First.\n\nThird.\n\n## A new part\n\nWith words of its own.\n",
    );
    assert_eq!((removed, added), (NONE, NONE));
    assert_eq!(gone, strings(&["The second paragraph goes away."]));
    assert_eq!(come, strings(&["## A new part", "With words of its own."]));
}

#[test]
fn a_paragraph_moved_as_it_was_is_shown_once() {
    let kept = "This paragraph is long enough to be recognized when it moves.";
    let old = format!("{kept}\n\nOne.\n\nTwo.\n\nThree.\n");
    let new = format!("One.\n\nTwo.\n\nThree.\n\n{kept}\n");
    let page = composed(&old, &new);
    assert_eq!(said(&page, &page.moved), [kept]);
    assert_eq!(page.text.matches(kept).count(), 1);
    assert!(page.old_blocks.is_empty() && page.new_blocks.is_empty());
    // A short line that moved is only taken out and put in.
    let page = composed("Short.\n\nOne.\n\nTwo.\n", "One.\n\nTwo.\n\nShort.\n");
    assert!(page.moved.is_empty());
    assert_eq!(said(&page, &page.old_blocks), ["Short."]);
}

#[test]
fn a_change_of_formatting_alone_says_what_changed() {
    let told = |old: &str, new: &str| {
        let page = composed(old, new);
        assert!(
            page.added.is_empty() && page.removed.is_empty(),
            "{}",
            page.text
        );
        assert!(page.old_blocks.is_empty() && page.new_blocks.is_empty());
        page.formatted
            .iter()
            .map(|(r, said)| (page.text[r.clone()].to_owned(), said.clone()))
            .collect::<Vec<_>>()
    };
    let pair = |a: &str, b: &str| vec![(a.to_owned(), b.to_owned())];
    assert_eq!(
        told("Have I felt a joy?\n", "*Have I felt a joy?*\n"),
        pair("Have I felt a joy?", "Made italic")
    );
    assert_eq!(
        told("## Title\n", "# Title\n"),
        pair("# Title", "Heading level 2 to 1")
    );
    assert_eq!(
        told(
            "See [the guide](https://a.example).\n",
            "See [the guide](https://b.example).\n"
        ),
        pair("the guide", "Link address changed")
    );
    assert_eq!(told("- [ ] milk\n", "- [x] milk\n").len(), 1);
    assert_eq!(
        told("word\n", "- word\n"),
        pair("- word", "Made a bulleted item")
    );
}

#[test]
fn a_split_paragraph_keeps_its_words() {
    let old = "The tide came in slowly over the flats. The boats rose with it one by one.\n";
    let new = "The tide came in slowly over the flats.\n\nThe boats rose with it one by one.\n";
    let page = composed(old, new);
    assert!(
        page.removed.is_empty() && page.added.is_empty(),
        "{:?}",
        page
    );
    assert!(page.old_blocks.is_empty() && page.new_blocks.is_empty());
    let page = composed(new, old);
    assert!(page.old_blocks.is_empty() && page.new_blocks.is_empty());
}

#[test]
fn code_differs_by_line_and_tables_and_math_are_old_then_new() {
    let [removed, added, gone, come] = marks(
        "```rust\nfn a() {}\nlet depth = 4;\nlet width = 2;\n```\n",
        "```rust\nfn a() {}\nlet depth = 9;\nlet width = 2;\n```\n",
    );
    assert_eq!(removed, strings(&["let depth = 4;"]));
    assert_eq!(added, strings(&["let depth = 9;"]));
    assert_eq!((gone, come), (NONE, NONE));
    for (old, new) in [
        ("| a |\n| --- |\n| 1 |\n", "| a |\n| --- |\n| 2 |\n"),
        ("$$\nx + y\n$$\n", "$$\nx + z\n$$\n"),
        ("---\ntags: [a]\n---\n", "---\ntags: [b]\n---\n"),
        ("It is $x$ here.\n", "It is $y$ here.\n"),
    ] {
        let [removed, added, gone, come] = marks(old, new);
        assert_eq!((removed, added), (NONE, NONE), "{old}");
        assert_eq!(gone, strings(&[old.trim_end()]));
        assert_eq!(come, strings(&[new.trim_end()]));
    }
}

#[test]
fn syntax_taken_out_by_halves_is_still_only_writing() {
    for (old, new) in [
        (
            "See [the guide](https://a.example) now.\n",
            "See the guide](https://a.example) now.\n",
        ),
        ("a **bold** word\n", "a **bold word\n"),
        ("```\ncode\n```\n\ntext\n", "```\ncode\n\ntext\n"),
        ("> quoted words here\n", "quoted words here\n"),
        ("héllo 🌍 wörld 日本語\n", "héllo 🌎 wörld 日本\n"),
        ("", "new\n"),
        ("old\n", ""),
        ("a\r\nb c\r\n", "a\r\nb d\r\n"),
        ("1. one\n2. two\n3. three\n", "1. one\n2. three\n"),
        ("- a\n  - nested here\n- b\n", "- a\n- b\n"),
        ("term<br>\n<div>x</div>\n", "term\n"),
        ("[ref]: https://a.example\n\nx\n", "x\n"),
    ] {
        composed(old, new);
        composed(new, old);
    }
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

#[test]
fn for_any_edits_of_markdown_each_version_can_be_read_off_the_page() {
    let base = "---\ntitle: Tides\n---\n\n# The tide tables\n\nThe **tide** came in _slowly_ over the [flats](https://a.example), and the ==boats== rose.\n\n## What was counted\n\n- [ ] boats in the harbor\n- [x] gulls on the wall\n  - and one on the [[Mast|mast]]\n1. first light\n2. second light\n\n> A quoted line about the moon.\n> Another one, with `code` in it.\n\n```rust\nfn tide() -> u8 {\n    4\n}\n```\n\n| Day | Height |\n| --- | --- |\n| Mon | 4.1 |\n\n$$\nh = a \\cos t\n$$\n\nInline $x^2$ math, ![a picture](p.png), and a #tag.\n\n---\n\nThe last line stays.\n";
    const BITS: [&str; 24] = [
        "**",
        "_",
        "`",
        "[",
        "](u)",
        "[[",
        "]]",
        "\n",
        "\n\n",
        "```\n",
        "$$\n",
        "$",
        "- ",
        "1. ",
        "> ",
        "# ",
        "|",
        " word ",
        "tide",
        " and the ",
        ".",
        "é🌊",
        "![",
        "<!--",
    ];
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let edited = |dice: &mut Dice, text: &str| {
        let mut out = text.to_owned();
        for _ in 0..1 + dice.roll(6) {
            let mut at = dice.roll(out.len() + 1);
            while !out.is_char_boundary(at) {
                at -= 1;
            }
            let mut end = (at + dice.roll(60)).min(out.len());
            while !out.is_char_boundary(end) {
                end -= 1;
            }
            let end = end.max(at);
            match dice.roll(5) {
                0 => out.replace_range(at..end, ""),
                1 => out.replace_range(at..end, BITS[dice.roll(BITS.len())]),
                2 => out.insert_str(at, BITS[dice.roll(BITS.len())]),
                3 => {
                    // A stretch moved elsewhere.
                    let cut: String = out.drain(at..end).collect();
                    let mut to = dice.roll(out.len() + 1);
                    while !out.is_char_boundary(to) {
                        to -= 1;
                    }
                    out.insert_str(to, &cut);
                }
                _ => {
                    // Whole paragraphs swapped.
                    let mut parts: Vec<&str> = out.split("\n\n").collect();
                    let (a, b) = (dice.roll(parts.len()), dice.roll(parts.len()));
                    parts.swap(a, b);
                    out = parts.join("\n\n");
                }
            }
        }
        out
    };
    let mut before = base.to_owned();
    for round in 0..1500 {
        let after = edited(&mut dice, &before);
        composed(&before, &after);
        before = if round % 12 == 11 || after.len() < 200 {
            base.to_owned()
        } else {
            after
        };
    }
}

#[test]
fn a_very_long_note_is_composed_quickly() {
    let paragraph = |i: usize| {
        format!("Paragraph {i} is about the tide, the boats and what the gulls did on day {i}.\n\n")
    };
    let old: String = (0..2000).map(paragraph).collect();
    let new = old
        .replace("day 700.", "night 700.")
        .replace(&paragraph(1500), "");
    let (a, b) = (Read::new(&old), Read::new(&new));
    let started = std::time::Instant::now();
    let page = compose(a.side(), b.side());
    let took = started.elapsed();
    eprintln!("composed {} bytes in {took:?}", new.len());
    assert_eq!(page.regions.len(), 2);
    assert!(took.as_millis() < 500, "{took:?}");
    let mut rewritten = String::new();
    for i in 0..600 {
        rewritten.push_str(&format!(
            "Nothing here {i} matches anything that was there.\n\n"
        ));
    }
    let c = Read::new(&rewritten);
    let started = std::time::Instant::now();
    compose(a.side(), c.side());
    eprintln!("rewritten throughout: {:?}", started.elapsed());
}

#[test]
fn words_swapped_in_a_row_read_as_one_change() {
    let [removed, added, old_blocks, new_blocks] = marks(
        "They made and lost maps, as seasons came and went.\n",
        "They made and lost friends, as they split the survey and the coast.\n",
    );
    assert!(new_blocks.is_empty() && old_blocks.is_empty());
    // Neighbors a short word apart are joined into one old phrase, then one new one.
    assert_eq!(removed, ["maps, as seasons came and went"]);
    assert_eq!(added, ["friends, as they split the survey and the coast"]);
}

#[test]
fn a_hyphenated_word_is_replaced_whole() {
    let [removed, added, ..] = marks(
        "Both of us co-lead the weekly practice on the quay.\n",
        "Both of us co-run the weekly practice on the quay.\n",
    );
    assert_eq!(
        (removed, added),
        (vec!["co-lead".to_owned()], vec!["co-run".to_owned()])
    );
}
