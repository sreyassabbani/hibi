//! Fuzzy file matching shared by quick open and the command palette.
//!
//! This is a port of Hibi's `src/shared/fuzzy-match.ts`. Positions, scores and ranking match the
//! TypeScript version, so everything works in UTF-16 code units the way JavaScript strings do.
//! Use [`utf16_to_byte_ranges`] to turn a span into a range of the original `&str`.

use std::cmp::Ordering;
use std::ops::Range;
use std::sync::LazyLock;

use icu_collator::{Collator, CollatorBorrowed};

static COLLATOR: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
    Collator::try_new(Default::default(), Default::default()).expect("compiled collation data")
});

/// A half-open range of UTF-16 code units.
pub type Span = (usize, usize);

const NEG_INF: i64 = -1_000_000_000;
const GAP_PENALTY: i64 = 2;
const CONSECUTIVE_BONUS: i64 = 70;
const MAX_DP_QUERY: usize = 64;
const MAX_DP_PATH: usize = 512;

/// A candidate path, folded once so that many queries can be tried against it.
#[derive(Clone, Debug)]
pub struct Target {
    pub path: String,
    path16: Vec<u16>,
    folded_path: Vec<u16>,
    folded_name: Vec<u16>,
    name_start: usize,
    pub is_open_tab: bool,
    pub recency_rank: Option<u32>,
}

impl Target {
    pub fn new(path: &str) -> Self {
        let folded_path: Vec<u16> = fold(path).encode_utf16().collect();
        let name_start = folded_path
            .iter()
            .rposition(|&unit| unit == b'/' as u16)
            .map_or(0, |slash| slash + 1);
        Self {
            path: path.to_owned(),
            path16: path.encode_utf16().collect(),
            folded_name: folded_path[name_start..].to_vec(),
            folded_path,
            name_start,
            is_open_tab: false,
            recency_rank: None,
        }
    }

    pub fn open_tab(mut self, is_open_tab: bool) -> Self {
        self.is_open_tab = is_open_tab;
        self
    }

    pub fn recency(mut self, rank: Option<u32>) -> Self {
        self.recency_rank = rank;
        self
    }

    /// Where the file name begins in the path, in UTF-16 units.
    pub fn name_start(&self) -> usize {
        self.name_start
    }

