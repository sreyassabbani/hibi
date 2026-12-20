//! The status bar's word and character counts (the Electron word-count addon's status item).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use hibi_semantics::{TextCount, count_text};

pub const TOOLTIP: &str = "The count includes formatting syntax. Spaces and line breaks count as characters, and each emoji counts as one.";

/// Counting walks every word boundary, so a frame that only moves the pointer reuses the last
/// result. The key is the note, its length and a hash of its text.
#[derive(Default)]
pub struct Counter {
    key: Option<(usize, usize, u64)>,
    counts: Option<TextCount>,
}

impl Counter {
    pub fn count(&mut self, note: usize, text: &str) -> TextCount {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        let key = (note, text.len(), hasher.finish());
        match self.counts {
            Some(counts) if self.key == Some(key) => counts,
            _ => {
                let counts = count_text(text);
                self.key = Some(key);
                self.counts = Some(counts);
                counts
            }
        }
    }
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
}
