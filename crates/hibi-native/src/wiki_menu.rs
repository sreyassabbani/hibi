//! Inline completion of workspace wikilinks.

use std::ops::Range;

use hibi_semantics::fuzzy::{Target, rank_targets};
use hibi_theme::Colors;
use rune::{Cx, El, KeyEvent, Tx};
use rune_kit::Kit;

use crate::formatting::{self, Change};
use crate::session::{Origin, State};
use crate::suggest::{self, Item, Look, Pressed};

const LOOK: Look = Look {
    menu: "wiki-menu",
    list: "wiki-results",
    highlight: "wiki-highlight",
    row: "wiki",
    name: "Link notes",
};

struct Current {
    index: usize,
    range: Range<usize>,
    from: String,
    query: String,
}

fn current(s: &State) -> Option<Current> {
    if s.ui.open || s.modal() || crate::helix::commanding(s) {
        return None;
    }
    let index = s.active_note()?;
    let note = &s.notes[index];
    let edit = &note.edit;
    let end = edit.focus;
    if !note.is_formatted()
        || !edit.focused
        || edit.anchor != end
        || edit.is_composing()
        || s.suggest.typed != Some((edit.model_id(), edit.content_revision(), end))
    {
        return None;
    }
    let root = &s.workspace.as_ref()?.root;
    let from = match &note.origin {
        Origin::File(p) => crate::workspace::relative(root, p)?,
        _ => String::new(),
    };
    let guard = edit.text.ceil_char_boundary(end.saturating_sub(194));
    let start = guard + edit.text[guard..end].rfind("[[")?;
    let query = &edit.text[start + 2..end];
    if query.contains(['[', ']', '|', '#', '\n'])
        || edit.text[..start]
            .bytes()
            .rev()
            .take_while(|b| *b == b'\\')
            .count()
            % 2
            == 1
        || s.suggest.dismissed == Some((edit.model_id(), edit.content_revision(), start))
        || unfinished_span(edit.text[..start].rsplit('\n').next().unwrap_or_default())
        || crate::editing::in_code(note, start)
        || crate::frontmatter::contains(note.nodes(), start)
        || note.nodes().iter().any(|n| {
            n.from <= start
                && start < n.to
                && matches!(
                    n.kind,
                    "InlineCode"
                        | "InlineMath"
                        | "InlineMathLines"
                        | "BlockMath"
                        | "HTMLBlock"
                        | "CommentBlock"
                        | "Comment"
                        | "HTMLTag"
                        | "Link"
                        | "Image"
                        | "URL"
                )
        })
    {
        return None;
    }
    Some(Current {
        index,
        range: start..end,
        from,
        query: query.to_owned(),
    })
}

/// The parser recognizes code and math once the closing delimiter arrives.
/// Until then, avoid completing links inside a run still being typed on this line.
fn unfinished_span(line: &str) -> bool {
    let mut open = None;
    let mut bytes = line.bytes().peekable();
    while let Some(c) = bytes.next() {
        if c == b'\\' && !matches!(open, Some((b'`', _))) {
            bytes.next();
        } else if matches!(c, b'`' | b'$') {
            let mut count = 1;
            while bytes.next_if_eq(&c).is_some() {
                count += 1;
            }
            if open == Some((c, count)) {
                open = None;
            } else if open.is_none()
                && (c == b'`'
                    || count == 2
                    || (count == 1
                        && !bytes
                            .peek()
                            .is_some_and(|ch| ch.is_ascii_whitespace() || ch.is_ascii_digit())))
            {
                open = Some((c, count));
            }
        }
    }
    open.is_some()
}

fn stem(path: &str) -> &str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        path.rsplit_once('.').map_or(path, |(s, _)| s)
    } else {
        path
    }
}

/// Fold paths once while the menu is open. Each keystroke then only ranks the
/// candidates. A workspace rescan drops this list along with the link index.
#[derive(Default)]
pub struct Ranking {
    targets: Vec<Target>,
    query: Option<String>,
    results: Vec<String>,
}

