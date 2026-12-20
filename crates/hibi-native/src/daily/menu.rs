//! `@` in a Markdown note suggests days, and links their daily notes.

use std::ops::Range;

use hibi_theme::Colors;
use hibi_workspace::daily::{Date, days, label};
use rune::{Cx, El, KeyEvent, Tx};
use rune_kit::Kit;

use crate::formatting::{self, Change};
use crate::session::{Origin, State};
use crate::suggest::{self, Item, Look, Pressed};

const LOOK: Look = Look {
    menu: "daily-menu",
    list: "daily-results",
    highlight: "daily-highlight",
    row: "daily",
    name: "Daily notes",
};

/// No day takes more than this to name.
const LONGEST: usize = 16;

/// Text in these is never a trigger.
const PROTECTED: [&str; 14] = [
    "FencedCode",
    "CodeBlock",
    "InlineCode",
    "InlineMath",
    "InlineMathLines",
    "BlockMath",
    "HTMLBlock",
    "CommentBlock",
    "Comment",
    "HTMLTag",
    "WikiLink",
    "Link",
    "Image",
    "URL",
];

struct Current {
    index: usize,
    /// The `@` and what is typed after it.
    range: Range<usize>,
    days: Vec<(&'static str, Date)>,
}

fn current(s: &State) -> Option<Current> {
    if s.ui.open || s.modal() || crate::helix::commanding(s) || !super::enabled(s) {
        return None;
    }
    let index = s.active_note()?;
    let note = &s.notes[index];
    let edit = &note.edit;
    let end = edit.focus;
    if !note.is_formatted() || !edit.focused || edit.anchor != end || edit.is_composing() {
        return None;
    }
    let lower = note.title.to_ascii_lowercase();
    if !lower.ends_with(".md") && !lower.ends_with(".markdown") {
        return None;
    }
    if let Origin::File(path) = &note.origin
        && !path.starts_with(&s.workspace.as_ref()?.root)
    {
        return None;
    }
    let typed = edit.text.as_bytes()[..end]
        .iter()
        .rev()
        .take(LONGEST)
        .take_while(|b| b.is_ascii_alphanumeric() || b"./-".contains(b))
        .count();
    let start = (end - typed).checked_sub(1)?;
    if edit.text.as_bytes()[start] != b'@' {
        return None;
    }
    let before = &edit.text[..start];
    // Inside a word it is an address.
    let opens = |c: char| c.is_whitespace() || "([{<\"'“‘«\u{feff}".contains(c);
    if !before.chars().next_back().is_none_or(opens) || before.ends_with("[[") {
        return None;
    }
    let spot = (edit.model_id(), edit.content_revision());
    if s.suggest.typed != Some((spot.0, spot.1, end))
        || s.suggest.dismissed == Some((spot.0, spot.1, start))
        || note
            .nodes
            .iter()
            .any(|n| n.from <= start && start < n.to && PROTECTED.contains(&n.kind))
        || crate::frontmatter::contains(&note.nodes, start)
    {
        return None;
    }
    let days = days(&edit.text[start + 1..end], s.daily.today());
    (!days.is_empty()).then_some(Current {
        index,
        range: start..end,
        days,
    })
}

pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !tx.focus_within(s.editor()) {
        return false;
    }
    let Some(current) = current(s) else {
        return false;
    };
    let edit = &s.notes[current.index].edit;
    let spot = (
        edit.model_id(),
        edit.content_revision(),
        current.range.start,
    );
    match suggest::key(&mut s.suggest, &LOOK, spot, current.days.len(), event, tx) {
        Pressed::Accept(selected) => insert(s, current.days[selected].1, tx),
        Pressed::Handled => {}
        Pressed::Other => return false,
    }
    true
}

/// Replaces the `@query` with a link to the day's note, as one undo step.
fn insert(s: &mut State, date: Date, tx: &mut Tx) {
    let Some(Current { index, range, .. }) = current(s) else {
        return;
    };
    let path = super::layout(s).path(date);
    let target = path.strip_suffix(".md").unwrap_or(&path);
    let note = &mut s.notes[index];
    let table = note
        .nodes
        .iter()
        .any(|n| n.kind == "Table" && n.from <= range.start && range.start < n.to);
    let pipe = if table { "\\|" } else { "|" };
    let text = format!("[[{target}{pipe}{}]]", label(date));
    let caret = text.len();
    formatting::write(
        note,
        Change {
            range,
            text,
            selection: caret..caret,
        },
    );
    s.suggest = Default::default();
    formatting::finish(s, index, tx);
}

pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(current) = current(s) else {
        return;
    };
    let items = current
        .days
        .iter()
        .map(|&(word, date)| Item {
            id: word.to_ascii_lowercase(),
            label: word,
            detail: Some(label(date)),
        })
        .collect();
    let days = current.days;
    let accept = move |s: &mut State, position: usize, tx: &mut Tx| {
        insert(s, days[position].1, tx);
    };
    suggest::overlay(s, cx, theme, kit, &LOOK, items, accept, overlays);
}
