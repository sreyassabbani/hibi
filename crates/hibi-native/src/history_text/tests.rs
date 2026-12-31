use std::time::Instant;

use super::*;

fn found(text: &str, query: &str) -> Vec<String> {
    let needle = Needle::new(query);
    let folded = Folded::new(text);
    let out: Vec<String> = folded
        .ranges(&needle)
        .map(|range| text[range].to_owned())
        .collect();
    assert_eq!(out.len(), folded.count(&needle));
    out
}

#[test]
fn search_ignores_case_and_treats_whitespace_as_one_space() {
    assert_eq!(
        found("The  Quick\r\n\tbrown", "quick brown"),
        ["Quick\r\n\tbrown"]
    );
    assert_eq!(found("a b a  b", "A B"), ["a b", "a  b"]);
    assert_eq!(
        found("one\u{3000}two\u{a0}three", "one two three"),
        ["one\u{3000}two\u{a0}three"]
    );
    assert_eq!(found("aaaa", "aa"), ["aa", "aa"]);
    assert_eq!(found("anything", "  "), Vec::<String>::new());
    assert_eq!(found("", "a"), Vec::<String>::new());
}

#[test]
fn search_maps_back_where_folding_changes_lengths() {
    // İ grows from 2 to 3 bytes and ẞ and the Kelvin sign shrink.
    assert_eq!(found("İstanbul İZMİR end", "stanbul"), ["stanbul"]);
    assert_eq!(found("İstanbul İZMİR end", "i̇zmi̇r"), ["İZMİR"]);
    assert_eq!(found("İİ ẞtraße STRASSE", "ßtraße"), ["ẞtraße"]);
    assert_eq!(
        found("5 \u{212A} and Σοφος ς", "k and σοφοσ σ"),
        ["\u{212A} and Σοφος ς"]
    );
    // Half of an expanded character takes all of it.
    assert_eq!(found("xİy", "xi"), ["xİ"]);
    assert_eq!(found("日本語 の 👩‍👩‍👧 テキスト", "の 👩‍👩‍👧"), ["の 👩‍👩‍👧"]);
}

#[test]
fn line_ranges_follow_rune_lines() {
    assert_eq!(line_range("", 1..1), Some(0..0));
    assert_eq!(line_range("", 1..2), None);
    assert_eq!(line_range("a\nb", 2..3), Some(2..3));
    assert_eq!(line_range("a\nb\n", 2..3), Some(2..4));
    assert_eq!(line_range("a\nb\n", 3..3), Some(4..4));
    assert_eq!(line_range("a\nb\n", 3..4), None);
    assert_eq!(line_range("a\r\nb\r\n", 1..2), Some(0..3));
    assert_eq!(line_range("é\n日\n", 2..3), Some(3..7));
    assert_eq!(line_range("a", 0..1), None);
}

/// Every changed block between two texts, as byte ranges.
fn blocks(older: &str, newer: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let lines = |r: Range<usize>| r.start as u32 + 1..r.end as u32 + 1;
    changes(older, newer)
        .into_iter()
        .map(|(o, n)| block_ranges(older, newer, lines(o), lines(n)).unwrap())
        .collect()
}

/// Puts back the only change from `older` to `newer` into `current`.
fn back(older: &str, newer: &str, current: &str) -> Option<String> {
    let found = blocks(older, newer);
    assert_eq!(found.len(), 1, "{found:?}");
    let (o, n) = found[0].clone();
    put_back(older, newer, o, n, current).map(|(range, with)| {
        let mut out = current.to_owned();
        out.replace_range(range, &with);
        out
    })
}

#[test]
fn a_block_goes_back_where_it_is_now() {
    let older = "# Title\n\nold line\n\ntail\n";
    let newer = "# Title\n\nnew line\n\ntail\n";
    assert_eq!(back(older, newer, newer).unwrap(), older);
    // Edits far away move it.
    let current = "# Title, renamed\n\nintro\n\n# Title\n\nnew line\n\ntail\n\nmore\n";
    assert_eq!(
        back(older, newer, current).unwrap(),
        "# Title, renamed\n\nintro\n\n# Title\n\nold line\n\ntail\n\nmore\n"
    );
}

