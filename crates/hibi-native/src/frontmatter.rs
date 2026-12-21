//! The properties block is recognized by Hibi's shared YAML reader. The editor keeps its raw
//! source in the note, so comments, quoting, duplicate keys and unsupported YAML survive edits.

use std::ops::Range;

use hibi_lezer_md::Span;
use rune::Tx;

use crate::formatting::{self, Change};
use crate::session::State;

pub fn end(nodes: &[Span]) -> usize {
    nodes
        .get(1)
        .filter(|node| node.kind == "Frontmatter")
        .map_or(0, |node| node.to)
}

pub fn contains(nodes: &[Span], at: usize) -> bool {
    let end = end(nodes);
    end > 0 && at <= end
}

/// The first byte of YAML, past the opening line.
pub fn yaml_start(source: &str) -> usize {
    let Some(line_end) = source.find(['\r', '\n']) else {
        return source.len();
    };
    line_end
        + if source[line_end..].starts_with("\r\n") {
            2
        } else {
            1
        }
}

pub fn add(s: &mut State, tx: &mut Tx) {
    insert(s, None, tx);
}

pub fn insert(s: &mut State, command: Option<Range<usize>>, tx: &mut Tx) {
    if s.modal() || s.ui.open {
        return;
    }
    let Some(index) = s.active_note() else {
        return;
    };
    let note = &mut s.notes[index];
    if !note.is_formatted() || note.edit.is_composing() {
        return;
    }
    if end(note.nodes()) > 0 {
        let at = yaml_start(&note.edit.text);
        note.edit.set_caret(at);
        tx.focus(s.editor(), false);
        return;
    }
    let source = &note.edit.text;
    let start = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let (keep, to) = command.map_or(("", start), |range| {
        (&source[start..range.start], range.end)
    });
    formatting::write(
        note,
        Change {
            range: start..to,
            text: format!("---\n{{}}\n---\n\n{keep}"),
            selection: 4..6,
        },
    );
    formatting::finish(s, index, tx);
}
