use super::*;
use crate::EDITOR;
use crate::{app, session::Tab};
use rune::{Env, Ime, Runtime};

const DT: f64 = 1.0 / 60.0;

fn key(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
}

fn command(rt: &mut Runtime<State>, c: char) {
    key(rt, Key::Command(c), Mods::CMD);
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    rt.ime(Ime::Commit(text.into()));
    rt.frame(DT);
    rt.settle_all();
}

fn runtime(source: &str, source_view: bool) -> Runtime<State> {
    let mut s = State::load(None).unwrap().with_prefs(None);
    if source_view {
        s.set_views(crate::panes::View::Source);
    }
    let mut rt = app(s).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    command(&mut rt, 'n');
    type_text(&mut rt, source);
    rt
}

fn selected(rt: &Runtime<State>) -> &str {
    let edit = &rt.state.notes[0].edit;
    &edit.text[selection(edit)]
}

fn count(rt: &Runtime<State>, expected: &str) {
    assert!(
        rt.elements().iter().any(|el| {
            el.key.as_deref() == Some("editor-find-status") && el.label.as_deref() == Some(expected)
        }),
        "expected match count {expected}"
    );
}

#[test]
fn find_wraps_in_both_directions_and_restores_editor_focus() {
    let mut rt = runtime("🪴 Café and CAFE\u{301}. Again CAFÉ.", true);
    command(&mut rt, 'f');
    type_text(&mut rt, "café");
    count(&rt, "1/3");
    assert_eq!(selected(&rt), "Café");
    key(&mut rt, Key::Enter, Mods::SHIFT);
    count(&rt, "3/3");
    assert_eq!(selected(&rt), "CAFÉ");
    rt.click("editor-find-next");
    count(&rt, "1/3");
    key(&mut rt, Key::Enter, Mods::default());
    count(&rt, "2/3");
    assert_eq!(selected(&rt), "CAFE\u{301}");
    key(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("editor-find").is_none());
    type_text(&mut rt, "tea");
    assert_eq!(rt.state.notes[0].edit.text, "🪴 Café and tea. Again CAFÉ.");
    command(&mut rt, 'f');
    count(&rt, "1/2");
    assert_eq!(rt.state.find.query.text, "café");
    type_text(&mut rt, "absent");
    count(&rt, "No results");
    rt.click("editor-find-close");
    assert!(rt.find("editor-find").is_none());
}

#[test]
fn replacing_one_and_all_are_separate_undo_steps() {
    let source = "🪴 Café / café / CAFE\u{301}";
    let mut rt = runtime(source, true);
    key(&mut rt, Key::Command('f'), Mods::CMD | Mods::ALT);
    type_text(&mut rt, "café");
    rt.click(REPLACEMENT);
    type_text(&mut rt, "🍵");
    rt.click("editor-replace-one");
    assert_eq!(rt.state.notes[0].edit.text, "🪴 🍵 / café / CAFE\u{301}");
    assert_eq!(selected(&rt), "café");
    count(&rt, "1/2");
    rt.click("editor-replace-all");
    assert_eq!(rt.state.notes[0].edit.text, "🪴 🍵 / 🍵 / 🍵");
    count(&rt, "No results");
    key(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("editor-find").is_none());
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, "🪴 🍵 / café / CAFE\u{301}");
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, source);
}

#[test]
fn preview_finds_visible_text_and_source_finds_markdown() {
    let mut rt = runtime("**orchid** and [orchid](https://orchid.example).", false);
    command(&mut rt, 'f');
    type_text(&mut rt, "orchid");
    count(&rt, "1/2");
    rt.click("source-toggle");
    count(&rt, "1/3");
    rt.click("preview-toggle");
    count(&rt, "1/2");
    rt.click("editor-find-toggle-replace");
    type_text(&mut rt, "iris");
    assert_eq!(rt.state.find.replacement.text, "iris");
    key(&mut rt, Key::Enter, Mods::default());
    assert_eq!(
        rt.state.notes[0].edit.text,
        "**iris** and [orchid](https://orchid.example)."
    );
    rt.click("editor-replace-all");
    assert_eq!(
        rt.state.notes[0].edit.text,
        "**iris** and [iris](https://orchid.example)."
    );
    command(&mut rt, 'n');
    assert_eq!(rt.state.active, Some(Tab::Note(1)));
    assert!(rt.state.find.query.text.is_empty());
    assert!(rt.find("editor-find").is_some());
    type_text(&mut rt, "new query");
    assert_eq!(rt.state.find.query.text, "new query");
    rt.click("file-0");
    assert!(rt.state.find.query.text.is_empty());
}