#[test]
fn a_block_changed_again_is_left_alone() {
    let older = "a\n\nold line here\n\nb\n";
    let newer = "a\n\nnew line here\n\nb\n";
    assert_eq!(back(older, newer, "a\n\nnewest line here\n\nb\n"), None);
    assert_eq!(
        back(older, newer, "a\n\nnew line here, and more\n\nb\n"),
        None
    );
    assert_eq!(back(older, newer, "a\n\nso new line here\n\nb\n"), None);
    assert_eq!(back(older, newer, "a\n\nb\n"), None);
    assert_eq!(back(older, newer, ""), None);
    // A copy of the block elsewhere isn't the block.
    assert_eq!(
        back(
            older,
            newer,
            "a\n\nrewritten\n\nb\n\nquote:\nnew line here\n"
        ),
        None
    );
}

#[test]
fn a_changed_neighbor() {
    let older = "above\n\nold line\n\nbelow\n";
    let newer = "above\n\nnew line\n\nbelow\n";
    // One intact side and a block that comes once are enough.
    assert_eq!(
        back(older, newer, "above, edited\n\nnew line\n\nbelow\n").unwrap(),
        "above, edited\n\nold line\n\nbelow\n"
    );
    assert_eq!(
        back(older, newer, "above\n\nnew line\n\nbelow, edited\n").unwrap(),
        "above\n\nold line\n\nbelow, edited\n"
    );
    assert_eq!(back(older, newer, "other\n\nnew line\n\nelse\n"), None);
}

#[test]
fn insertions_and_deletions_need_both_sides() {
    let older = "one\ntwo\n";
    let newer = "one\nadded\ntwo\n";
    assert_eq!(
        back(older, newer, "zero\none\nadded\ntwo\n").unwrap(),
        "zero\none\ntwo\n"
    );
    // The added line is the only one of its kind, so one side is enough to remove it.
    assert_eq!(
        back(older, newer, "one\nadded\ntwo!\n").unwrap(),
        "one\ntwo!\n"
    );
    // A removal point has no text of its own to go by.
    assert_eq!(
        back(newer, older, "zero\none\ntwo\n").unwrap(),
        "zero\none\nadded\ntwo\n"
    );
    assert_eq!(back(newer, older, "one\ntwo!\n"), None);
    assert_eq!(back(newer, older, "one!\ntwo\n"), None);
    assert_eq!(back(newer, older, "one\nbetween\ntwo\n"), None);
}

#[test]
fn repeated_paragraphs_are_told_apart_or_refused() {
    let older = "## Mon\n\n- [ ] todo\n\n## Tue\n\n- [ ] todo\n";
    let newer = "## Mon\n\n- [ ] todo\n\n## Tue\n\n- [x] done\n";
    assert_eq!(back(older, newer, newer).unwrap(), older);

    let older = "same\n\nsame\n\nsame\n\nsame\n";
    let newer = "same\n\nsame\n\nchanged\n\nsame\n";
    assert_eq!(back(older, newer, newer).unwrap(), older);

    // The second of two equal sections changes. Then a third equal one is pasted.
    let older = "h\nx\nt\nh\nx\nt\n";
    let newer = "h\nx\nt\nh\ny\nx\nt\n";
    assert_eq!(back(older, newer, newer).unwrap(), older);
    assert_eq!(back(older, newer, "h\ny\nx\nt\nh\ny\nx\nt\n"), None);

    // A removal among repeats: with one copy gone there's no telling which point it was.
    let older = "p\n\np\n\ngone\n\np\n";
    let newer = "p\n\np\n\np\n";
    assert_eq!(back(older, newer, "p\n\np\n"), None);
    assert_eq!(back(older, newer, "p\n\np\n\np\n\np\n"), None);
}

#[test]
fn the_start_and_end_of_a_note() {
    assert_eq!(back("", "added\n", "added\n").unwrap(), "");
    assert_eq!(back("gone\n", "", "").unwrap(), "gone\n");
    assert_eq!(back("gone\n", "", "typed\n"), None);
    assert_eq!(
        back("old\nb\n", "new\nb\n", "new\nb\nc\n").unwrap(),
        "old\nb\nc\n"
    );
    assert_eq!(back("a\nold", "a\nnew", "a\nnew").unwrap(), "a\nold");
    assert_eq!(back("a\nold", "a\nnew", "0\na\nnew").unwrap(), "0\na\nold");
    // Something was added after the last line, so the old text would run into it.
    assert_eq!(back("a\nold", "a\nnew", "a\nnew\nmore"), None);
    // The text before the first line changed, so a removal there has no certain place.
    assert_eq!(back("top\na\n", "a\n", "new top\na\n"), None);
    // A removed ending has no place once something else ends the note.
    assert_eq!(back("a\nbye\n", "a\n", "a\nmore\n"), None);
}

