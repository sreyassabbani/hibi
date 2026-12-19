// Port of the source/editor normalization and edit mapping in
// src/shared/source-projection.ts.
use std::ops::Range;

use crate::{
    Edit, EditError, SourceSnapshot,
    metrics::{CR, LF},
    validate_edits,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineBreak {
    Lf,
    Cr,
    CrLf,
}

impl LineBreak {
    fn units(self) -> &'static [u16] {
        match self {
            Self::Lf => &[LF],
            Self::Cr => &[CR],
            Self::CrLf => &[CR, LF],
        }
    }
}

fn normalize(units: impl IntoIterator<Item = u16>, line_break: LineBreak) -> Vec<u16> {
    let mut output = Vec::new();
    let mut after_cr = false;
    for unit in units {
        match unit {
            CR => output.extend_from_slice(line_break.units()),
            LF if !after_cr => output.extend_from_slice(line_break.units()),
            LF => {}
            _ => output.push(unit),
        }
        after_cr = unit == CR;
    }
    output
}

impl SourceSnapshot {
    pub fn normalized_utf16(&self) -> Vec<u16> {
        self.normalized_slice(0..self.utf16_len()).unwrap()
    }

    /// Normalize a raw range whose ends do not split a CRLF or surrogate pair.
    pub fn normalized_slice(&self, range: Range<usize>) -> Option<Vec<u16>> {
        if !self.is_edit_boundary(range.start) || !self.is_edit_boundary(range.end) {
            return None;
        }
        Some(normalize(
            self.chunks(range)?.flatten().copied(),
            LineBreak::Lf,
        ))
    }

    /// Capture this at editor open and reuse it while editing mixed line endings.
    pub fn preferred_line_break(&self) -> LineBreak {
        let Some(next) = self.line_start(2) else {
            return LineBreak::Lf;
        };
        match self.unit_at(next - 1) {
            Some(CR) => LineBreak::Cr,
            Some(LF) if self.inside_crlf(next - 1) => LineBreak::CrLf,
            _ => LineBreak::Lf,
        }
    }

    pub fn source_changes_from_editor(
        &self,
        edits: &[Edit],
        line_break: LineBreak,
    ) -> Result<Vec<Edit>, EditError> {
        let mut source = Vec::with_capacity(edits.len());
        for edit in edits {
            let from = self
                .editor_to_raw(edit.range.start)
                .ok_or(EditError::InvalidRange)?;
            let to = self
                .editor_to_raw(edit.range.end)
                .ok_or(EditError::InvalidRange)?;
            source.push(Edit {
                range: from..to,
                insert: normalize(edit.insert.iter().copied(), line_break),
            });
        }
        if !source.is_empty() {
            validate_edits(self, &source)?;
        }
        Ok(source)
    }

    /// Project raw edits to normalized offsets, including neighboring CR/LF
    /// units that could now form a single line ending.
    pub fn editor_changes_from_source(&self, edits: &[Edit]) -> Result<Vec<Edit>, EditError> {
        if edits.is_empty() {
            return Ok(Vec::new());
        }
        validate_edits(self, edits)?;
        let mut projected = Vec::new();
        let mut group_start = 0;
        let mut from = 0;
        let mut to = 0;
        for (index, edit) in edits.iter().enumerate() {
            let mut start = edit.range.start;
            if start > 0 && self.unit_at(start - 1) == Some(CR) {
                start -= 1;
            }
            let end = edit.range.end + usize::from(self.unit_at(edit.range.end) == Some(LF));
            if index == 0 || start > to {
                if index > 0 {
                    self.project_group(&edits[group_start..index], from, to, &mut projected);
                }
                group_start = index;
                from = start;
                to = end;
            } else {
                to = to.max(end);
            }
        }
        self.project_group(&edits[group_start..], from, to, &mut projected);
        Ok(projected)
    }

    fn project_group(&self, edits: &[Edit], from: usize, to: usize, projected: &mut Vec<Edit>) {
        let mut raw = Vec::new();
        let mut past = from;
        for edit in edits {
            raw.extend(
                self.chunks(past..edit.range.start)
                    .unwrap()
                    .flatten()
                    .copied(),
            );
            raw.extend_from_slice(&edit.insert);
            past = edit.range.end;
        }
        raw.extend(self.chunks(past..to).unwrap().flatten().copied());
        let insert = normalize(raw, LineBreak::Lf);
        if normalize(
            self.chunks(from..to).unwrap().flatten().copied(),
            LineBreak::Lf,
        ) != insert
        {
            projected.push(Edit {
                range: self.raw_to_editor(from).unwrap()..self.raw_to_editor(to).unwrap(),
                insert,
            });
        }
    }
}
