use super::*;

/// Records `text` as a step of its own.
fn push(tree: &mut Tree, text: &str) {
    tree.record(text, true, 0);
}

#[test]
fn composing_replacements_matches_applying_them() {
    // A small linear congruential generator keeps the cases the same every run.
    let mut seed = 7u64;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) as usize % n.max(1)
    };
    let pick = ["", "a", "bc", "é", "👍x", "lines\nof text"];
    for _ in 0..2000 {
        let start = "0123456789 é 👍 tail".to_owned();
        let mut text = start.clone();
        let mut hunks = Vec::new();
        for _ in 0..6 {
            let boundaries: Vec<usize> = (0..=text.len())
                .filter(|&i| text.is_char_boundary(i))
                .collect();
            let a = random(boundaries.len());
            let b = a + random((boundaries.len() - a).min(5));
            let (at, end) = (boundaries[a], boundaries[b]);
            let insert = pick[random(pick.len())];
            compose(&mut hunks, at, end - at, insert);
            text.replace_range(at..end, insert);
        }
        let mut composed = start.clone();
        for h in hunks.iter().rev() {
            composed.replace_range(h.from..h.to, &h.insert);
        }
        assert_eq!(composed, text, "{hunks:?}");
        assert!(
            hunks.windows(2).all(|w| w[0].to < w[1].from),
            "apart and in order: {hunks:?}"
        );
    }
}

#[test]
fn branches_go_first_then_the_oldest_steps() {
    let mut tree = Tree::new("");
    push(&mut tree, "a");
    push(&mut tree, "ab");
    // Back to "a", then another way.
    tree.current = Some(0);
    tree.text = String::from("a").into();
    push(&mut tree, "ac");
    push(&mut tree, "acd");
    assert_eq!(tree.steps.len(), 4);
    tree.trim_to(3, MAX_BYTES);
    // The abandoned "ab" went; the line to the current text stayed.
    assert_eq!(tree.steps.len(), 3);
    assert_eq!(tree.text_of(None).unwrap(), "");
    assert_eq!(tree.text_of(Some(0)).unwrap(), "a");
    assert_eq!(tree.text_of(Some(2)).unwrap(), "acd");
    tree.trim_to(2, MAX_BYTES);
    assert_eq!(tree.text_of(None).unwrap(), "a");
    assert_eq!(tree.text_of(tree.current).unwrap(), "acd");
    assert_eq!(tree.path(tree.current), [0, 1]);
    assert_eq!(tree.next_of(None), Some(0));
    tree.trim_to(1, MAX_BYTES);
    assert_eq!(tree.text_of(None).unwrap(), "ac");
    assert_eq!(tree.current, Some(0));
}

#[test]
fn steps_and_bytes_stay_bounded_and_the_newest_step_always_stays() {
    let mut tree = Tree::new("");
    let mut text = String::new();
    for i in 0..MAX_STEPS + 100 {
        text.push_str(&format!("{i} "));
        push(&mut tree, &text);
    }
    assert_eq!(tree.steps.len(), MAX_STEPS);
    assert_eq!(tree.text_of(tree.current).unwrap(), text);
    assert!(tree.text_of(None).unwrap().starts_with("0 1 "));

    let mut tree = Tree::new("");
    let big = "x".repeat(MAX_BYTES + 1);
    push(&mut tree, "small");
    push(&mut tree, &big);
    assert_eq!(tree.steps.len(), 1);
    assert_eq!(tree.text_of(None).unwrap(), "small");
}

#[test]
fn two_rune_steps_recorded_as_one_are_told_apart_at_the_first_undo() {
    let mut edit = TextEdit::new("start ");
    edit.set_caret(6);
    let mut tree = Tree::new("start ");
    edit.undo_group(|e| e.insert("one "));
    edit.undo_group(|e| e.insert("two "));
    tree.observe(&edit, 0);
    assert_eq!(tree.steps.len(), 1);
    edit.undo();
    tree.observe(&edit, 0);
    assert_eq!(&*tree.text, "start one ");
    assert_eq!(tree.steps.len(), 2);
    edit.undo();
    tree.observe(&edit, 0);
    assert_eq!((&*tree.text, tree.current), ("start ", None));
    edit.redo();
    edit.redo();
    tree.observe(&edit, 0);
    assert_eq!(&*tree.text, "start one two ");
    assert!(tree.fits());
}