#[test]
fn line_endings_and_multibyte_text() {
    let older = "α\r\nβ old 👍\r\nγ\r\n";
    let newer = "α\r\nβ new 🎉\r\nγ\r\n";
    assert_eq!(back(older, newer, newer).unwrap(), older);
    assert_eq!(
        back(older, newer, "δ\r\nα\r\nβ new 🎉\r\nγ\r\n").unwrap(),
        "δ\r\nα\r\nβ old 👍\r\nγ\r\n"
    );
    assert_eq!(put_back("é", "é", 1..2, 0..2, "é"), None);
    assert_eq!(put_back("a", "a", 0..1, 0..9, "a"), None);
}

/// The passage written between `«` and `»` in the newest text, followed back.
fn follow(marked: &str, older: &[&str]) -> Vec<String> {
    let start = marked.find('«').unwrap();
    let end = marked.find('»').unwrap() - '«'.len_utf8();
    let newest = marked.replace(['«', '»'], "");
    let mut texts = vec![newest.as_str()];
    texts.extend(older);
    track(&texts, start..end)
        .into_iter()
        .zip(&texts)
        .map(|(range, text)| text[range].to_owned())
        .collect()
}

#[test]
fn a_passage_is_followed_through_edits() {
    assert_eq!(
        follow(
            "Intro.\n\n«The quick brown fox jumps.»\n\nEnd.\n",
            &[
                "New intro.\n\nThe quick brown fox jumps.\n\nEnd.\n",
                "Intro.\n\nThe quick red fox jumps.\n\nEnd.\n",
                "Intro.\n\nThe slow red fox jumps.\n\nEnd.\n",
                "Intro.\n\nEnd.\n",
                "Intro.\n\nThe slow red fox jumps.\n\nEnd.\n",
            ]
        ),
        [
            "The quick brown fox jumps.",
            "The quick brown fox jumps.",
            "The quick red fox jumps.",
            "The slow red fox jumps.",
        ]
    );
}

#[test]
fn a_passage_through_splits_joins_and_moves() {
    assert_eq!(
        follow(
            "«We met at noon.\n\nIt rained all day.»\n",
            &["We met at noon. It rained all day.\n"]
        ),
        [
            "We met at noon.\n\nIt rained all day.",
            "We met at noon. It rained all day."
        ]
    );
    assert_eq!(
        follow(
            "Start. «It rained all day.» Stop.\n",
            &["Start.\n\nIt rained all day.\n\nStop.\n"]
        ),
        ["It rained all day.", "It rained all day."]
    );
    assert_eq!(
        follow(
            "one\n\ntwo\n\nthree\n\n«a paragraph that moves»\n",
            &["a paragraph that moves\n\none\n\ntwo\n\nthree\n"]
        ),
        ["a paragraph that moves", "a paragraph that moves"]
    );
}

#[test]
fn a_passage_ends_where_it_first_appears() {
    assert_eq!(
        follow("Old words. «Brand new sentence.»", &["Old words."]).len(),
        1
    );
    assert_eq!(follow("«anything»", &[""]).len(), 1);
    assert_eq!(
        follow(
            "Keep the cat.\n«The garden needs water today.»\n",
            &["Keep the cat.\nA note about the taxes.\n"]
        )
        .len(),
        1
    );
    assert_eq!(follow("«»text", &["text"]), Vec::<String>::new());
    assert_eq!(track::<&str>(&[], 0..1), Vec::<Range<usize>>::new());
}

#[test]
fn repeated_sentences_and_multibyte_passages() {
    let texts = ["Same line. Other. Same line.\n", "Same line. Same line.\n"];
    assert_eq!(track(&texts, 18..28), [18..28, 11..21]);
    assert_eq!(
        follow(
            "前置き\n«今日は 🎉 いい天気です»\n後書き\n",
            &["前置き\n今日は 👍 いい天気です\n後書き\n"]
        ),
        ["今日は 🎉 いい天気です", "今日は 👍 いい天気です"]
    );
    assert_eq!(
        follow("I like the «colour» blue.\n", &["I like the color blue.\n"]),
        ["colour", "color"]
    );
    // A range inside a character is widened to it.
    assert_eq!(track(&["é"], 1..2), [0..2]);
}