fn choices(s: &State, cur: &Current) -> Vec<String> {
    let mut ranking = s.wiki_ranking.borrow_mut();
    if ranking.query.as_ref() == Some(&cur.query) {
        return ranking.results.clone();
    }
    if ranking.query.is_none() {
        let Some(paths) = s.document_paths() else {
            return vec![];
        };
        let root = &s.workspace.as_ref().unwrap().root;
        let open: std::collections::HashSet<_> = s
            .tabs
            .iter()
            .filter_map(|&t| s.tab_path(t))
            .filter_map(|p| crate::workspace::relative(root, &p))
            .collect();
        ranking.targets = paths
            .files
            .iter()
            .filter(|p| !p.contains(['#', '|', '[', ']', '\\']))
            .map(|p| Target::new(p).open_tab(open.contains(p)))
            .collect();
    }
    let targets = &ranking.targets;
    let mut ranked = rank_targets(&cur.query, targets, 100);
    let query = cur.query.to_lowercase();
    // Keep the fuzzy score (including the open-tab boost) within each group.
    ranked.sort_by_cached_key(|(i, _)| {
        let name = stem(targets[*i].path.rsplit('/').next().unwrap()).to_lowercase();
        if name == query {
            0
        } else if name.starts_with(&query) {
            1
        } else {
            2
        }
    });
    ranking.results = ranked
        .into_iter()
        .take(8)
        .map(|(i, _)| targets[i].path.clone())
        .collect();
    ranking.query = Some(cur.query.clone());
    ranking.results.clone()
}

fn target(s: &State, from: &str, file: &str) -> String {
    let paths = s.document_paths().unwrap();
    let path = stem(file);
    let mut candidates = vec![path.to_owned(), file.to_owned()];
    for (i, c) in path.char_indices() {
        if c == '/' {
            candidates.push(path[i + 1..].to_owned());
        }
    }
    candidates.sort_by_key(|c| c.len());
    candidates
        .into_iter()
        .find(|c| paths.wiki(from, c) == Some(file))
        .unwrap_or_else(|| file.to_owned())
}

fn insert(s: &mut State, file: &str, tx: &mut Tx) {
    let Some(cur) = current(s) else { return };
    let target = target(s, &cur.from, file);
    let source = &s.notes[cur.index].edit.text;
    let tail = &source[cur.range.end..];
    let suffix_end = tail
        .find("]]")
        .filter(|&p| !tail[..p].contains(['\n', '[', ']']));
    let (end, suffix) = match suffix_end {
        Some(p) => {
            let rest = &tail[..p];
            let suffix = rest.find(['#', '|']).map_or("", |i| &rest[i..]);
            (cur.range.end + p + 2, suffix.to_owned())
        }
        None => (cur.range.end, String::new()),
    };
    let text = format!("[[{target}{suffix}]]");
    let caret = text.len();
    formatting::write(
        &mut s.notes[cur.index],
        Change {
            range: cur.range.start..end,
            text,
            selection: caret..caret,
        },
    );
    s.suggest = Default::default();
    formatting::finish(s, cur.index, tx);
}

pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !tx.focus_within(s.editor()) {
        return false;
    }
    let Some(cur) = current(s) else { return false };
    let files = choices(s, &cur);
    let edit = &s.notes[cur.index].edit;
    let spot = (edit.model_id(), edit.content_revision(), cur.range.start);
    match suggest::key(&mut s.suggest, &LOOK, spot, files.len(), event, tx) {
        Pressed::Accept(i) => insert(s, &files[i], tx),
        Pressed::Handled => {}
        Pressed::Other => return false,
    };
    true
}

pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(cur) = current(s) else {
        // Open tabs affect ranking. Rebuild once on the next invocation.
        s.wiki_ranking.take();
        return;
    };
    let files = choices(s, &cur);
    let items = files
        .iter()
        .map(|file| {
            let (folder, name) = file.rsplit_once('/').unwrap_or(("", file));
            Item {
                id: file.clone(),
                label: stem(name).to_owned(),
                detail: (!folder.is_empty()).then(|| folder.to_owned()),
            }
        })
        .collect();
    let accept = move |s: &mut State, position: usize, tx: &mut Tx| insert(s, &files[position], tx);
    suggest::overlay(s, cx, theme, kit, &LOOK, items, accept, overlays);
}

pub fn scene(s: &mut State) {
    crate::daily::scene(s);
    if let Some(ws) = &s.workspace {
        let _ = std::fs::write(
            ws.root.join("Lab report.md"),
            "# Lab report\n\nCompare the water samples before the next field visit.",
        );
        let _ = std::fs::write(ws.root.join("Lab schedule.md"), "# Lab schedule\n");
        s.rescan();
    }
    if let Some(i) = s.active_note() {
        let edit = &mut *s.notes[i].edit;
        edit.text = "# Sunday\n\nGym, then write up the lab.\n\nSee [[Lab".into();
        edit.set_caret(edit.text.len());
        edit.focused = true;
        s.suggest.typed = Some((edit.model_id(), edit.content_revision(), edit.focus));
    }
}

#[cfg(test)]
mod tests;