#[test]
fn a_match_that_crosses_hidden_markdown_is_searchable_in_preview() {
    let mut rt = runtime("A **bold** phrase.", false);
    key(&mut rt, Key::Command('f'), Mods::CMD | Mods::ALT);
    type_text(&mut rt, "a bold phrase");
    count(&rt, "1/1");
    assert_eq!(selected(&rt), "A **bold** phrase");
    for id in ["editor-replace-one", "editor-replace-all"] {
        assert!(
            rt.elements()
                .iter()
                .any(|el| { el.key.as_deref() == Some(id) && el.disabled })
        );
    }
}

#[test]
fn next_match_scrolls_into_view_while_the_query_keeps_focus() {
    let source = format!(
        "first orchid\n{}last orchid",
        "A separate line.\n".repeat(100)
    );
    let mut rt = runtime(&source, true);
    command(&mut rt, 'f');
    type_text(&mut rt, "orchid");
    let editor_y = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .find(|el| el.key.as_deref() == Some(EDITOR))
            .unwrap()
            .rect[1]
    };
    let top = editor_y(&rt);
    key(&mut rt, Key::Enter, Mods::default());
    count(&rt, "2/2");
    assert!(editor_y(&rt) < top - 600.0);
    key(&mut rt, Key::Enter, Mods::default());
    count(&rt, "1/2");
    let returned = editor_y(&rt);
    assert!(
        returned > 0.0,
        "first match scroll positions: {top}, {returned}"
    );
}

#[test]
fn folded_matches_are_whole_non_overlapping_byte_ranges() {
    let text = "☕ ﬃ ffi e\u{301} é ΕΣ ες";
    for (query, expected) in [
        ("ffi", vec!["ﬃ", "ffi"]),
        ("é", vec!["e\u{301}", "é"]),
        ("εσ", vec!["ΕΣ", "ες"]),
        ("e", vec![]),
    ] {
        let found: Vec<_> = literal_ranges(text, query)
            .into_iter()
            .map(|range| &text[range])
            .collect();
        assert_eq!(found, expected);
    }
    assert_eq!(literal_ranges("fﬀ", "ff"), vec![1..4]);
}

/// Search as it was before it collected hidden ranges itself and folded in pieces, to hold
/// the new one to the same positions.
mod before {
    use std::ops::Range;

    use super::super::fold;

    pub fn literal_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
        let needle: String = fold(query).collect();
        if needle.is_empty() {
            return Vec::new();
        }
        if text.is_ascii() {
            return text
                .to_ascii_lowercase()
                .match_indices(&needle)
                .map(|(start, found)| start..start + found.len())
                .collect();
        }
        let mut folded = String::new();
        let mut offsets = Vec::new();
        for (start, cluster) in rune::text::segmenter::grapheme_indices(text) {
            offsets.push((folded.len(), start));
            folded.extend(fold(cluster));
        }
        offsets.push((folded.len(), text.len()));
        let boundary = |at| offsets.binary_search_by_key(&at, |&(key, _)| key);
        let mut ranges = Vec::new();
        let mut cursor = 0;
        while let Some(relative) = folded[cursor..].find(&needle) {
            let start = cursor + relative;
            let end = start + needle.len();
            match boundary(start) {
                Ok(from) => {
                    if let Ok(to) = boundary(end) {
                        ranges.push(offsets[from].1..offsets[to].1);
                        cursor = end;
                    } else {
                        cursor = offsets[from + 1].0;
                    }
                }
                Err(next) => cursor = offsets[next].0,
            }
        }
        ranges
    }
}

