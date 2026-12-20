//! The status bar's word and character counts (the Electron word-count addon's status item).

use hibi_semantics::{TextCount, count_text};

pub const TOOLTIP: &str = "The count includes formatting syntax. Spaces and line breaks count as characters, and each emoji counts as one.";

/// Counting walks every word boundary, so the last result is kept. A line break ends a word and
/// a character, so after an edit only the lines that changed are counted again.
#[derive(Default)]
pub struct Counter {
    note: usize,
    text: String,
    counts: Option<TextCount>,
}

impl Counter {
    pub fn count(&mut self, note: usize, text: &str) -> TextCount {
        let counts = match self.counts {
            Some(counts) if self.note == note && self.text == text => return counts,
            Some(counts) if self.note == note => {
                let (start, end) = changed_lines(&self.text, text);
                let old = count_text(&self.text[start..self.text.len() - end]);
                let new = count_text(&text[start..text.len() - end]);
                TextCount {
                    words: counts.words - old.words + new.words,
                    characters: counts.characters - old.characters + new.characters,
                }
            }
            _ => count_text(text),
        };
        self.note = note;
        self.text.clear();
        self.text.push_str(text);
        self.counts = Some(counts);
        counts
    }
}

/// How much whole lines at the start and end of two texts have in common.
fn changed_lines(old: &str, new: &str) -> (usize, usize) {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let start = a[..same]
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    let (a, b) = (&a[start..], &b[start..]);
    let same = a.iter().rev().zip(b.iter().rev());
    let same = same.take_while(|(x, y)| x == y).count();
    // The shared end starts after a line break that is itself shared.
    let tail = &a[a.len() - same..];
    let end = tail
        .iter()
        .position(|b| *b == b'\n')
        .map_or(0, |i| same - i - 1);
    (start, end)
}

fn group(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `1,234 words · 5,678 characters`, as the addon words it (`toLocaleString`, singular for one).
pub fn label(counts: TextCount) -> String {
    let noun = |n: usize, one: &str, many: &str| {
        format!("{} {}", group(n), if n == 1 { one } else { many })
    };
    format!(
        "{} · {}",
        noun(counts.words, "word", "words"),
        noun(counts.characters, "character", "characters")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_match_the_addon() {
        let counts = |words, characters| TextCount { words, characters };
        assert_eq!(label(counts(0, 0)), "0 words · 0 characters");
        assert_eq!(label(counts(1, 1)), "1 word · 1 character");
        assert_eq!(
            label(counts(1234, 5_678_901)),
            "1,234 words · 5,678,901 characters"
        );
    }

    #[test]
    fn the_cache_follows_the_text() {
        let mut counter = Counter::default();
        assert_eq!(counter.count(0, "one two").words, 2);
        assert_eq!(counter.count(0, "one two").words, 2);
        assert_eq!(counter.count(0, "one two three").words, 3);
        assert_eq!(counter.count(1, "one two three").words, 3);
    }

    #[test]
    fn edits_count_like_the_whole_text() {
        let mut counter = Counter::default();
        let mut text = "One two\r\nthree 🌿 e\u{301}\n\nfour\n\u{301}five-six\nseven".to_owned();
        let pieces = [
            "a", " ", "\n", "\r", "\r\n", "é", "\u{301}", "🌿", "\u{200d}", "b\nc", "日本", "",
        ];
        for step in 0..4000usize {
            let boundary = |mut at: usize| {
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            let from = boundary(step * 7919 % (text.len() + 1));
            let to = boundary((from + step * 31 % 5).min(text.len())).max(from);
            text.replace_range(from..to, pieces[step * 104_729 % pieces.len()]);
            assert_eq!(counter.count(0, &text), count_text(&text), "step {step}");
        }
    }
}
