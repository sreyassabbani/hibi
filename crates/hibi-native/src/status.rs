//! The status bar's word and character counts (the Electron word-count addon's status item).

use hibi_semantics::{TextCount, count_text};
use hibi_theme::{Colors, metrics};
use rune::{El, TextEdit, Tx, col, text};
use rune_kit::{Dialog, Kit};

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::{State, UI, color};

pub fn toggle(s: &mut State, _: &mut Tx) {
    if s.zen && !s.ui.open {
        s.ui.word_count_open = s.active_note().is_some();
    } else if !crate::settings::change(s, |prefs| prefs.status_bar = !prefs.status_bar)
        && !s.ui.open
    {
        s.error = s.ui.error.clone();
    }
}

pub fn counts(s: &State, note: usize) -> TextCount {
    let edit = &s.notes[note].edit;
    let mut counter = s.ui.counter.borrow_mut();
    if edit.has_any_selection() {
        counter.count_selection(note, edit)
    } else {
        counter.count_edit(note, edit)
    }
}

fn selected_count(edit: &TextEdit) -> TextCount {
    if !edit.has_extra_carets() {
        return count_text(edit.selected());
    }
    edit.carets().into_iter().fold(
        TextCount {
            words: 0,
            characters: 0,
        },
        |mut total, caret| {
            let start = caret.anchor.min(caret.focus);
            let end = caret.anchor.max(caret.focus);
            let count = count_text(&edit.text[start..end]);
            total.words += count.words;
            total.characters += count.characters;
            total
        },
    )
}

pub fn overlay(s: &State, theme: &Colors, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(note) = s.active_note() else {
        return;
    };
    let title = if s.notes[note].edit.has_any_selection() {
        "Selection word count"
    } else {
        "Word count"
    };
    Dialog::new("word-count-dialog", title)
        .open(true)
        .width(300.0)
        .fit()
        .click_outside(true)
        .on_close_tx(|s: &mut State, tx: &mut Tx| {
            s.ui.word_count_open = false;
            tx.focus(s.editor(), false);
        })
        .child(
            col().padding(metrics::SPACE_4).child(
                text(label(counts(s, note)))
                    .key("zen-word-count-label")
                    .font(UI)
                    .color(color(theme.ink)),
            ),
        )
        .build(kit, overlays);
}

pub const TOOLTIP: &str = "The count includes formatting syntax. Spaces and line breaks count as characters, and each emoji counts as one.";

/// Which selections a count was of: note, model, revision, the primary selection and a hash of
/// the others.
type Selected = (usize, u64, u64, usize, usize, u64);

/// Counting walks every word boundary, so the last results are kept. A line break ends a word and
/// a character, so after an edit only the lines that changed are counted again.
#[derive(Default)]
pub struct Counter {
    note: usize,
    /// The text `counts` are of. An edit's splice alone doesn't say what it took out.
    text: String,
    counts: Option<TextCount>,
    /// The model and revision `text` was read from, so an unchanged note isn't compared.
    version: Option<(u64, u64)>,
    selection: Option<(Selected, TextCount)>,
}

impl Counter {
    /// [`Self::count`] for an editor: free while its revision stands, and a single splice is
    /// applied without comparing the texts.
    pub fn count_edit(&mut self, note: usize, edit: &TextEdit) -> TextCount {
        let version = (edit.model_id(), edit.content_revision());
        if self.note == note
            && self.version == Some(version)
            && let Some(counts) = self.counts
        {
            return counts;
        }
        let counts = self
            .splice(note, edit)
            .unwrap_or_else(|| self.count(note, &edit.text));
        self.version = Some(version);
        counts
    }

    /// Recounts the lines of the one replacement made since `version`.
    fn splice(&mut self, note: usize, edit: &TextEdit) -> Option<TextCount> {
        let counts = self.counts.filter(|_| self.note == note)?;
        let delta = edit.last_edit()?;
        let (at, removed, inserted) = (
            delta.at as usize,
            delta.removed as usize,
            delta.inserted as usize,
        );
        if self.version != Some((edit.model_id(), delta.prev_rev))
            || delta.new_rev != edit.content_revision()
            || self.text.len() + inserted != edit.text.len() + removed
        {
            return None;
        }
        let added = edit.text.get(at..at + inserted)?;
        self.text.get(at..at + removed)?;
        let start = self.text.get(..at)?.rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[at + removed..]
            .find('\n')
            .map_or(self.text.len(), |i| at + removed + i + 1);
        let old = count_text(&self.text[start..end]);
        let new = count_text(edit.text.get(start..end - removed + inserted)?);
        self.text.replace_range(at..at + removed, added);
        let counts = TextCount {
            words: counts.words - old.words + new.words,
            characters: counts.characters - old.characters + new.characters,
        };
        self.counts = Some(counts);
        Some(counts)
    }

    /// The count of what `edit` has selected.
    pub fn count_selection(&mut self, note: usize, edit: &TextEdit) -> TextCount {
        let mut others = DefaultHasher::new();
        for (anchor, focus, _) in edit.secondary_carets() {
            (anchor, focus).hash(&mut others);
        }
        let key = (
            note,
            edit.model_id(),
            edit.content_revision(),
            edit.anchor,
            edit.focus,
            others.finish(),
        );
        if let Some((cached, counts)) = self.selection
            && cached == key
        {
            return counts;
        }
        let counts = selected_count(edit);
        self.selection = Some((key, counts));
        counts
    }