/// Pieces that make Markdown structure and awkward Unicode when strung together at random.
const PIECES: &[&str] = &[
    "a",
    "b",
    "f",
    "i",
    "A",
    "1",
    "2",
    "9",
    " ",
    " ",
    " ",
    "  ",
    "    ",
    "\t",
    "\n",
    "\n",
    "\n",
    "\r\n",
    "\r",
    "*",
    "**",
    "_",
    "~~",
    "==",
    "`",
    "```",
    "~~~",
    "rust",
    "[",
    "]",
    "(",
    ")",
    "![",
    "[[",
    "]]",
    "|",
    "<",
    ">",
    "> ",
    "#",
    "## ",
    "- ",
    "+ ",
    "* ",
    "1. ",
    "2) ",
    "[ ] ",
    "[x] ",
    "[!note]",
    "[!",
    "---",
    "===",
    "$",
    "$$",
    "\\",
    ":",
    "@2026.01.02",
    "%% ",
    "http://a.io",
    "<http://b.io>",
    "é",
    "e",
    "\u{301}",
    "\u{308}",
    "ﬁ",
    "ﬃ",
    "ﬀ",
    "ς",
    "σ",
    "Σ",
    "İ",
    "ǅ",
    "①",
    "Ⅻ",
    "\u{fdfa}",
    "’",
    "“",
    "☕",
    "🪴",
    "👩\u{200d}💻",
    "\u{200d}",
    "🇺",
    "🇸",
    "\u{600}",
    "\u{903}",
    "한",
    "\u{1100}",
    "\u{1161}",
    "क",
    "\u{94d}",
    "ष",
    "\u{a0}",
    "\u{2028}",
    "\u{feff}",
    "か\u{3099}",
];

fn random(seed: &mut u64) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed as usize
}

fn mixed(seed: &mut u64, pieces: usize) -> String {
    // Some texts are all ASCII, some nearly so and some dense with everything.
    let ascii: Vec<_> = PIECES.iter().filter(|p| p.is_ascii()).collect();
    let rarity = [0, 40, 8, 1][random(seed) % 4];
    (0..pieces)
        .map(|_| {
            if rarity > 0 && random(seed) % rarity == 0 {
                PIECES[random(seed) % PIECES.len()]
            } else {
                ascii[random(seed) % ascii.len()]
            }
        })
        .collect()
}

/// Queries cut from the text, as typed or folded by hand, and ones that stress boundaries.
fn queries(seed: &mut u64, text: &str) -> Vec<String> {
    let chars: Vec<_> = text.chars().collect();
    let mut queries: Vec<String> = [
        "a", "e", "é", "i", "f", "ff", "fi", "σ", "ς", "1", ".", " ", "\n", "\r", "\r\n", "a\r",
        "\nb", "*", "> ", "[ ]", "1.", "i̇", "\u{301}", "👩", "",
    ]
    .map(str::to_owned)
    .into();
    for _ in 0..12 {
        if !chars.is_empty() {
            let from = random(seed) % chars.len();
            let to = (from + 1 + random(seed) % 5).min(chars.len());
            let cut: String = chars[from..to].iter().collect();
            queries.push(cut.to_uppercase());
            queries.push(cut);
        }
    }
    queries
}

fn rounds() -> usize {
    std::env::var("HIBI_FUZZ").map_or(3_000, |n| n.parse().unwrap())
}

