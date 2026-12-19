//! Immutable UTF-16 source snapshots, based on src/shared/source-buffer.ts
//! and src/shared/source-operations.ts.

mod metrics;
mod projection;
mod rope;

use std::{fmt, ops::Range, sync::Arc};

pub use metrics::TextMetrics;
pub use projection::LineBreak;

use metrics::{CR, LF, surrogate_pair};
use rope::{Chunks, Root};

/// A replacement in pre-edit coordinates. Source and editor APIs use raw and
/// normalized UTF-16 coordinates, respectively.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub insert: Vec<u16>,
}

impl Edit {
    pub fn new(range: Range<usize>, insert: &str) -> Self {
        Self {
            range,
            insert: insert.encode_utf16().collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceLine {
    pub number: usize,
    pub from: usize,
    pub to: usize,
}

#[derive(Debug)]
struct Revision {
    version: u64,
    root: Root,
}

/// A retained snapshot remains readable across edits and history navigation.
#[derive(Clone, Debug)]
pub struct SourceSnapshot(Arc<Revision>);

impl SourceSnapshot {
    fn new(version: u64, root: Root) -> Self {
        Self(Arc::new(Revision { version, root }))
    }

    pub fn version(&self) -> u64 {
        self.0.version
    }

    pub fn metrics(&self) -> TextMetrics {
        self.0
            .root
            .as_ref()
            .map_or(TextMetrics::default(), |node| node.metrics)
    }

    pub fn utf16_len(&self) -> usize {
        self.metrics().raw_units
    }

    pub fn normalized_len(&self) -> usize {
        self.metrics().normalized_units
    }

    pub fn utf8_len(&self) -> usize {
        self.metrics().utf8_bytes
    }

    pub fn line_count(&self) -> usize {
        self.metrics().breaks + 1
    }

    pub fn unit_at(&self, position: usize) -> Option<u16> {
        self.0.root.as_ref()?.unit_at(position)
    }

    pub fn chunks(&self, range: Range<usize>) -> Option<impl Iterator<Item = &[u16]>> {
        (range.start <= range.end && range.end <= self.utf16_len())
            .then(|| Chunks::new(&self.0.root, range))
    }

    pub fn slice_raw(&self, range: Range<usize>) -> Option<Vec<u16>> {
        let length = range.len();
        let chunks = self.chunks(range)?;
        let mut units = Vec::with_capacity(length);
        for chunk in chunks {
            units.extend_from_slice(chunk);
        }
        Some(units)
    }

    pub fn to_utf16(&self) -> Vec<u16> {
        self.slice_raw(0..self.utf16_len()).unwrap()
    }

    /// Encodes with UTF-8 replacement for each unpaired surrogate. BOM is preserved.
    pub fn to_utf8_lossy(&self) -> String {
        let units = Chunks::new(&self.0.root, 0..self.utf16_len())
            .flatten()
            .copied();
        let mut text = String::with_capacity(self.utf8_len());
        text.extend(
            char::decode_utf16(units).map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER)),
        );
        text
    }

    pub fn is_whitespace(&self, range: Range<usize>) -> Option<bool> {
        (range.start <= range.end && range.end <= self.utf16_len()).then(|| {
            self.prefix(range.start).non_whitespace_units
                == self.prefix(range.end).non_whitespace_units
        })
    }

    pub fn is_edit_boundary(&self, position: usize) -> bool {
        position <= self.utf16_len() && !self.inside_crlf(position) && !self.inside_pair(position)
    }

    pub fn raw_to_editor(&self, position: usize) -> Option<usize> {
        (position <= self.utf16_len() && !self.inside_crlf(position))
            .then(|| self.prefix(position).normalized_units)
    }

    pub fn editor_to_raw(&self, position: usize) -> Option<usize> {
        if position > self.normalized_len() {
            return None;
        }
        let raw = self.seek(position, |metrics| metrics.normalized_units);
        Some(raw + usize::from(self.inside_crlf(raw)))
    }

    pub fn raw_to_byte(&self, position: usize) -> Option<usize> {
        (position <= self.utf16_len() && !self.inside_pair(position))
            .then(|| self.prefix(position).utf8_bytes)
    }

    pub fn byte_to_raw(&self, position: usize) -> Option<usize> {
        if position > self.utf8_len() {
            return None;
        }
        let raw = self.seek(position, |metrics| metrics.utf8_bytes);
        (self.raw_to_byte(raw) == Some(position)).then_some(raw)
    }

    /// Line numbers are one-based. CRLF occupies one logical line break.
    pub fn line_start(&self, number: usize) -> Option<usize> {
        if number == 0 || number > self.line_count() {
            return None;
        }
        let raw = self.seek(number - 1, |metrics| metrics.breaks);
        Some(raw + usize::from(self.inside_crlf(raw)))
    }

    /// Returns the line's raw content range, excluding its line ending.
    pub fn line_at(&self, position: usize) -> Option<SourceLine> {
        self.raw_to_editor(position)?;
        let number = self.prefix(position).breaks + 1;
        let from = self.line_start(number)?;
        let to = match self.line_start(number + 1) {
            Some(next) => next - if self.inside_crlf(next - 1) { 2 } else { 1 },
            None => self.utf16_len(),
        };
        Some(SourceLine { number, from, to })
    }

    fn prefix(&self, position: usize) -> TextMetrics {
        self.0
            .root
            .as_ref()
            .map_or(TextMetrics::default(), |node| node.prefix(position))
    }

    fn seek(&self, target: usize, measure: fn(TextMetrics) -> usize) -> usize {
        self.0
            .root
            .as_ref()
            .map_or(0, |node| node.seek(target, measure))
    }

    fn seam(&self, position: usize) -> Option<(u16, u16)> {
        Some((
            self.unit_at(position.checked_sub(1)?)?,
            self.unit_at(position)?,
        ))
    }

    fn inside_crlf(&self, position: usize) -> bool {
        self.seam(position) == Some((CR, LF))
    }

    fn inside_pair(&self, position: usize) -> bool {
        self.seam(position)
            .is_some_and(|(left, right)| surrogate_pair(left, right))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditError {
    Stale,
    InvalidEditCount,
    InvalidRange,
    UnorderedRanges,
    InvalidUnicode,
    InsertionTooLarge,
    NoChange,
    VersionExhausted,
}

impl fmt::Display for EditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Stale => "edit is based on a stale source snapshot",
            Self::InvalidEditCount => "edit batch must contain between 1 and 100,000 edits",
            Self::InvalidRange => {
                "edit range is outside the snapshot or splits a character or line ending"
            }
            Self::UnorderedRanges => {
                "edit ranges must be sorted and disjoint, without shared insertion boundaries"
            }
            Self::InvalidUnicode => "edit text contains an unpaired surrogate",
            Self::InsertionTooLarge => "edit batch exceeds the 16 Mi UTF-16 unit insertion limit",
            Self::NoChange => "edit batch makes no changes",
            Self::VersionExhausted => "source version cannot be incremented",
        })
    }
}