    pub fn count(&mut self, note: usize, text: &str) -> TextCount {
        self.version = None;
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

    fn boundary(text: &str, at: usize) -> usize {
        text.floor_char_boundary(at.min(text.len()))
    }

    #[test]
    fn splices_count_like_the_whole_text() {
        let mut counter = Counter::default();
        let mut edit =
            TextEdit::new("One two\r\nthree 🌿 e\u{301}\n\nfour\n\u{301}five-six\nseven");
        let pieces = [
            "a", " ", "\n", "\r", "\r\n", "é", "\u{301}", "🌿", "\u{200d}", "b\nc", "日本", "",
        ];
        counter.count_edit(0, &edit);
        let mut spliced = 0;
        for step in 0..4000usize {
            let from = boundary(&edit.text, step * 7919 % (edit.text.len() + 1));
            let to = boundary(&edit.text, from + step * 31 % 5).max(from);
            edit.set_selection(from, to);
            edit.insert(pieces[step * 104_729 % pieces.len()]);
            // Sometimes two edits between counts, or an undo, which have no usable splice.
            if step % 11 == 0 {
                edit.insert("x y");
            }
            if step % 13 == 0 {
                edit.undo();
            }
            let usable = edit
                .last_edit()
                .is_some_and(|d| counter.version == Some((edit.model_id(), d.prev_rev)));
            spliced += usize::from(usable);
            assert_eq!(
                counter.count_edit(0, &edit),
                count_text(&edit.text),
                "step {step}"
            );
            assert_eq!(counter.text, edit.text, "step {step}");
        }
        assert!(spliced > 2000, "{spliced} splices");
    }

    /// `cargo test --release -p hibi-native count_latency -- --ignored --nocapture`
    #[test]
    #[ignore = "release latency probe"]
    fn count_latency() {
        use std::{hint::black_box, time::Instant};
        let source = "a line of note text\n".repeat((1 << 20) / 20);
        let time = |name: &str, run: &mut dyn FnMut()| {
            let best = (0..50)
                .map(|_| {
                    let started = Instant::now();
                    run();
                    started.elapsed()
                })
                .min();
            println!("bench count 1MiB {name} {:?}", best.unwrap_or_default());
        };
        let mut edit = TextEdit::new(source);
        edit.set_caret(edit.text.len() / 2);
        let mut counter = Counter::default();
        counter.count_edit(0, &edit);
        // By text alone, as every frame was before.
        let mut by_text = Counter::default();
        by_text.count(0, &edit.text);
        time("idle by text", &mut || {
            black_box(by_text.count(0, black_box(&edit.text)));
        });
        time("idle by revision", &mut || {
            black_box(counter.count_edit(0, black_box(&edit)));
        });
        time("typed by text", &mut || {
            edit.insert("z");
            black_box(by_text.count(0, &edit.text));
        });
        counter.count_edit(0, &edit);
        time("typed by splice", &mut || {
            edit.insert("z");
            black_box(counter.count_edit(0, &edit));
        });
        edit.set_selection(0, 500 * 1024);
        time("500KiB selection counted", &mut || {
            black_box(selected_count(black_box(&edit)));
        });
        time("500KiB selection kept", &mut || {
            black_box(counter.count_selection(0, black_box(&edit)));
        });
    }

    #[test]
    fn an_unchanged_revision_is_not_read_again() {
        let mut counter = Counter::default();
        let mut edit = TextEdit::new("one two");
        assert_eq!(counter.count_edit(0, &edit).words, 2);
        // A write past Rune leaves the revision, which shows the text isn't looked at.
        edit.text.push_str(" three");
        assert_eq!(counter.count_edit(0, &edit).words, 2);
        // Another note, or a new model, is counted.
        assert_eq!(counter.count_edit(1, &edit).words, 3);
        assert_eq!(counter.count_edit(1, &TextEdit::new("just")).words, 1);
    }

    #[test]
    fn selection_counts_are_kept_until_the_selection_or_text_changes() {
        let mut counter = Counter::default();
        let mut edit = TextEdit::new("one two three\r\nfour 🌿 e\u{301}");
        edit.set_selection(0, 7);
        assert_eq!(counter.count_selection(0, &edit).words, 2);
        edit.text.replace_range(0..3, "a b");
        assert_eq!(counter.count_selection(0, &edit).words, 2, "cached");
        edit.set_selection(0, 13);
        assert_eq!(counter.count_selection(0, &edit).words, 4);
        let at = edit.text.find("four").unwrap();
        assert!(edit.add_selection(at, edit.text.len()));
        assert_eq!(
            counter.count_selection(0, &edit),
            selected_count(&edit),
            "a second caret"
        );
        assert_eq!(counter.count_selection(0, &edit).words, 6);
        edit.insert("z");
        edit.set_selection(0, 1);
        assert_eq!(counter.count_selection(0, &edit).characters, 1);
    }
}
