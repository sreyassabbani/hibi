use icu_properties::{CodePointMapData, props::WordBreak};
use icu_segmenter::{GraphemeClusterSegmenter, WordSegmenter};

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
    let segmenter = WordSegmenter::new_dictionary(Default::default());
    let properties = CodePointMapData::<WordBreak>::new();
    let mut start = 0;
    let words = segmenter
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
                        properties.get(ch),
                        WordBreak::ALetter
                            | WordBreak::HebrewLetter
                            | WordBreak::Numeric
                            | WordBreak::Katakana
                    )
                })
        })
        .count();
    let characters = GraphemeClusterSegmenter::new()
        .segment_str(text)
        .skip(1)
        .count();
    TextCount { words, characters }
}
