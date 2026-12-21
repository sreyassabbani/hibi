//! One immutable snapshot shared by the saved version, undo cursor and parked
//! editor. An unlinked backing file lets the OS reclaim cold pages without
//! depending on the user's file continuing to exist or staying unchanged.
use memmap2::{Mmap, MmapOptions};
use std::{io::Write, ops::Deref, sync::Arc};

/// Heap budget for inactive clean snapshots. Don't spend a VM mapping on
/// anything smaller than one Apple Silicon page.
pub const BUDGET: usize = 4 * 1024 * 1024;
const MIN_MAPPING: usize = 16 * 1024;

#[derive(Debug)]
enum Storage {
    Heap(String),
    Paged(Mmap),
}

#[derive(Clone, Debug)]
pub struct Snapshot(Arc<Storage>);

impl Default for Snapshot {
    fn default() -> Self {
        String::new().into()
    }
}

impl From<String> for Snapshot {
    fn from(text: String) -> Self {
        Self(Arc::new(Storage::Heap(text)))
    }
}

impl Deref for Snapshot {
    type Target = str;
    fn deref(&self) -> &str {
        match self.0.as_ref() {
            Storage::Heap(text) => text,
            // SAFETY: page_out only writes valid UTF-8, with no other writer.
            Storage::Paged(map) => unsafe { std::str::from_utf8_unchecked(map) },
        }
    }
}

impl Snapshot {
    pub fn shared(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn capacity(&self) -> usize {
        match self.0.as_ref() {
            Storage::Heap(text) => text.capacity(),
            Storage::Paged(_) => 0,
        }
    }

    pub fn make_mut(&mut self) -> &mut String {
        if Arc::strong_count(&self.0) > 1 || matches!(*self.0, Storage::Paged(_)) {
            *self = self.to_string().into();
        }
        let Storage::Heap(text) = Arc::get_mut(&mut self.0).unwrap() else {
            unreachable!()
        };
        text
    }

    pub fn page_out(&mut self, remaining: &mut usize) {
        let bytes = self.capacity();
        if self.len() < MIN_MAPPING || bytes <= *remaining {
            *remaining = remaining.saturating_sub(bytes);
            return;
        }
        // A full disk or a mapping failure simply leaves the snapshot on heap.
        if let Ok(map) = self.backing() {
            self.0 = Arc::new(Storage::Paged(map));
        }
    }

    fn backing(&self) -> std::io::Result<Mmap> {
        let mut file = tempfile::tempfile()?;
        file.write_all(self.as_bytes())?;
        // SAFETY: this private anonymous file is fully written before mapping.
        // No handle escapes, and the only writable handle closes on return.
        unsafe { MmapOptions::new().map_copy_read_only(&file) }
    }
}
