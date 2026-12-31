use rune_kit::diff::FileDiff;

use super::{Marks, marks};

fn of(older: &str, shown: &str) -> Marks {
    let file = FileDiff::from_texts_with_context("a.md", older, shown, 2);
    marks(&file, older, shown)
}

/// The added text, and each removal as `text @ what follows it`.
fn said(older: &str, shown: &str) -> (Vec<&'static str>, Vec<String>) {
    let found = of(older, shown);
    let added = found
        .added
        .iter()
        .map(|r| &*Box::leak(shown[r.clone()].to_owned().into_boxed_str()))
        .collect();
    let removed = found
        .removed
        .iter()
        .map(|r| {
            let next: String = shown[r.at..].chars().take(5).collect();
            format!("{}@{next}", r.text)
        })
        .collect();
    (added, removed)
}

#[test]
fn words_within_a_line() {
    assert_eq!(
        said(
            "We tried first, and the wind came in sideways put it in.\n",
            "We tried first, where a sideways wind put it in.\n"
        ),
        (
            vec!["where a sideways wind "],
            vec!["and the wind came in @where".to_owned()]
        )
    );
    assert_eq!(
        said("one two three\n", "one three\n"),
        (vec![], vec!["two @three".to_owned()])
    );
    assert_eq!(
        said("one three\n", "one two three\n").1,
        Vec::<String>::new()
    );
}

#[test]
fn syntax_put_around_a_sentence_and_taken_away() {
    assert_eq!(said("A joy?\n", "*A joy?*\n"), (vec!["*", "*"], vec![]));
    let (added, removed) = said("*A joy?*\n", "A joy?\n");
    assert!(added.is_empty());
    assert_eq!(removed, ["*@A joy", "*@\n"]);
}

#[test]
fn whole_lines_added_and_removed() {
    assert_eq!(said("a\n\nc\n", "a\n\nb\n\nc\n"), (vec!["b"], vec![]));
    // Where it was, and once for both of its lines.
    let older = "a\n\ngone one\ngone two\n\nc\n";
    let found = of(older, "a\n\nc\n");
    assert_eq!(found.removed.len(), 1);
    assert_eq!(found.removed[0].at, 3);
    assert_eq!(found.removed[0].text, "gone one\ngone two");
    assert_eq!(found.removed[0].tip(), "Removed: gone one gone two");
    assert_eq!(&older[found.removed[0].old.clone()], "gone one\ngone two");
}

#[test]
fn removals_at_the_end_and_the_start() {
    assert_eq!(of("a\nb\n", "a\n").removed[0].at, 2);
    assert_eq!(of("a\nb", "a").removed[0].at, 1);
    assert_eq!(of("a\nb\n", "b\n").removed[0].at, 0);
    assert_eq!(of("all of it\n", "").removed[0].at, 0);
}

#[test]
fn multi_byte_text_stays_on_character_boundaries() {
    let older = "naïve café — 日本語のテキスト 🎉 end\n";
    let shown = "naïve cafés — テキスト 🎈 end\n";
    let found = of(older, shown);
    for range in &found.added {
        assert!(shown.get(range.clone()).is_some(), "{range:?}");
    }
    for removal in &found.removed {
        assert!(shown.is_char_boundary(removal.at));
    }
    assert!(!found.added.is_empty() && !found.removed.is_empty());
}

#[test]
fn a_very_long_line_is_marked_where_it_differs() {
    let older = format!("{} old {}\n", "a ".repeat(800), "b ".repeat(10));
    let shown = older.replace(" old ", " new ");
    let found = of(&older, &shown);
    assert_eq!(found.added.len(), 1);
    assert_eq!(&shown[found.added[0].clone()], "new");
    assert_eq!(found.removed[0].text, "old");
}

#[test]
fn a_long_removal_is_shortened_in_its_tooltip() {
    let older = format!("a\n\n{}\n\nb\n", "word ".repeat(60));
    let tip = of(&older, "a\n\nb\n").removed[0].tip();
    assert!(tip.ends_with('…') && tip.chars().count() < 100, "{tip}");
}

#[test]
fn every_range_is_safe_on_random_texts() {
    let pieces = [
        "a", " ", "\n", "é", "*", "# ", "- ", "🎉", "word ", "|", "$",
    ];
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..3000 {
        let mut text = || {
            let len = next(30);
            (0..len)
                .map(|_| pieces[next(pieces.len())])
                .collect::<String>()
        };
        let (older, shown) = (text(), text());
        let found = of(&older, &shown);
        for range in found.added.iter().chain(&found.blocks) {
            assert!(shown.get(range.clone()).is_some(), "{older:?} {shown:?}");
        }
        for removal in &found.removed {
            assert!(shown.is_char_boundary(removal.at), "{older:?} {shown:?}");
            assert!(
                older.get(removal.old.clone()).is_some(),
                "{older:?} {shown:?}"
            );
        }
    }
}