/// A small deterministic generator, so a failure repeats.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    fn line(&mut self) -> String {
        const WORDS: [&str; 9] = ["a", "the", "todo", "İ", "ß", "👍", "日本", "", " \t"];
        let mut line: Vec<&str> = Vec::new();
        for _ in 0..self.below(4) {
            line.push(WORDS[self.below(WORDS.len())]);
        }
        line.join(" ")
    }

    fn text(&mut self) -> Vec<String> {
        (0..self.below(10))
            .map(|_| self.line() + if self.below(5) == 0 { "\r" } else { "" })
            .collect()
    }

    fn edit(&mut self, lines: &mut Vec<String>, mut line: impl FnMut(&mut Self) -> String) {
        for _ in 0..1 + self.below(3) {
            let at = self.below(lines.len() + 1);
            match self.below(4) {
                0 => lines.insert(at, line(self)),
                1 if at < lines.len() => {
                    lines.remove(at);
                }
                2 if at < lines.len() => lines[at] = line(self),
                _ if at < lines.len() => {
                    let copy = lines[at].clone();
                    lines.insert(self.below(lines.len()), copy);
                }
                _ => lines.push(line(self)),
            }
        }
    }

    fn join(&mut self, lines: &[String]) -> String {
        let mut text = lines.join("\n");
        if !lines.is_empty() && self.below(3) > 0 {
            text.push('\n');
        }
        text
    }

    /// A range of `text`, on any byte.
    fn range(&mut self, text: &str) -> Range<usize> {
        let a = self.below(text.len() + 2);
        let b = self.below(text.len() + 2);
        a.min(b)..a.max(b)
    }
}

fn check(text: &str, range: &Range<usize>) {
    assert!(text.get(range.clone()).is_some(), "{range:?} in {text:?}");
}

#[test]
fn random_texts_keep_every_property() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..3000 {
        let mut lines = rng.text();
        let older = rng.join(&lines);
        rng.edit(&mut lines, Rng::line);
        let newer = rng.join(&lines);
        rng.edit(&mut lines, Rng::line);
        let current = rng.join(&lines);

        for (o, n) in blocks(&older, &newer) {
            let (range, with) =
                put_back(&older, &newer, o.clone(), n.clone(), &newer).expect("newer is current");
            assert_eq!((&range, with.as_str()), (&n, &older[o.clone()]));
            if let Some((range, _)) = put_back(&older, &newer, o, n.clone(), &current) {
                check(&current, &range);
                assert_eq!(current[range], newer[n]);
            }
        }

        // Ranges that are no block at all.
        let (o, n) = (rng.range(&older), rng.range(&newer));
        if let Some((range, _)) = put_back(&older, &newer, o, n, &current) {
            check(&current, &range);
        }

        let texts = [&current, &newer, &older];
        let passage = rng.range(&current);
        for (range, text) in track(&texts, passage).iter().zip(texts) {
            check(text, range);
        }

        let needle = Needle::new(&rng.line());
        let folded = Folded::new(&current);
        for range in folded.ranges(&needle) {
            check(&current, &range);
            assert!(Folded::new(&current[range]).count(&needle) > 0);
        }
    }
}

/// With every line unlike every other, the right place is known: it's where the block's lines
/// and no others are.
#[test]
fn random_edits_never_move_a_put_back() {
    let mut rng = Rng(42);
    let mut next = 0;
    let mut fresh = move |_: &mut Rng| {
        next += 1;
        format!("line {next}.")
    };
    let (mut placed, mut refused) = (0, 0);
    for _ in 0..3000 {
        let mut lines: Vec<String> = (0..rng.below(10)).map(|_| fresh(&mut rng)).collect();
        let older: String = lines.iter().map(|l| format!("{l}\n")).collect();
        rng.edit(&mut lines, &mut fresh);
        let newer: String = lines.iter().map(|l| format!("{l}\n")).collect();
        rng.edit(&mut lines, &mut fresh);
        let current: String = lines.iter().map(|l| format!("{l}\n")).collect();
        for (o, n) in blocks(&older, &newer) {
            let Some((range, _)) = put_back(&older, &newer, o, n.clone(), &current) else {
                refused += 1;
                continue;
            };
            placed += 1;
            assert_eq!(current[range.clone()], newer[n.clone()]);
            // At least one neighbor of the place is the neighbor the block had.
            let above = current[..range.start].lines().next_back();
            let below = current[range.end..].lines().next();
            assert!(
                above == newer[..n.start].lines().next_back()
                    || below == newer[n.end..].lines().next(),
                "{newer:?} {current:?} {n:?} {range:?}"
            );
        }
    }
    assert!(placed > 500 && refused > 500, "{placed} {refused}");
}

