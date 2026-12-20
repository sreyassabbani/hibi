use hibi_lezer_md::Parser;

use super::*;

fn step(parser: &Parser, source: &str, at: &str, direction: Direction) -> Option<Move> {
    let nodes = parser.parse(source).unwrap();
    let at = source.find(at).unwrap();
    BlockTree::new(source, &nodes)
        .blocks(source, &nodes)
        .step(direction, (at, at), |text| parser.parse(text).ok())
}

#[track_caller]
fn moves(source: &str, at: &str, direction: Direction, expected: &str) {
    let moved = step(&Parser::new().unwrap(), source, at, direction).expect("a move");
    assert_eq!(moved.text, expected);
    assert!(
        moved.text[moved.focus..].starts_with(at),
        "the caret stays in the block: {:?}",
        &moved.text[moved.focus..]
    );
}

#[test]
fn paragraphs_and_headings_trade_places() {
    moves(
        "one\n\ntwo\n\nthree\n",
        "one",
        Direction::Down,
        "two\n\none\n\nthree\n",
    );
    moves(
        "one\n\ntwo\n\nthree\n",
        "three",
        Direction::Up,
        "one\n\nthree\n\ntwo\n",
    );
    moves(
        "# Title\r\ntext\r\n\r\nend",
        "text",
        Direction::Up,
        "text\r\n\r\n# Title\r\n\r\nend",
    );
    moves(
        "# Head\ntext\n\nend",
        "text",
        Direction::Up,
        "text\n\n# Head\n\nend",
    );
    moves(
        "é 🌿\n\n| a |\n| - |\n| 1 |\n\nend\n",
        "é",
        Direction::Down,
        "| a |\n| - |\n| 1 |\n\né 🌿\n\nend\n",
    );
}

#[test]
fn list_items_move_with_their_children_and_numbers_stay_in_place() {
    moves(
        "- a\n  - b\n- c\n",
        "a",
        Direction::Down,
        "- c\n- a\n  - b\n",
    );
    moves(
        "1. a\n2. b\n3. c\n",
        "c",
        Direction::Up,
        "1. a\n2. c\n3. b\n",
    );
    // Ten takes nine's narrower marker, and its second line follows.
    moves(
        "9. a\n10. b\n\n    more\n",
        "b",
        Direction::Up,
        "9. b\n\n   more\n10. a\n",
    );
    moves(
        "- [ ] a\n- [x] b\n",
        "a",
        Direction::Down,
        "- [x] b\n- [ ] a\n",
    );
}

#[test]
fn quotes_keep_their_markers() {
    moves(
        "> one\n>\n> two\n",
        "one",
        Direction::Down,
        "> two\n>\n> one\n",
    );
    moves("> one\n\nend\n", "end", Direction::Up, "end\n\n> one\n");
}

#[test]
fn a_move_that_would_change_a_block_does_not_happen() {
    let parser = Parser::new().unwrap();
    for (source, at, direction) in [
        // Already first or last.
        ("one\n\ntwo\n", "one", Direction::Up),
        ("one\n\ntwo\n", "two", Direction::Down),
        // Frontmatter stays first.
        ("---\ntitle: x\n---\n\none\n", "one", Direction::Up),
        // An open fence would swallow what comes after it.
        ("one\n\n```\ncode\n", "code", Direction::Up),
        // A footnote's blocks stay together.
        ("[^1]: note\n\n    more\n\nend\n", "more", Direction::Down),
    ] {
        assert_eq!(step(&parser, source, at, direction), None, "{source:?}");
    }
}

/// Reordering this fixture may change blank lines and indentation, but must preserve its words.
#[test]
fn every_move_in_a_real_note_keeps_the_rest_of_it() {
    let parser = Parser::new().unwrap();
    let source = crate::preview::SHOWCASE;
    let nodes = parser.parse(source).unwrap();
    let tree = BlockTree::new(source, &nodes);
    let blocks = tree.blocks(source, &nodes);
    let parse = |text: &str| parser.parse(text).ok();
    let mut count = 0;
    for block in 0..nodes.len() {
        if !is_block(blocks.kind(block)) || blocks.kind(block) == "Document" {
            continue;
        }
        let at = nodes[block].from;
        for direction in [Direction::Up, Direction::Down] {
            let Some(target) = blocks.sibling(block, direction) else {
                continue;
            };
            let Some(moved) =
                blocks.move_beside(block, target, direction == Direction::Down, (at, at), parse)
            else {
                continue;
            };
            count += 1;
            let mut words: Vec<_> = source.split_whitespace().collect();
            let mut after: Vec<_> = moved.text.split_whitespace().collect();
            words.sort_unstable();
            after.sort_unstable();
            assert_eq!(words, after, "moving {:?}", &source[blocks.range(block)]);
        }
    }
    assert!(count > 0, "the fixture must contain movable blocks");
}
