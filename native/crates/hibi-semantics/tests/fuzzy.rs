use hibi_semantics::fuzzy::{Target, fuzzy_match, rank_targets, utf16_to_byte_ranges};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vectors {
    matches: Vec<MatchVector>,
    rankings: Vec<RankingVector>,
}

#[derive(Deserialize)]
struct MatchVector {
    name: String,
    path: String,
    query: String,
    #[serde(rename = "isOpenTab")]
    is_open_tab: bool,
    #[serde(rename = "recencyRank")]
    recency_rank: Option<u32>,
    expected: Option<Expected>,
}

#[derive(Deserialize)]
struct Expected {
    score: f64,
    spans: Vec<(usize, usize)>,
    #[serde(rename = "nameSpans")]
    name_spans: Vec<(usize, usize)>,
}

#[derive(Deserialize)]
struct RankingVector {
    name: String,
    query: String,
    limit: usize,
    targets: Vec<TargetVector>,
    expected: Vec<RankedVector>,
}

#[derive(Deserialize)]
struct TargetVector {
    path: String,
    #[serde(rename = "isOpenTab")]
    is_open_tab: bool,
    #[serde(rename = "recencyRank")]
    recency_rank: Option<u32>,
}

#[derive(Deserialize)]
struct RankedVector {
    path: String,
    #[serde(flatten)]
    expected: Expected,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("fuzzy_vectors.json")).unwrap()
}

fn target(path: &str, is_open_tab: bool, recency_rank: Option<u32>) -> Target {
    Target::new(path)
        .open_tab(is_open_tab)
        .recency(recency_rank)
}

#[test]
fn matches_agree_with_hibi_fuzzy_match() {
    for v in vectors().matches {
        let t = target(&v.path, v.is_open_tab, v.recency_rank);
        let actual = fuzzy_match(&v.query, &t);
        match (&v.expected, &actual) {
            (None, None) => {}
            (Some(e), Some(a)) => {
                assert_eq!(a.score, e.score, "{} score", v.name);
                assert_eq!(a.spans, e.spans, "{} spans", v.name);
                assert_eq!(a.name_spans, e.name_spans, "{} name spans", v.name);
            }
            _ => panic!(
                "{}: expected {:?}, got {:?}",
                v.name,
                v.expected.is_some(),
                actual
            ),
        }
    }
}

#[test]
fn rankings_agree_with_hibi_rank_fuzzy_targets() {
    for v in vectors().rankings {
        let targets: Vec<_> = v
            .targets
            .iter()
            .map(|t| target(&t.path, t.is_open_tab, t.recency_rank))
            .collect();
        let ranked = rank_targets(&v.query, &targets, v.limit);
        let actual: Vec<_> = ranked
            .iter()
            .map(|(i, m)| (targets[*i].path.as_str(), m.score))
            .collect();
        let expected: Vec<_> = v
            .expected
            .iter()
            .map(|r| (r.path.as_str(), r.expected.score))
            .collect();
        assert_eq!(actual, expected, "{}", v.name);
        for ((_, m), r) in ranked.iter().zip(&v.expected) {
            assert_eq!(m.spans, r.expected.spans, "{} {}", v.name, r.path);
            assert_eq!(m.name_spans, r.expected.name_spans, "{} {}", v.name, r.path);
        }
    }
}

#[test]
fn spans_convert_to_byte_ranges_of_the_original_text() {
    let path = "notes/😀 Daily Log.md";
    let m = fuzzy_match("daily log", &Target::new(path)).unwrap();
    let marked: Vec<_> = utf16_to_byte_ranges(path, &m.spans)
        .into_iter()
        .map(|r| &path[r])
        .collect();
    assert_eq!(marked, ["Daily", "Log"]);
    // A span inside a surrogate pair snaps outward instead of splitting the character.
    assert_eq!(
        utf16_to_byte_ranges("a😀b", &[(2, 3)]),
        std::slice::from_ref(&(1..5))
    );
    assert!(utf16_to_byte_ranges("ab", &[(5, 9)]).is_empty());
}
