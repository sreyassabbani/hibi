use hibi_lezer_md::{Parser, Span as Node};

use std::ops::Range;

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
fn a_note_of_what_changed_stays_on_the_page_when_words_were_taken_out() {
    // The block is longer on the page than in the new version, which once cut a character in two.
    let page = composed(
        ">o本and &amp; boat p n&p;t e日本\n",
        "and &amp; boat d the日本 ש\n",
    );
    for (range, _) in &page.formatted {
        assert_eq!(page.text[range.clone()].trim_end().len(), range.len());
        assert!(page.text[range.end..].trim().is_empty(), "{:?}", page.text);
    }
    assert!(!page.formatted.is_empty());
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

/// What the formatted view shows of a whole text.
fn shown(text: &str) -> String {
    let read = Read::new(text);
    Reading::new(read.side()).shown(0..text.len())
}

/// Documents built from whole constructs, edited construct by construct.
fn document(dice: &mut Dice, blocks: usize) -> Vec<String> {
    const WORDS: [&str; 20] = [
        "tide",
        "boat",
        "gull",
        "harbor",
        "the",
        "a",
        "and",
        "lamp",
        "naïve",
        "👩‍👩‍👧",
        "שלום",
        "e\u{301}cole",
        "日本",
        "co-lead",
        "don't",
        "3.14",
        "x_y",
        "a*b",
        "<b>",
        "&amp;",
    ];
    let mut out = Vec::new();
    for _ in 0..blocks {
        let words = |dice: &mut Dice, most: usize| {
            (0..1 + dice.roll(most))
                .map(|_| WORDS[dice.roll(WORDS.len())])
                .collect::<Vec<_>>()
                .join(" ")
        };
        let w = words(dice, 14);
        let v = words(dice, 6);
        out.push(match dice.roll(22) {
            0 => format!("{w}."),
            1 => format!("### {v}"),
            2 => format!("{v}\n==="),
            3 => format!("- {w}\n- {v}\n    - [ ] {w}"),
            4 => format!("3. {w}\n4. {v}"),
            5 => format!("> {w}\n> ```\n> {v}\n> ```\n{w}"),
            6 => format!("~~~py\n{w}\n\n{v}\n~~~"),
            7 => format!("    {w}\n    {v}"),
            8 => format!("| a | {v} |\n|---|:-:|\n| {w} | \\| |"),
            9 => format!("[^{}]: {w}", dice.roll(3)),
            10 => format!("See [{v}][ref] and [^1]."),
            11 => "[ref]: http://a.example \"t\"".to_owned(),
            12 => format!("<div>\n{w}\n</div>"),
            13 => format!("$$\n{v}\n$$"),
            14 => format!("%% {w} %%"),
            15 => format!("**{w}** _{v}_ ~~{w}~~ ==x== `{v}` ![[{v}.png]]"),
            16 => "***".to_owned(),
            17 => format!("\t- {w}\n\t  {v}"),
            18 => format!("{w}  \n{v}\\\n{w}"),
            19 => format!("> - [x] {w}\n> - {v}"),
            20 => format!("```\n{w}"),
            _ => format!("- \n- {v}\n-"),
        });
    }
    out
}

fn reworked(dice: &mut Dice, blocks: &[String]) -> Vec<String> {
    let mut out = blocks.to_vec();
    for _ in 0..1 + dice.roll(4) {
        let n = out.len().max(1);
        let at = dice.roll(n);
        match dice.roll(9) {
            0 if !out.is_empty() => {
                out.remove(at);
            }
            1 => out.insert(at.min(out.len()), document(dice, 1).remove(0)),
            2 if !out.is_empty() => {
                let copy = out[at].clone();
                out.insert(dice.roll(out.len() + 1), copy);
            }
            3 if !out.is_empty() => {
                let other = dice.roll(out.len());
                out.swap(at, other);
            }
            4 if !out.is_empty() => {
                out[at] = out[at]
                    .lines()
                    .map(|l| format!("> {l}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            5 if out.len() > at + 1 => {
                let next = out.remove(at + 1);
                out[at] = format!("{}\n{next}", out[at]);
            }
            6 if !out.is_empty() => {
                let mut words: Vec<&str> = out[at].split(' ').collect();
                let i = dice.roll(words.len());
                words[i] = ["sea", "", "**bold**", "[[x]]", "\n"][dice.roll(5)];
                out[at] = words.join(" ");
            }
            7 if !out.is_empty() => {
                out[at] = out[at].replace("[ ]", "[x]").replace("\n- ", "\n1. ")
            }
            8 if !out.is_empty() => {
                let cut = out[at].len() / 2;
                let cut = (0..=cut)
                    .rev()
                    .find(|&i| out[at].is_char_boundary(i))
                    .unwrap_or(0);
                out[at].insert_str(cut, "\n\n");
            }
            _ => {}
        }
    }
    out
}

fn joined(dice: &mut Dice, blocks: &[String]) -> String {
    let mut out = String::new();
    for block in blocks {
        out.push_str(block);
        out.push_str(["\n\n", "\n\n", "\n\n", "\n", "\n\n\n"][dice.roll(5)]);
    }
    if dice.roll(4) == 0 {
        out.truncate(out.trim_end().len());
    }
    if dice.roll(8) == 0 {
        out = format!("---\ntags: [a]\n---\n{out}");
    }
    if dice.roll(6) == 0 {
        out = out.replace('\n', "\r\n");
    }
    out
}

fn trials() -> u64 {
    std::env::var("HIBI_FUZZ")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1500)
}

#[test]
fn built_documents_read_both_ways_off_the_page() {
    for seed in 1..=trials() {
        let mut dice = Dice(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
        let blocks = {
            let n = 1 + dice.roll(9);
            document(&mut dice, n)
        };
        let new_blocks = reworked(&mut dice, &blocks);
        let old = joined(&mut dice, &blocks);
        let new = joined(&mut dice, &new_blocks);
        let page = composed(&old, &new);
        // Nothing the page marks as one side's is the other side's writing lost: each side's
        // writing is on the page in full.
        let (a, b) = (Read::new(&old), Read::new(&new));
        let bag = |s: &str| {
            let mut c: Vec<char> = s.chars().collect();
            c.sort_unstable();
            c
        };
        for (age, text) in [(Age::Old, &old), (Age::New, &new)] {
            assert_eq!(
                bag(&page.writing(age, a.side(), b.side())),
                bag(&shown(text)),
                "seed {seed}, {age:?}\n--- old\n{old:?}\n--- new\n{new:?}\n--- page\n{:?}",
                page.text
            );
        }
    }
}

/// Takes lines and characters out of both texts for as long as `fails` still says so.
fn shrunk(old: &str, new: &str, fails: impl Fn(&str, &str) -> bool) -> (String, String) {
    let mut pair = [old.to_owned(), new.to_owned()];
    let mut size = 40;
    while size > 0 {
        let mut smaller = false;
        for side in 0..2 {
            let mut at = 0;
            while at < pair[side].len() {
                let chars: Vec<char> = pair[side].chars().collect();
                if at >= chars.len() {
                    break;
                }
                let end = (at + size).min(chars.len());
                let cut: String = chars[..at].iter().chain(&chars[end..]).collect();
                let mut next = pair.clone();
                next[side] = cut;
                if fails(&next[0], &next[1]) {
                    pair = next;
                    smaller = true;
                } else {
                    at += 1;
                }
            }
        }
        if !smaller {
            size /= 2;
        }
    }
    let [a, b] = pair;
    (a, b)
}

fn outside(old: &str, new: &str) -> Option<String> {
    let (a, b) = (Read::new(old), Read::new(new));
    let page = compose(a.side(), b.side());
    let lists: [(&str, Vec<Range<usize>>); 7] = [
        ("added", page.added.clone()),
        ("removed", page.removed.clone()),
        ("new_blocks", page.new_blocks.clone()),
        ("old_blocks", page.old_blocks.clone()),
        ("moved", page.moved.clone()),
        (
            "formatted",
            page.formatted.iter().map(|f| f.0.clone()).collect(),
        ),
        (
            "regions",
            page.regions.iter().map(|r| r.at.clone()).collect(),
        ),
    ];
    for (name, ranges) in lists {
        for range in ranges {
            if page.text.get(range.clone()).is_none() {
                return Some(format!("{name} {range:?} in {:?}", page.text));
            }
        }
    }
    None
}

#[test]
fn every_mark_lies_on_the_page() {
    for seed in 1..=trials() {
        let mut dice = Dice(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
        let n = 1 + dice.roll(9);
        let blocks = document(&mut dice, n);
        let new_blocks = reworked(&mut dice, &blocks);
        let old = joined(&mut dice, &blocks);
        let new = joined(&mut dice, &new_blocks);
        if outside(&old, &new).is_some() {
            let (a, b) = shrunk(&old, &new, |a, b| outside(a, b).is_some());
            panic!("seed {seed}: {a:?} -> {b:?}: {}", outside(&a, &b).unwrap());
        }
    }
}

/// What one step of putting back gets wrong, if anything: the page is made anew after each,
/// as the panel does.
fn put_back_wrong(old: &str, new: &str) -> Option<String> {
    let parser = Parser::new().unwrap();
    let theme = crate::prefs::Prefs::load(None).scheme(true).colors;
    let squeeze = |s: &str| s.split_whitespace().collect::<String>();
    let mut current = new.to_owned();
    for _ in 0..80 {
        let version = crate::history_view::Version::new(
            Some((old.to_owned(), 0)),
            (current.clone(), 0),
            &parser,
            &theme,
        );
        let regions = &version.composite.regions;
        let mut stepped = false;
        for (block, region) in version.blocks().iter().zip(regions) {
            let Some((range, with)) = crate::history_text::put_back_lines(
                old,
                &current,
                block.old.clone(),
                block.new.clone(),
                &current,
            ) else {
                continue;
            };
            let mut one = current.clone();
            one.replace_range(range, &with);
            let expected = format!(
                "{}{}{}",
                &current[..region.new.start],
                &old[region.old.clone()],
                &current[region.new.end..]
            );
            if squeeze(&one) != squeeze(&expected) {
                return Some(format!("put {current:?}\n got {one:?}\n want {expected:?}"));
            }
            current = one;
            stepped = true;
            break;
        }
        if !stepped {
            let moved = !version.composite.moved.is_empty();
            let whole = regions.is_empty() && !moved;
            if whole && squeeze(&shown(&current)) != squeeze(&shown(old)) {
                return Some(format!("nothing left to put back, yet {current:?}"));
            }
            return None;
        }
    }
    // A paragraph put back without a blank line can join the next, and be offered again.
    None
}

#[test]
fn putting_back_from_the_page_loses_and_doubles_nothing() {
    for seed in 1..=trials() {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let n = 1 + dice.roll(7);
        let blocks = document(&mut dice, n);
        let new_blocks = reworked(&mut dice, &blocks);
        let old = joined(&mut dice, &blocks);
        let new = joined(&mut dice, &new_blocks);
        if outside(&old, &new).is_none() && put_back_wrong(&old, &new).is_some() {
            let fails =
                |a: &str, b: &str| outside(a, b).is_none() && put_back_wrong(a, b).is_some();
            let (a, b) = shrunk(&old, &new, fails);
            panic!(
                "seed {seed}: {a:?} -> {b:?}: {}",
                put_back_wrong(&a, &b).unwrap()
            );
        }
    }
}