#[test]
fn folded_positions_match_the_old_search() {
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut found = 0;
    for round in 0..rounds() {
        let pieces = if round % 500 == 0 {
            2_000
        } else {
            1 + round % 90
        };
        let text = mixed(&mut seed, pieces);
        for query in queries(&mut seed, &text) {
            let expected = before::literal_ranges(&text, &query);
            found += expected.len();
            assert_eq!(
                literal_ranges(&text, &query),
                expected,
                "{query:?} in {text:?}"
            );
        }
    }
    assert!(found > 100_000, "{found}");
    // Edges of the plain stretches: long ones, and others around each 64 byte chunk.
    for at in [0, 1, 2, 62, 63, 64, 65, 127, 128, 5_000] {
        for other in ["é", "\u{301}", "\u{600}", "’", "\u{200d}", "🇺🇸"] {
            let text = format!(
                "{}{other}{}",
                "ab\r\n".repeat(2_000).split_at(at).0,
                "cab\r\n"
            );
            for query in ["a", "b", "\n", "\r", "c", "ab\r\nc", other] {
                assert_eq!(
                    literal_ranges(&text, query),
                    before::literal_ranges(&text, query),
                    "{query:?} at {at} by {other:?}"
                );
            }
        }
    }
}

/// The union of `ranges`.
fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

#[test]
fn hidden_ranges_match_the_preview() {
    let theme = State::load(None).unwrap().ui.scheme(true).colors.clone();
    let check = |source: &str| {
        let nodes = hibi_lezer_md::parse(source).unwrap();
        let tree = crate::blocks::BlockTree::new(&nodes);
        let preview = crate::preview::Preview::new(source, &nodes, usize::MAX..usize::MAX, &theme);
        let mut expected = preview.concealed;
        expected.extend(preview.replacements.into_iter().map(|(range, _)| range));
        let found = hidden::ranges(source, &nodes, &tree);
        assert_eq!(merged(found), merged(expected), "{source:?}");
    };
    check(
        "---\na: 1\n---\n# H **b** _i_ ~~s~~ ==h== `c` #\n\nSet\n===\n\n> [!tip] T\n> - [ ] a\n>   b\n\
         > 1. c\n\n3. x\n4. y\n4. z\n   more\n- [x] d\n1) [ ] e\n\n[l](u) <http://a.io> [[w|al]] \
         [[w]] \\* http://b.io ![i](p.png) [ref]\n\n```rust\nfn a() {}\n```\n~~~\nx\n~~~\n\n***\n\n\
         |**a**|`b`|\n|-|-|\n|c|d|\n\n> > - q\n> >   r\n",
    );
    let mut seed = 0x2545_f491_4f6c_dd1d;
    for round in 0..rounds() * 4 {
        check(&mixed(&mut seed, 1 + round % 120));
    }
}

#[test]
fn a_long_note_paints_only_near_what_shows() {
    let mut source = "Start orchid.\n\n".to_owned();
    for _ in 0..1_500 {
        source.push_str("A **separate** line with an orchid.\n\n");
    }
    for source_view in [false, true] {
        let mut s = State::load(None).unwrap().with_prefs(None);
        if source_view {
            s.set_views(crate::panes::View::Source);
        }
        s.samples();
        let note = &mut s.notes[0];
        note.edit = TextEdit::new(&source).into();
        note.edit.set_caret(0);
        note.reparse(&s.parser);
        let mut rt = app(s).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
        rt.frame(0.0);
        rt.frame(DT);
        rt.click(EDITOR);
        rt.state.notes[0].edit.set_caret(0);
        command(&mut rt, 'f');
        type_text(&mut rt, "orchid");
        count(&rt, "1/1501");
        let painted = |rt: &Runtime<State>| {
            let kit = crate::ui::kit(rt.state.ui.scheme(true));
            highlights(&rt.state, 0, 0, &kit)
        };
        let near = painted(&rt);
        assert!(near.len() > 20 && near.len() < 400, "{}", near.len());
        assert_eq!(near.iter().filter(|h| h.key.is_some()).count(), 1);

        // Scrolling far down paints there, and the active match stays keyed.
        let at = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some(EDITOR))
            .unwrap()
            .rect;
        for _ in 0..40 {
            rt.wheel(500.0, 400.0, -600.0);
            rt.frame(DT);
            rt.settle_all();
        }
        rt.frame(DT);
        let moved = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some(EDITOR))
            .unwrap()
            .rect;
        assert!(moved[1] < at[1] - 10_000.0, "{at:?} {moved:?}");
        let far = painted(&rt);
        let deepest = far.iter().map(|h| h.start).max().unwrap();
        assert!(deepest > 15_000, "{source_view}: {deepest}");
        assert_eq!(far.iter().filter(|h| h.key.is_some()).count(), 1);

        // Stepping back wraps to the last match, far from anything painted before.
        key(&mut rt, Key::Enter, Mods::SHIFT);
        count(&rt, "1501/1501");
        let end = painted(&rt);
        assert!(
            end.iter()
                .any(|h| h.key.is_some() && h.start as usize > source.len() - 40)
        );
    }
}