#[test]
fn a_damaged_branch_is_found_out() {
    let mut tree = Tree::new("");
    push(&mut tree, "a");
    push(&mut tree, "ab");
    tree.current = Some(0);
    tree.text = String::from("a").into();
    push(&mut tree, "ac");
    assert!(tree.fits());
    tree.steps[1].change.at = 99;
    assert!(!tree.fits());
}

#[test]
fn replacements_are_found_across_long_texts() {
    let long = "é0123456789".repeat(2000);
    for at in [0, 4095, 4096, 4097, long.len() / 2, long.len()] {
        let at = (0..=at).rev().find(|&i| long.is_char_boundary(i)).unwrap();
        let mut to = long.clone();
        to.insert_str(at, "new");
        let change = Change::between(&long, &to).unwrap();
        let mut applied = long.clone();
        assert!(change.apply(&mut applied));
        assert_eq!(applied, to);
        assert!(change.units() <= 3, "{change:?}");
        assert_eq!(Change::between(&to, &long).unwrap().units(), 3);
    }
}

/// `cargo test --release -p hibi-native keystroke_cost -- --ignored --nocapture`
#[test]
#[ignore]
fn keystroke_cost() {
    for size in [10_000, 100_000, 1_000_000] {
        let mut edit = TextEdit::new("a line of note text\n".repeat(size / 20));
        let mut tree = Tree::new(&edit.text);
        edit.set_caret(edit.text.len() / 2);
        // Fill Rune's history, which is when each keystroke has to be probed.
        for _ in 0..200 {
            edit.undo_group(|e| e.insert("x"));
            tree.observe(&edit, 0);
        }
        edit.insert("y");
        tree.observe(&edit, 0);
        let mut spent = std::time::Duration::ZERO;
        for _ in 0..100 {
            edit.insert("z");
            let start = std::time::Instant::now();
            tree.observe(&edit, 0);
            spent += start.elapsed();
        }
        println!("{size} bytes: {:?} a keystroke", spent / 100);
    }
}

#[test]
fn typing_joins_until_a_pause_a_save_or_a_paste() {
    let mut tree = Tree::new("");
    tree.record("a", true, 0);
    tree.record("ab", false, 100);
    assert_eq!(tree.steps.len(), 1);
    tree.record("abc", false, 100 + PAUSE);
    assert_eq!(tree.steps.len(), 2);
    assert!(tree.steps[1].joined, "one Rune step, two here");
    tree.saved_as(None, Some(1));
    tree.record("abcd", false, 200 + PAUSE);
    assert_eq!(tree.steps.len(), 3);
    tree.record(&format!("abcd{}", "p".repeat(LARGE)), false, 300 + PAUSE);
    tree.record(&format!("abcd{}q", "p".repeat(LARGE)), false, 400 + PAUSE);
    assert_eq!(tree.steps.len(), 5, "a paste is a step of its own");
}

#[test]
fn only_consecutive_edits_on_the_same_model_use_splice_coordinates() {
    let mut edit = TextEdit::new("🌱 garden");
    let mut tree = Tree::new(&edit.text);
    tree.seen(&edit);
    edit.set_caret(4);
    edit.insert("é");
    let change = Change::splice(&tree.text, tree.version, &edit).unwrap();
    assert_eq!((change.at, change.inserted.as_str()), (4, "é"));
    let splice = Splice {
        at: 4,
        removed: 0,
        inserted: 2,
    };
    assert_eq!(tree.observe(&edit, 0), Some(splice));
    edit.insert("x");
    edit.insert("y");
    assert!(Change::splice(&tree.text, tree.version, &edit).is_none());
    tree.observe(&edit, 0);
    assert_eq!(*tree.text, edit.text);
    let mut replacement = TextEdit::new("other");
    replacement.insert("z");
    assert!(Change::splice(&tree.text, tree.version, &replacement).is_none());
}