#[test]
fn timings() {
    let paragraph = |i: usize| {
        format!("Paragraph {i} has İ, ß and ordinary words about the day.\n\nIt goes on.\n\n")
    };
    let mut big = String::new();
    for i in 0.. {
        if big.len() >= 2 * 1024 * 1024 {
            break;
        }
        big += &paragraph(i);
    }
    let edited = big.replacen("Paragraph 9000 has", "Paragraph 9000 had", 1);
    let current = format!("A new start.\n\n{edited}\nAnd a new end.\n");
    let ms = |from: Instant| from.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let folded = Folded::new(&big);
    println!("2 MiB: fold {:.1} ms", ms(t));
    let needle = Needle::new("about  the DAY");
    let t = Instant::now();
    let count = folded.count(&needle);
    println!("2 MiB: count {count} matches {:.1} ms", ms(t));

    let (o, n) = blocks(&big, &edited)[0].clone();
    let t = Instant::now();
    assert!(put_back(&big, &edited, o, n, &current).is_some());
    println!("2 MiB: put_back {:.1} ms", ms(t));

    let at = edited.find("Paragraph 9000").unwrap();
    let t = Instant::now();
    assert_eq!(track(&[&current, &edited, &big], at + 14..at + 40).len(), 3);
    println!("2 MiB: track over 3 versions {:.1} ms", ms(t));

    let mut versions = vec![(0..50).map(paragraph).collect::<String>()];
    let end = versions[0].floor_char_boundary(4096);
    versions[0].truncate(end);
    let passage = versions[0].find("Paragraph 20 ").unwrap();
    for i in 1..200 {
        let mut next = versions[i - 1].clone();
        let at = next.floor_char_boundary((i * 397) % next.len());
        next.insert_str(at, "x ");
        versions.push(next);
    }
    versions.reverse();
    let start = versions[0].find("Paragraph 20 ").unwrap_or(passage);
    let t = Instant::now();
    let folded: Vec<Folded> = versions.iter().map(|v| Folded::new(v)).collect();
    println!("200 x 4 KB: fold {:.1} ms", ms(t));
    let t = Instant::now();
    let total: usize = folded.iter().map(|f| f.count(&needle)).sum();
    println!("200 x 4 KB: count {total} matches {:.2} ms", ms(t));
    let t = Instant::now();
    let followed = track(&versions, start..start + 40).len();
    println!("200 x 4 KB: track over {followed} versions {:.1} ms", ms(t));
}

