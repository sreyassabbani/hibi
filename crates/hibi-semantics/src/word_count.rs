use std::sync::LazyLock;

use icu_properties::{CodePointMapData, CodePointMapDataBorrowed, props::WordBreak};
use icu_segmenter::{
    GraphemeClusterSegmenter, GraphemeClusterSegmenterBorrowed, WordSegmenter,
    WordSegmenterBorrowed,
};

static WORDS: LazyLock<WordSegmenterBorrowed<'static>> =
    LazyLock::new(|| WordSegmenter::new_dictionary(Default::default()));
const WORD_BREAK: CodePointMapDataBorrowed<'static, WordBreak> = CodePointMapData::new();
const GRAPHEMES: GraphemeClusterSegmenterBorrowed<'static> = GraphemeClusterSegmenter::new();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextCount {
    pub words: usize,
    pub characters: usize,
}

/// Counts word-like segments and extended grapheme clusters in the supplied text.
///
/// Pass the raw source for source-view counts, or projected visible text for
/// formatted counts. This corresponds to Hibi's count.ts, with ICU4X dictionary
/// and Unicode data in place of the JavaScript runtime's ICU data. Word
/// boundaries can differ, particularly at mixed-script seams.
pub fn count_text(text: &str) -> TextCount {
    if text.is_ascii() {
        count_ascii(text.as_bytes())
    } else {
        count_unicode(text)
    }
}

/// The counts `count_unicode` gives for ASCII, by the few word boundary rules that reach it.
/// The tests compare the two over every short ASCII string.
fn count_ascii(text: &[u8]) -> TextCount {
    let in_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    // Whether `mid` holds `before` and `after` together in one word.
    let joins = |before: u8, mid: u8, after: u8| {
        (before.is_ascii_alphabetic()
            && after.is_ascii_alphabetic()
            && matches!(mid, b'.' | b'\'' | b':'))
            || (before.is_ascii_digit()
                && after.is_ascii_digit()
                && matches!(mid, b'.' | b'\'' | b',' | b';'))
    };
    let (mut words, mut crlf, mut counted) = (0, 0, false);
    for (i, &byte) in text.iter().enumerate() {
        if in_word(byte) {
            // Underscores alone make a word too.
            if !counted {
                words += 1;
                counted = true;
            }
        } else {
            let inside = i > 0
                && text
                    .get(i + 1)
                    .is_some_and(|&next| joins(text[i - 1], byte, next));
            counted &= inside;
            if byte == b'\n' && i > 0 && text[i - 1] == b'\r' {
                crlf += 1;
            }
        }
    }
    TextCount {
        words,
        characters: text.len() - crlf,
    }
}

fn count_unicode(text: &str) -> TextCount {
    let mut start = 0;
    let words = WORDS
        .segment_str(text)
        .iter_with_word_type()
        .skip(1) // The initial boundary precedes every segment.
        .filter(|&(end, kind)| {
            let segment = &text[start..end];
            start = end;
            // ICU4X can leave a word segment unclassified after an
            // ignored character such as a combining mark or joiner.
            kind.is_word_like()
                || segment.chars().any(|ch| {
                    matches!(
                        WORD_BREAK.get(ch),
                        WordBreak::ALetter
                            | WordBreak::HebrewLetter
                            | WordBreak::Numeric
                            | WordBreak::Katakana
                    )
                })
        })
        .count();
    let characters = GRAPHEMES.segment_str(text).skip(1).count();
    TextCount { words, characters }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(bytes: &[u8]) {
        let text = std::str::from_utf8(bytes).unwrap();
        assert_eq!(count_ascii(bytes), count_unicode(text), "{text:?}");
    }

    fn every_string(alphabet: &[u8], len: usize, buffer: &mut Vec<u8>) {
        check(buffer);
        if len > 0 {
            for &byte in alphabet {
                buffer.push(byte);
                every_string(alphabet, len - 1, buffer);
                buffer.pop();
            }
        }
    }

    #[test]
    fn ascii_counts_match_icu_for_every_pair_and_triple() {
        let all: Vec<u8> = (0..128).collect();
        every_string(&all, 3, &mut Vec::new());
    }

    #[test]
    fn ascii_counts_match_icu_for_short_strings_of_each_class() {
        every_string(b"aZ19_.,:;'\" -\r\n\t@", 5, &mut Vec::new());
        every_string(b"a1_.':, ", 7, &mut Vec::new());
    }

    #[test]
    fn ascii_counts_match_icu_for_random_long_strings() {
        let alphabet =
            b"abcXYZ0123456789__..,,::;;''\"\" --\r\n\t\x0b\x0c\0!?()[]{}<>#*+=/\\|`~@$%^&";
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        for _ in 0..50_000 {
            let len = next() % 80;
            let text: Vec<u8> = (0..len)
                .map(|_| alphabet[next() % alphabet.len()])
                .collect();
            check(&text);
        }
    }
}
