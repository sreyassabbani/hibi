use hibi_semantics::fuzzy::{Match, Target, fuzzy_match, rank_targets, utf16_to_byte_ranges};
use hibi_semantics::{TextCount, count_text};

fn counts(text: &str) -> (usize, usize) {
    let TextCount { words, characters } = count_text(text);
    (words, characters)
}

#[test]
fn counts_edge_cases() {
    assert_eq!(counts(""), (0, 0));
    assert_eq!(counts("\r\n\r\n"), (0, 2));
    assert_eq!(counts("\n\r"), (0, 2));
    assert_eq!(counts("a\r\nb"), (2, 3));
    assert_eq!(counts("___"), (1, 3));
    assert_eq!(counts("can't e.g. 3,14 a_b"), (4, 19));
    assert_eq!(counts("😀"), (0, 1));
    assert_eq!(counts("👨‍👩‍👧‍👦 🇯🇵 👍🏽"), (0, 5));
    assert_eq!(counts("e\u{301}"), (1, 1));
    assert_eq!(counts("cafe\u{301} ok"), (2, 7));
    assert_eq!(counts("Καλημέρας κόσμος"), (2, 16));
    // Dictionary breaks: neither script puts spaces between words.
    assert!(counts("我们喜欢编写软件").0 > 1);
    assert!(counts("ภาษาไทยง่ายนิดเดียว").0 > 1);
}

/// What `rank_targets` must return: every match, stably sorted, then cut to `limit`.
fn assert_prefix_of_full_ranking(query: &str, targets: &[Target]) {
    let all = rank_targets(query, targets, usize::MAX);
    let each: Vec<Option<Match>> = targets.iter().map(|t| fuzzy_match(query, t)).collect();
    assert_eq!(all.len(), each.iter().flatten().count(), "{query:?}");
    for (i, m) in &all {
        assert_eq!(each[*i].as_ref(), Some(m), "{query:?}");
    }
    for limit in [0, 1, 2, 7, all.len(), all.len() + 1] {
        let limited = rank_targets(query, targets, limit);
        assert_eq!(limited, all[..limit.min(all.len())], "{query:?} {limit}");
    }
}

#[test]
fn limits_keep_the_order_of_the_full_ranking_through_ties() {
    // Repeated and canonically equivalent paths tie on score, name and path.
    let names = [
        "b.md",
        "a.md",
        "é.md",
        "e\u{301}.md",
        "a.md",
        "A.md",
        "ς.md",
        "σ.md",
    ];
    let targets: Vec<_> = (0..200)
        .map(|i| {
            Target::new(&format!("dir{}/{}", i % 3, names[i % names.len()]))
                .recency((i % 11 == 0).then_some((i % 4) as u32))
        })
        .collect();
    for query in ["", "  \u{3000}", "a", "md", "d md", "é", "Σ", "zzz"] {
        assert_prefix_of_full_ranking(query, &targets);
    }
    let tied = [Target::new("same.md"), Target::new("same.md")];
    let order: Vec<_> = rank_targets("same", &tied, 2).iter().map(|r| r.0).collect();
    assert_eq!(order, [0, 1]);
    assert!(rank_targets("same", &[], 5).is_empty());
}

#[test]
fn long_queries_and_paths_score_the_same_with_reused_buffers() {
    // Lengths on both sides of the DP limits, longest first so buffers are left dirty.
    let targets: Vec<_> = [600, 513, 512, 80, 3, 511, 65, 64, 0]
        .iter()
        .map(|&len| Target::new(&format!("{}/a-b_c.md", "abc ".repeat(len / 4 + 1))))
        .chain([Target::new(&"a".repeat(513)), Target::new("")])
        .collect();
    for query in [
        "a".repeat(64),
        "a".repeat(65),
        "abc".repeat(30),
        "abc md b".to_owned(),
        format!("{} c", "a".repeat(70)),
    ] {
        assert_prefix_of_full_ranking(&query, &targets);
    }
}

#[test]
fn final_sigma_and_astral_names_match() {
    let target = Target::new("notes/ΟΔΟΣ 😀.md");
    for query in ["οδος", "οδοσ", "ΟΔΟΣ", "😀"] {
        assert!(fuzzy_match(query, &target).is_some(), "{query}");
    }
    let m = fuzzy_match("οδος 😀", &target).unwrap();
    let marked: Vec<_> = utf16_to_byte_ranges(&target.path, &m.spans)
        .into_iter()
        .map(|r| &target.path[r])
        .collect();
    assert_eq!(marked, ["ΟΔΟΣ", "😀"]);
}

#[test]
fn byte_ranges_of_ascii_are_clamped_and_never_empty() {
    assert_eq!(
        utf16_to_byte_ranges("abc", &[(0, 2), (2, 9), (3, 4), (1, 1), (2, 1)]),
        [0..2, 2..3]
    );
    assert!(utf16_to_byte_ranges("", &[(0, 1)]).is_empty());
}
