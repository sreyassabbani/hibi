use hibi_lezer_md::Parser;

use super::*;

/// The passage a selection of `selected` stands for, the first place `text` has it.
fn of(text: &str, selected: &str) -> Option<String> {
    let at = text.find(selected).unwrap();
    let nodes = Parser::new().unwrap().parse(text).unwrap();
    passage(text, &nodes, at..at + selected.len()).map(|range| text[range].to_owned())
}

#[test]
fn a_selection_takes_the_hidden_syntax_of_what_it_covers() {
    for (text, selected, passage) in [
        ("a **bold word** b", "bold word", "**bold word**"),
        ("a *lean* b", "lean", "*lean*"),
        ("a **_both_** b", "both", "**_both_**"),
        (
            "see [the guide](https://x.test/a) now",
            "the guide",
            "[the guide](https://x.test/a)",
        ),
        ("see [[Field notes]] now", "Field notes", "[[Field notes]]"),
        (
            "see [[notes|my notes]] now",
            "my notes",
            "[[notes|my notes]]",
        ),
        ("run `cargo test` now", "cargo test", "`cargo test`"),
        ("## A title\n\nbody", "A title", "## A title"),
        ("so ~~gone~~ far", "gone", "~~gone~~"),
        ("area $x^2$ here", "x^2", "$x^2$"),
    ] {
        assert_eq!(of(text, selected).as_deref(), Some(passage), "{text}");
    }
    // Part of what is formatted stays part of it.
    assert_eq!(of("a **bold word** b", "word").as_deref(), Some("word"));
}

#[test]
fn a_passage_is_whole_words_without_the_blank_space_around_them() {
    assert_eq!(of("one greater joy", "reat").as_deref(), Some("greater"));
    assert_eq!(
        of("one greater joy", "er jo").as_deref(),
        Some("greater joy")
    );
    assert_eq!(of("one  two  ", "  two  ").as_deref(), Some("two"));
    assert_eq!(of("a, b", ",").as_deref(), Some(","));
    assert_eq!(of("今日は 天気", "天").as_deref(), Some("天気"));
    assert_eq!(of("a  b", "  "), None);
    assert_eq!(of("a\n\nb", "\n\n"), None);
}