impl std::error::Error for EditError {}

/// A checked edit batch and its unpublished snapshot. A commit consumes it.
#[derive(Debug)]
pub struct PreparedEdit {
    before: SourceSnapshot,
    after: SourceSnapshot,
}

impl PreparedEdit {
    pub fn before(&self) -> &SourceSnapshot {
        &self.before
    }

    pub fn after(&self) -> &SourceSnapshot {
        &self.after
    }
}

#[derive(Debug)]
pub struct SourceStore {
    current: SourceSnapshot,
    undo: Vec<Root>,
    redo: Vec<Root>,
}

impl SourceStore {
    pub fn new(source: &str) -> Self {
        Self::from_utf16(&source.encode_utf16().collect::<Vec<_>>())
    }

    /// Imports raw UTF-16, preserving existing lone surrogates as source units.
    pub fn from_utf16(source: &[u16]) -> Self {
        Self {
            current: SourceSnapshot::new(0, rope::build(source)),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn snapshot(&self) -> SourceSnapshot {
        self.current.clone()
    }

    pub fn prepare(
        &self,
        base: &SourceSnapshot,
        edits: &[Edit],
    ) -> Result<PreparedEdit, EditError> {
        if !Arc::ptr_eq(&base.0, &self.current.0) {
            return Err(EditError::Stale);
        }
        validate_edits(base, edits)?;
        if edits.iter().all(|edit| {
            Chunks::new(&base.0.root, edit.range.clone())
                .flatten()
                .eq(&edit.insert)
        }) {
            return Err(EditError::NoChange);
        }
        let version = self.next_version()?;
        let mut root = base.0.root.clone();
        for edit in edits.iter().rev() {
            root = rope::replace(root, edit.range.clone(), &edit.insert);
        }
        Ok(PreparedEdit {
            before: base.clone(),
            after: SourceSnapshot::new(version, root),
        })
    }

    pub fn commit(&mut self, prepared: PreparedEdit) -> Result<SourceSnapshot, EditError> {
        if !Arc::ptr_eq(&prepared.before.0, &self.current.0) {
            return Err(EditError::Stale);
        }
        self.undo.push(self.current.0.root.clone());
        self.redo.clear();
        self.current = prepared.after;
        Ok(self.snapshot())
    }

    pub fn edit(
        &mut self,
        base: &SourceSnapshot,
        edits: &[Edit],
    ) -> Result<SourceSnapshot, EditError> {
        self.commit(self.prepare(base, edits)?)
    }

    pub fn undo(&mut self) -> Result<Option<SourceSnapshot>, EditError> {
        if self.undo.is_empty() {
            return Ok(None);
        }
        let version = self.next_version()?;
        let root = self.undo.pop().unwrap();
        self.redo.push(self.current.0.root.clone());
        self.current = SourceSnapshot::new(version, root);
        Ok(Some(self.snapshot()))
    }

    pub fn redo(&mut self) -> Result<Option<SourceSnapshot>, EditError> {
        if self.redo.is_empty() {
            return Ok(None);
        }
        let version = self.next_version()?;
        let root = self.redo.pop().unwrap();
        self.undo.push(self.current.0.root.clone());
        self.current = SourceSnapshot::new(version, root);
        Ok(Some(self.snapshot()))
    }

    fn next_version(&self) -> Result<u64, EditError> {
        self.current
            .version()
            .checked_add(1)
            .ok_or(EditError::VersionExhausted)
    }
}

fn validate_edits(snapshot: &SourceSnapshot, edits: &[Edit]) -> Result<(), EditError> {
    if edits.is_empty() || edits.len() > 100_000 {
        return Err(EditError::InvalidEditCount);
    }
    let mut previous: Option<&Range<usize>> = None;
    let mut inserted = 0;
    for edit in edits {
        let range = &edit.range;
        if range.start > range.end
            || !snapshot.is_edit_boundary(range.start)
            || !snapshot.is_edit_boundary(range.end)
        {
            return Err(EditError::InvalidRange);
        }
        if previous.is_some_and(|last| {
            range.start < last.end
                || (range.start == last.end && (range.is_empty() || last.is_empty()))
        }) {
            return Err(EditError::UnorderedRanges);
        }
        inserted += edit.insert.len();
        if inserted > 16 * 1024 * 1024 {
            return Err(EditError::InsertionTooLarge);
        }
        if char::decode_utf16(edit.insert.iter().copied()).any(|unit| unit.is_err()) {
            return Err(EditError::InvalidUnicode);
        }
        previous = Some(range);
    }
    Ok(())
}
