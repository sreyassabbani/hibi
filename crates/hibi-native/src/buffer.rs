//! Preserve Rune's selection, IME and history across tab switches. Only the
//! redundant String is released, and only while an identical snapshot exists.
use crate::snapshot::Snapshot;
use rune::TextEdit;
use std::cell::{Cell, OnceCell};
use std::ops::{Deref, DerefMut};

pub struct Buffer {
    live: OnceCell<Box<TextEdit>>,
    parked: Cell<Option<(Box<TextEdit>, Snapshot)>>,
}

impl From<TextEdit> for Buffer {
    fn from(edit: TextEdit) -> Self {
        Self {
            live: OnceCell::from(Box::new(edit)),
            parked: Cell::new(None),
        }
    }
}

impl Buffer {
    /// Caller verified that the saved bytes equal the current edit.
    pub fn park(&mut self, saved: &Snapshot) {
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
            return edit.text != **saved;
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