    fn prior_boost(&self) -> f64 {
        let mut boost = 0.0;
        if self.is_open_tab {
            boost += 400.0;
        }
        if let Some(rank) = self.recency_rank {
            boost += (250.0 - f64::from(rank) * 15.0).max(0.0);
        }
        boost
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Match {
    pub score: f64,
    /// Merged matched ranges of the path.
    pub spans: Vec<Span>,
    /// The same ranges relative to the file name.
    pub name_spans: Vec<Span>,
}

/// Lowercases like `foldSearchText`: `toLowerCase`, then Greek final sigma becomes sigma.
fn fold(text: &str) -> String {
    text.to_lowercase().replace('ς', "σ")
}

/// ECMAScript `\s`, which `String.prototype.trim` and `split(/\s+/)` use.
fn js_space(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

fn is_subsequence(needle: &[u16], haystack: &[u16]) -> bool {
    let mut pos = 0;
    for ch in needle {
        match haystack[pos..].iter().position(|unit| unit == ch) {
            Some(found) => pos += found + 1,
            None => return false,
        }
    }
    true
}

fn is_boundary(unit: u16) -> bool {
    matches!(unit, 0x2F | 0x2D | 0x5F | 0x20 | 0x2E)
}

fn char_scores(target: &Target, out: &mut Vec<i64>) {
    let folded = &target.folded_path;
    let upper = |unit: Option<&u16>| unit.is_some_and(|&u| (0x41..=0x5A).contains(&u));
    let lower = |unit: Option<&u16>| unit.is_some_and(|&u| (0x61..=0x7A).contains(&u));
    out.clear();
    out.extend((0..folded.len()).map(|j| {
        let mut score = if j >= target.name_start { 25 } else { 5 };
        if j == target.name_start {
            score += 120;
        } else if j == 0 {
            score += 90;
        } else {
            let prev = folded[j - 1];
            if prev == 0x2F {
                score += 90;
            } else if is_boundary(prev) {
                score += 80;
            } else if upper(target.path16.get(j)) && lower(target.path16.get(j - 1)) {
                score += 60;
            }
        }
        score
    }));
}

/// Buffers reused from one target to the next.
#[derive(Default)]
struct Scratch {
    scores: Vec<i64>,
    prev_row: Vec<i64>,
    curr_row: Vec<i64>,
    back: Vec<i32>,
    /// Matched positions of every token so far.
    indices: Vec<usize>,
}

/// Appends the leftmost match of `token` to `indices` and returns its score.
fn greedy(token: &[u16], target: &Target, scores: &[i64], indices: &mut Vec<usize>) -> Option<i64> {
    let base = indices.len();
    let mut pos = 0;
    let mut score = 0;
    for (i, ch) in token.iter().enumerate() {
        let found = pos + target.folded_path[pos..].iter().position(|u| u == ch)?;
        if i > 0 {
            let prev = indices[base + i - 1];
            if found == prev + 1 {
                score += CONSECUTIVE_BONUS;
            } else {
                score -= (found - prev - 1) as i64 * GAP_PENALTY;
            }
        }
        score += scores[found];
        indices.push(found);
        pos = found + 1;
    }
    Some(score)
}

/// Appends the best match of a non-empty `token` to `scratch.indices` and returns its score.
/// The token must be a subsequence of the path, and `scratch.scores` the path's scores.
fn match_token(token: &[u16], target: &Target, scratch: &mut Scratch) -> Option<i64> {
    let Scratch {
        scores,
        prev_row,
        curr_row,
        back,
        indices,
    } = scratch;
    let path = &target.folded_path;
    let (m, n) = (token.len(), path.len());
    if m > MAX_DP_QUERY || n > MAX_DP_PATH {
        return greedy(token, target, scores, indices);
    }

    prev_row.clear();
    prev_row.resize(n, NEG_INF);
    curr_row.clear();
    curr_row.resize(n, NEG_INF);
    back.clear();
    back.resize(m * n, -1);
    for j in 0..n {
        if path[j] == token[0] {
            prev_row[j] = scores[j];
        }
    }
    for (i, &ch) in token.iter().enumerate().take(m).skip(1) {
        curr_row.fill(NEG_INF);
        let mut running_max = NEG_INF;
        let mut running_idx = -1i32;
        let offset = i * n;
        for j in 0..n {
            let prev_at_j = prev_row[j];
            if path[j] == ch {
                let char_score = scores[j];
                let mut best = NEG_INF;
                let mut best_prev = -1i32;
                if running_max > NEG_INF {
                    best = running_max - GAP_PENALTY * (j as i64 - 1) + char_score;
                    best_prev = running_idx;
                }
                if j > 0 {
                    let prev_left = prev_row[j - 1];
                    if prev_left > NEG_INF {
                        let consecutive = prev_left + CONSECUTIVE_BONUS + char_score;
                        if consecutive > best {
                            best = consecutive;
                            best_prev = j as i32 - 1;
                        }
                    }
                }
                curr_row[j] = best;
                back[offset + j] = best_prev;
            }
            if prev_at_j > NEG_INF {
                let candidate = prev_at_j + GAP_PENALTY * j as i64;
                if candidate > running_max {
                    running_max = candidate;
                    running_idx = j as i32;
                }
            }
        }
        std::mem::swap(prev_row, curr_row);
    }

    let mut best_end = None;
    let mut best_score = NEG_INF;
    for (j, &score) in prev_row.iter().enumerate() {
        if score > best_score {
            best_score = score;
            best_end = Some(j);
        }
    }
    let mut cur = best_end? as i32;
    let base = indices.len();
    indices.resize(base + m, 0);
    for i in (0..m).rev() {
        indices[base + i] = cur.max(0) as usize;
        if i > 0 {
            cur = back[i * n + cur.max(0) as usize];
        }
    }
    Some(best_score)
}

fn indices_to_spans(sorted: &mut [usize]) -> Vec<Span> {
    sorted.sort_unstable();
    let Some(&first) = sorted.first() else {
        return Vec::new();
    };
    let mut spans = Vec::new();
    let (mut start, mut end) = (first, first + 1);
    for &idx in &sorted[1..] {
        if idx < end {
            continue;
        }
        if idx == end {
            end = idx + 1;
        } else {
            spans.push((start, end));
            start = idx;
            end = idx + 1;
        }
    }
    spans.push((start, end));
    spans
}

/// A query folded, split and encoded once for every target it is tried against.
struct Query {
    /// The whole trimmed query. Empty when there is nothing to match.
    whole: Vec<u16>,
    tokens: Vec<Vec<u16>>,
}

impl Query {
    fn new(query: &str) -> Self {
        let folded = fold(query);
        let trimmed = folded.trim_matches(js_space);
        Self {
            whole: trimmed.encode_utf16().collect(),
            tokens: trimmed
                .split(js_space)
                .filter(|token| !token.is_empty())
                .map(|token| token.encode_utf16().collect())
                .collect(),
        }
    }
}

/// Scores `query` against `target`, or returns `None` when it does not match.
pub fn fuzzy_match(query: &str, target: &Target) -> Option<Match> {
    fuzzy_match_prepared(&Query::new(query), target, &mut Scratch::default())
}

fn fuzzy_match_prepared(query: &Query, target: &Target, scratch: &mut Scratch) -> Option<Match> {
    let (path, name) = (&target.folded_path, &target.folded_name);
    let whole = &query.whole;
    if whole.is_empty() {
        return Some(Match {
            score: target.prior_boost() - path.len() as f64 * 0.1 - name.len() as f64 * 0.2,
            spans: Vec::new(),
            name_spans: Vec::new(),
        });
    }
    // Reject most targets before scoring any of their characters.
    if !query.tokens.iter().all(|token| is_subsequence(token, path)) {
        return None;
    }

    char_scores(target, &mut scratch.scores);
    scratch.indices.clear();
    let mut score = 0i64;
    for token in &query.tokens {
        score += match_token(token, target, scratch)?;
    }

    if path == whole {
        score += 12000;
    } else if name == whole {
        score += 10000;
    } else if name.starts_with(whole) {
        score += 5000;
    } else if path.starts_with(whole) {
        score += 3500;
    }
    let indices = &mut scratch.indices;
    if !indices.is_empty() && indices.iter().all(|&i| i >= target.name_start) {
        score += 2000;
    }

    let mut score = score as f64;
    score += target.prior_boost();
    score -= path.len() as f64 * 0.1 + name.len() as f64 * 0.2;

    let spans = indices_to_spans(indices);
    let name_spans = spans
        .iter()
        .filter(|&&(_, end)| end > target.name_start)
        .map(|&(start, end)| {
            (
                start.saturating_sub(target.name_start),
                end - target.name_start,
            )
        })
        .collect();
    Some(Match {
        score,
        spans,
        name_spans,
    })
}

/// Matches every target and sorts best first, like `rankFuzzyTargets`. Returns indices into
/// `targets` with their matches. Ties break on the folded file name and then the path, in
/// the order `String.prototype.localeCompare` gives.
pub fn rank_targets(query: &str, targets: &[Target], limit: usize) -> Vec<(usize, Match)> {
    let query = Query::new(query);
    let mut scratch = Scratch::default();
    let mut results: Vec<(usize, Match)> = targets
        .iter()
        .enumerate()
        .filter_map(|(i, target)| {
            fuzzy_match_prepared(&query, target, &mut scratch).map(|m| (i, m))
        })
        .collect();
    // A total order: the last tie-break keeps equal targets in the order they were given.
    let order = |(i, left): &(usize, Match), (j, right): &(usize, Match)| {
        let (a, b) = (&targets[*i], &targets[*j]);
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(Ordering::Equal)
            .then_with(|| COLLATOR.compare_utf16(&a.folded_name, &b.folded_name))
            .then_with(|| COLLATOR.compare(&a.path, &b.path))
            .then_with(|| i.cmp(j))
    };
    if limit == 0 {
        results.clear();
    } else if results.len() > limit {
        results.select_nth_unstable_by(limit, order);
        results.truncate(limit);
    }
    results.sort_unstable_by(order);
    results
}

/// Converts UTF-16 spans to byte ranges of `text`, clamped to its length and snapped to
/// character boundaries.
pub fn utf16_to_byte_ranges(text: &str, spans: &[Span]) -> Vec<Range<usize>> {
    // In ASCII a UTF-16 unit is a byte, so there is nothing to look up.
    if text.is_ascii() {
        return spans
            .iter()
            .filter_map(|&(start, end)| {
                let range = start.min(text.len())..end.min(text.len());
                (range.start < range.end).then_some(range)
            })
            .collect();
    }
    let mut offsets = Vec::with_capacity(text.len() + 1);
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        offsets.push((units, byte));
        units += ch.len_utf16();
    }
    offsets.push((units, text.len()));
    // Snap a unit offset inside a character to the character's start or end.
    let byte_at = |unit: usize, round_up: bool| {
        let i = offsets.partition_point(|&(u, _)| u < unit);
        match offsets.get(i) {
            Some(&(u, byte)) if u == unit || round_up => byte,
            Some(_) if i > 0 => offsets[i - 1].1,
            Some(&(_, byte)) => byte,
            None => text.len(),
        }
    };
    spans
        .iter()
        .filter_map(|&(start, end)| {
            let range = byte_at(start, false)..byte_at(end, true);
            (range.start < range.end).then_some(range)
        })
        .collect()
}