/// Lines carry who they are, so a put-back can be checked against the one true place even when
/// their words repeat elsewhere. Edits after the change keep away from it and the lines beside
/// it, so that place is always there to find.
#[test]
fn a_put_back_beside_repeated_lines_lands_on_the_lines_it_came_from() {
    use rune_kit::diff::FileDiff;

    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut roll = move |sides: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % sides as u64) as usize
    };
    const WORDS: [&str; 6] = ["- item", "", "## Notes", "- [ ] todo", "café 🌿", "}"];
    let text = |lines: &[(u32, usize)], end: bool| {
        let mut out: Vec<&str> = lines.iter().map(|&(_, w)| WORDS[w]).collect();
        if end {
            out.push("");
        }
        out.join("\n")
    };
    let (mut given, mut refused, mut wrong) = (0, 0, Vec::new());
    for round in 0..60_000 {
        let mut next = 0;
        let mut line = |roll: &mut dyn FnMut(usize) -> usize| {
            next += 1;
            (next, roll(WORDS.len()))
        };
        let older: Vec<(u32, usize)> = (0..1 + roll(9)).map(|_| line(&mut roll)).collect();
        let mut newer = older.clone();
        for _ in 0..1 + roll(3) {
            let at = roll(newer.len() + 1);
            match roll(3) {
                0 => newer.insert(at, line(&mut roll)),
                1 if at < newer.len() => drop(newer.remove(at)),
                _ if at < newer.len() => newer[at] = line(&mut roll),
                _ => newer.push(line(&mut roll)),
            }
        }
        let end = roll(2) == 0;
        let (a, b) = (text(&older, end), text(&newer, end));
        let file = FileDiff::from_texts_with_context("n", &a, &b, 2);
        for block in crate::history_diff::blocks(&file) {
            let at = |n: u32| n as usize - 1;
            let mut new = at(block.new.start)..at(block.new.end);
            new = new.start.min(newer.len())..new.end.min(newer.len());
            let old = at(block.old.start).min(older.len())..at(block.old.end).min(older.len());
            // The block and the line on each side stay as they are, and together.
            let held = new.start.saturating_sub(1)..(new.end + 1).min(newer.len());
            let mut current = newer.clone();
            let mut keep = held.clone();
            for _ in 0..1 + roll(5) {
                let at = roll(current.len() + 1);
                let inside = |i: usize| keep.contains(&i);
                match roll(3) {
                    0 if !(at > keep.start && at < keep.end) => {
                        current.insert(at, line(&mut roll));
                        if at <= keep.start {
                            keep = keep.start + 1..keep.end + 1;
                        }
                    }
                    1 if at < current.len() && !inside(at) => {
                        current.remove(at);
                        if at < keep.start {
                            keep = keep.start - 1..keep.end - 1;
                        }
                    }
                    2 if at < current.len() && !inside(at) => current[at] = line(&mut roll),
                    _ => {}
                }
            }
            // Where a line like one of these was written since, and another lost, nothing
            // in the text says which is which. Those ties are left out.
            let ids: std::collections::HashSet<u32> = newer.iter().map(|l| l.0).collect();
            let kept: std::collections::HashSet<u32> = current.iter().map(|l| l.0).collect();
            let added = current.iter().filter(|l| !ids.contains(&l.0));
            let lost: Vec<usize> = newer
                .iter()
                .filter(|l| !kept.contains(&l.0))
                .map(|l| l.1)
                .collect();
            let near: Vec<usize> = newer[held.clone()].iter().map(|l| l.1).collect();
            if added
                .into_iter()
                .any(|l| lost.contains(&l.1) || near.contains(&l.1))
            {
                continue;
            }
            let c = text(&current, end);
            // Without a last line break, a blank last line reads as one line fewer.
            let blank = |lines: &[(u32, usize)]| lines.last().is_none_or(|l| WORDS[l.1].is_empty());
            if !end && [&older, &newer, &current].iter().any(|lines| blank(lines)) {
                continue;
            }
            let Some((range, with)) =
                put_back_lines(&a, &b, block.old.clone(), block.new.clone(), &c)
            else {
                refused += 1;
                continue;
            };
            given += 1;
            let mut got = c.clone();
            got.replace_range(range, &with);
            // The true result: the block's own lines, where they are now, made old again.
            let start = keep.start + (new.start - held.start);
            let mut want = current.clone();
            want.splice(start..start + new.len(), older[old.clone()].iter().copied());
            if got.trim_end_matches('\n') != text(&want, end).trim_end_matches('\n') {
                wrong.push(format!(
                    "round {round}: older {a:?} newer {b:?} current {c:?} got {got:?} want {:?}",
                    text(&want, end)
                ));
            }
        }
    }
    println!("put back {given}, refused {refused}, wrong {}", wrong.len());
    assert!(
        wrong.is_empty(),
        "{}\n{}",
        wrong.len(),
        wrong[..wrong.len().min(6)].join("\n")
    );
    assert!(given > 1000, "{given}");
}

#[test]
fn a_copy_added_at_an_end_of_the_note_is_never_taken_for_the_original() {
    // Two lines went from the top, then a heading like the first one left was added above it.
    let older = "one\ntwo\n## Notes\n- item";
    let newer = "## Notes\n- item";
    let current = "## Notes\n## Notes";
    assert_eq!(
        put_back_lines(older, newer, 1..3, 1..1, current),
        None,
        "either heading could be the one the lines stood above"
    );
}