#[test]
fn one_accent_at_the_end_of_eight_megabytes() {
    let mut text = "Plain Line.\r\n".repeat(8_000_000 / 13);
    let at = text.len();
    text.push('é');
    assert_eq!(literal_ranges(&text, "é"), vec![at..at + 2]);
    assert_eq!(literal_ranges(&text, "line").len(), 8_000_000 / 13);
}

/// `HIBI_NOTE=… HIBI_QUERY=the cargo test --release -p hibi-native find_probe -- --ignored --nocapture`
#[test]
#[ignore = "manual timing, run in release mode with --nocapture"]
fn find_probe() {
    use std::time::Instant;
    fn report(name: &str, mut run: impl FnMut()) {
        let mut times: Vec<_> = (0..15)
            .map(|_| {
                let started = Instant::now();
                run();
                started.elapsed()
            })
            .collect();
        times.sort_unstable();
        println!("{name}: p50 {:.2?}, p95 {:.2?}", times[7], times[14]);
    }
    let query = std::env::var("HIBI_QUERY").unwrap_or_else(|_| "the".into());

    let line = "Some **bold** text with a [link](https://example.com) and `code` here.\n\n";
    let mut big = line.repeat(8_000_000 / line.len());
    big.push_str("It\u{2019}s the end.\n");
    report("literal_ranges, 8 MB with one curly quote", || {
        std::hint::black_box(literal_ranges(&big, &query));
    });
    let ascii = big.replace('\u{2019}', "'");
    report("literal_ranges, 8 MB ascii", || {
        std::hint::black_box(literal_ranges(&ascii, &query));
    });

    let path = std::env::var_os("HIBI_NOTE");
    let mut state = State::load(path.as_deref().map(std::path::Path::new))
        .unwrap()
        .with_prefs(None);
    if path.is_none() {
        state.samples();
    }
    let source_view = std::env::var_os("HIBI_SOURCE").is_some();
    if source_view {
        state.set_views(crate::panes::View::Source);
    }
    let len = state.notes[0].edit.text.len();
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt.settle_all();
    command(&mut rt, 'f');
    let started = Instant::now();
    type_text(&mut rt, &query);
    let opened = started.elapsed();
    println!(
        "{len} bytes, {} matches, query to frame {opened:.2?}",
        matches(&rt.state, 0).len()
    );
    report("search again", || {
        rt.state.find.cache.borrow_mut().key = None;
        std::hint::black_box(matches(&rt.state, 0).len());
    });
    report("idle frame with find open", || {
        rt.frame(DT);
    });
    let at = rt.state.notes[0].edit.focus;
    rt.state.notes[0].edit.set_caret(at);
    rt.click(crate::EDITOR);
    rt.frame(DT);
    let mut times = Vec::new();
    for _ in 0..25 {
        let started = Instant::now();
        rt.ime(Ime::Commit("a".into()));
        rt.frame(DT);
        times.push(started.elapsed());
        let started = Instant::now();
        rt.key(KeyEvent::from(Key::Backspace));
        rt.frame(DT);
        times.push(started.elapsed());
    }
    times.sort_unstable();
    println!(
        "typing with find open: p50 {:.2?}, p95 {:.2?}",
        times[25], times[47]
    );
}
