//! Preserve Rune's selection, IME and history across tab switches. Only the
//! redundant String is released, and only while an identical snapshot exists.
use crate::snapshot::Snapshot;
use rune::TextEdit;
use std::cell::{Cell, OnceCell};
use std::ops::{Deref, DerefMut};

pub struct Buffer {
    live: OnceCell<Box<TextEdit>>,
    parked: Cell<Option<(Box<TextEdit>, Snapshot)>>,
    checked: Cell<Option<Checked>>,
}

/// The last comparison of the live text with the saved one. Holding the snapshot keeps its
/// bytes from changing or its address from being used again while the answer is kept.
struct Checked {
    model: u64,
    revision: u64,
    saved: Snapshot,
    changed: bool,
}

impl From<TextEdit> for Buffer {
    fn from(edit: TextEdit) -> Self {
        Self {
            live: OnceCell::from(Box::new(edit)),
            parked: Cell::new(None),
            checked: Cell::new(None),
        }
    }
}

impl Buffer {
    /// Caller verified that the saved bytes equal the current edit.
    pub fn park(&mut self, saved: &Snapshot) {
        // Don't keep an unpaged copy of the saved text alive.
        self.checked.set(None);
        if let Some((_, snapshot)) = self.parked.get_mut() {
            if !snapshot.shared(saved) {
                *snapshot = saved.clone();
            }
        } else if let Some(mut edit) = self.live.take() {
            edit.text = String::new();
            self.parked.set(Some((edit, saved.clone())));
        }
    }

    pub fn changed(&self, saved: &Snapshot) -> bool {
        if let Some(edit) = self.resident() {
            // Asked several times a frame, so the texts are compared once per revision.
            let (model, revision) = (edit.model_id(), edit.content_revision());
            let checked = self
                .checked
                .take()
                .filter(|c| c.model == model && c.revision == revision && c.saved.shared(saved))
                .unwrap_or_else(|| Checked {
                    model,
                    revision,
                    saved: saved.clone(),
                    changed: edit.text != **saved,
                });
            let changed = checked.changed;
            self.checked.set(Some(checked));
            return changed;
        }
        let parked = self.parked.take().unwrap();
        let changed = !parked.1.shared(saved) && *parked.1 != **saved;
        self.parked.set(Some(parked));
        changed
    }

    pub fn resident(&self) -> Option<&TextEdit> {
        self.live.get().map(Box::as_ref)
    }
}

impl Deref for Buffer {
    type Target = TextEdit;

    fn deref(&self) -> &TextEdit {
        self.live.get_or_init(|| {
            let (mut edit, saved) = self.parked.take().expect("buffer must be live or parked");
            edit.text = saved.to_string();
            edit
        })
    }
}

impl DerefMut for Buffer {
    fn deref_mut(&mut self) -> &mut TextEdit {
        let _ = Buffer::deref(self);
        self.live.get_mut().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Conflict, State};

    #[test]
    fn a_kept_answer_is_read_back_and_dropped_when_parked() {
        let saved: Snapshot = String::from("one").into();
        let mut buffer = Buffer::from(TextEdit::new("one"));
        assert!(!buffer.changed(&saved));
        // A write past Rune leaves the revision, which shows the text isn't looked at.
        buffer.text.push('!');
        assert!(!buffer.changed(&saved));
        // The same bytes saved anew are compared again.
        assert!(buffer.changed(&String::from("one").into()));
        buffer.text.pop();
        buffer.park(&saved);
        assert!(buffer.checked.take().is_none());
        assert!(!buffer.changed(&saved));
    }

    #[test]
    fn dirty_state_follows_edits_saves_undo_reloads_parking_and_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, "Hello 🌱\r\nworld\n").unwrap();
        let mut state = State::load(Some(&path)).unwrap();
        state.ui.prefs.autosave.enabled = false;
        let i = state.active_note().unwrap();
        let changed = |s: &State| {
            let note = &s.notes[i];
            let first = note.changed();
            assert_eq!(first, note.changed(), "the kept answer");
            assert_eq!(first, note.edit.text != *note.original);
            first
        };
        assert!(!changed(&state));
        let note = &mut state.notes[i];
        note.edit.set_caret(0);
        note.edit.insert("a");
        assert!(changed(&state));
        state.notes[i].edit.undo();
        assert!(!changed(&state), "undone back to the saved bytes");
        state.notes[i].edit.redo();
        assert!(changed(&state));
        state.save_now(i);
        assert!(!changed(&state), "saved");
        state.notes[i].edit.undo();
        assert!(changed(&state), "undone past the save");
        state.notes[i].edit.redo();
        assert!(!changed(&state));

        std::fs::write(&path, "Elsewhere\n").unwrap();
        state.reload_from_disk(i);
        assert!(!changed(&state), "a clean note takes the file");
        assert_eq!(state.notes[i].edit.text, "Elsewhere\n");
        state.notes[i].park(&mut 0);
        assert!(!state.notes[i].changed(), "parked");
        assert!(state.notes[i].edit.resident().is_none());
        state.notes[i].edit.insert("b");
        assert!(changed(&state), "unparked and edited");

        std::fs::write(&path, "Another\n").unwrap();
        state.reload_from_disk(i);
        assert_eq!(state.notes[i].conflict, Some(Conflict::Changed));
        assert!(changed(&state), "a conflicted buffer stays dirty");
        // The file comes to hold exactly what is typed, at the same revision.
        std::fs::write(&path, &state.notes[i].edit.text).unwrap();
        state.reload_from_disk(i);
        assert!(!changed(&state), "the saved text moved under the buffer");
        state.reload_note(i);
        assert!(!changed(&state));
    }
}
