//! What History puts in its preview for the selected row, or the two rows being compared.

use std::sync::Arc;

use hibi_lezer_md::Parser;
use rune::Tx;
use rune_kit::diff::FileDiff;

use super::{Hit, Panel, STALE, Shows, Target, read_more};
use crate::State;
use crate::history_diff;
use crate::history_points as points;
use crate::history_source::{self, Plain};
use crate::history_timeline::{self as timeline, At, system_zone};
use crate::history_view::{self, Show};

fn clear_preview(panel: &mut Panel) {
    panel.version = None;
    panel.plain = None;
    panel.compared = false;
    panel.stats = None;
    panel.shows = Shows::Nothing;
    panel.caption.clear();
}

/// The ends of what the preview shows, when they are versions of the timeline.
type Ends = (Option<At<Target>>, At<Target>);

/// The text of a version, or of the two compared, as the preview takes it.
struct Sides<'a> {
    /// `None` shows `shown` alone.
    older: Option<&'a str>,
    shown: &'a str,
    ends: Option<Ends>,
}

/// Puts a version in the preview, or what changed between two.
fn show_text(panel: &mut Panel, parser: &Parser, path: &str, sides: Sides) {
    let Sides { older, shown, ends } = sides;
    let file = older.map(|base| FileDiff::from_texts_with_context(path, base, shown, 2));
    // A passage is numbered from where it stands in its note, and rendered as it is there.
    let scope = panel.scope.as_ref().zip(ends);
    let above = scope.map_or([0; 2], |(scope, (base, shown))| {
        let base = base.map_or(0, |at| scope.lines_above(at));
        [base, scope.lines_above(shown)]
    });
    let framed = |at: Option<At<Target>>, text: &str| {
        let frame = scope
            .zip(at)
            .map_or_else(Default::default, |((scope, _), at)| scope.frame(at, parser));
        (format!("{}{text}{}", frame.0, frame.1), frame.0.len())
    };
    let whole = framed(ends.map(|e| e.1), shown);
    if panel.rendered {
        let old = older.map(|base| framed(ends.and_then(|e| e.0).or(ends.map(|e| e.1)), base));
        panel.version = Some(history_view::Version::new(
            old,
            whole.clone(),
            parser,
            &panel.colors,
        ));
    }
    let Some((file, base)) = file.zip(older) else {
        panel.shows = Shows::Plain;
        let (whole, from) = whole;
        let range = from..from + shown.len();
        panel.plain = Some(Plain::new(&whole, range, above[1], parser, panel.typst));
        return;
    };
    panel.shows = Shows::Text;
    panel.compared = true;
    panel.stats = Some((file.additions(), file.deletions()));
    panel.diff.set(file);
    panel.diff.number_from(above);
    // The note's text, or its passage, which a change is put back into.
    let current = match ends.and_then(|_| panel.timeline.text(At::Now)) {
        Some(text) => text.clone(),
        None => panel.now.clone(),
    };
    if let Some(version) = &panel.version {
        panel
            .page
            .compare_blocks(version.blocks(), base, shown, current.clone());
    }
    panel.diff.compare(base, shown, current);
}

/// Puts two texts that don't differ in the preview, with the words that say so.
fn show_same(panel: &mut Panel, parser: &Parser, path: &str, shown: &str, ends: Option<Ends>) {
    let ends = ends.map(|(_, at)| (Some(at), at));
    let sides = Sides {
        older: None,
        shown,
        ends,
    };
    show_text(panel, parser, path, sides);
    panel.shows = Shows::Same("Both have the same text.".into());
    panel.compared = true;
}

/// Scrolls to the marked phrase, once for each row, choice and query it is shown for.
fn jump(panel: &mut Panel, show: Show, tx: Option<&mut Tx>) {
    let Some(row) = panel.found_row.clone() else {
        panel.jumped = None;
        return;
    };
    let at = (panel.selected, panel.second, show, panel.query.text.clone());
    if let Some(tx) = tx
        && panel.jumped.as_ref() != Some(&at)
    {
        panel.jumped = Some(at);
        let (scroll, row) = match show {
            Show::Source if panel.compared => (history_diff::DIFF, row),
            Show::Source => (history_source::SOURCE, row),
            Show::Rendered => (history_view::PAGE, "history-version-text".to_owned()),
        };
        tx.scroll_center_highlight_unless_visible_in_instant(scroll, row, history_diff::MATCH);
    }
}

/// Draws the preview for the selected row, reading what it still needs.
pub(super) fn refresh(s: &mut State, tx: Option<&mut Tx>) {
    let now = s.history.now();
    let show = s.history.show;
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    clear_preview(panel);
    panel.rendered = show == Show::Rendered && s.notes[panel.note].is_formatted();
    panel.colors = s.ui.scheme(false).colors;
    panel.found_row = None;
    let note = &s.notes[panel.note];
    // Rows name steps by place, which an edit or a reload since may have moved.
    if panel.revision != note.tree.revision {
        panel.selected = None;
        panel.error = Some(STALE.into());
        return;
    }
    panel.error = None;
    if panel.against_backup {
        panel.shows = Shows::Loading;
        return;
    }
    let Some(key) = panel.selected else {
        return;
    };
    if panel.all_steps {
        preview_step(panel, &s.parser, note, key, now);
    } else if let Some(missing) = preview_row(panel, &s.parser, &note.title, key) {
        panel.shows = Shows::Loading;
        read_more(s, missing, tx);
    } else {
        jump(panel, show, tx);
    }
}

/// The older side of the comparison a filtered row opens: what the phrase was taken out of.
fn taken_from(panel: &Panel, key: timeline::Key<Target>) -> Option<At<Target>> {
    if panel.query.text.trim().is_empty() {
        return None;
    }
    let at = match key {
        timeline::Key::Now => At::Now,
        timeline::Key::Moment(id) => At::Moment(id),
        timeline::Key::Run(_) => return None,
    };
    if panel.find.found.hits.get(&at) != Some(&Hit::Removed) {
        return None;
    }
    match at {
        At::Now => panel.timeline.newest(),
        At::Moment(id) => panel.timeline.before(id).map(|m| At::Moment(m.id)),
    }
}

/// The preview of a timeline row, or of it and the one compared with it. Returns the commits
/// that must be read first.
fn preview_row(
    panel: &mut Panel,
    parser: &Parser,
    path: &str,
    key: timeline::Key<Target>,
) -> Option<Vec<usize>> {
    let second = panel.second;
    let restore = panel.timeline.restore(key);
    let other = second.and_then(|key| panel.timeline.restore(key));
    let mut span = panel.timeline.span(key, second)?;
    if second.is_none() {
        span.older = taken_from(panel, key);
    }
    let ends = [span.older, Some(span.shown)];
    let mut missing: Vec<usize> = [restore, other]
        .into_iter()
        .map(|id| id.map(At::Moment))
        .chain(ends)
        .filter_map(|at| match at {
            Some(At::Moment(id)) if panel.timeline.moment(id).is_some_and(|m| m.pending) => {
                match id {
                    Target::Git(at) => Some(at),
                    _ => None,
                }
            }
            _ => None,
        })
        .collect();
    missing.sort_unstable();
    missing.dedup();
    if !missing.is_empty() {
        return Some(missing);
    }
    // A row whose own text can't be read says why, whatever it would be compared with.
    for id in [restore, other].into_iter().flatten() {
        if panel.timeline.text(At::Moment(id)).is_none() {
            let why = panel.unreadable.get(&id).cloned();
            panel.shows = Shows::Message(why.unwrap_or_else(|| STALE.into()));
            return None;
        }
    }
    panel.caption = panel.timeline.caption(span);
    let text = |at| panel.timeline.text(at).cloned().unwrap_or_default();
    let older: Option<Arc<str>> = span.older.map(text);
    let shown = text(span.shown);
    let ends = Some((span.older, span.shown));
    if older.as_ref() == Some(&shown) {
        show_same(panel, parser, path, &shown, ends);
        return None;
    }
    let sides = Sides {
        older: older.as_deref(),
        shown: &shown,
        ends,
    };
    show_text(panel, parser, path, sides);
    mark(
        panel,
        key,
        (span.older, older.as_ref()),
        (span.shown, &shown),
    );
    None
}

/// Marks the phrase the filter found, on behalf of the row `key`.
fn mark(
    panel: &mut Panel,
    key: timeline::Key<Target>,
    base: (Option<At<Target>>, Option<&Arc<str>>),
    shown: (At<Target>, &Arc<str>),
) {
    let at = match key {
        timeline::Key::Now => Some(At::Now),
        _ => panel.timeline.restore(key).map(At::Moment),
    };
    let Some(hit) = at.and_then(|at| panel.find.found.hits.get(&at).copied()) else {
        return;
    };
    match base.1.zip(panel.diff.file()) {
        Some((older, file)) => {
            let [in_old, in_new] = panel.find.places(file, (base.0, older), shown, hit);
            let marks = history_diff::Marks::new(older, &in_old, shown.1, &in_new);
            panel.found_row = panel.diff.mark(marks);
            if let Some(version) = &mut panel.version {
                version.found = [in_new, in_old];
            }
        }
        None => {
            let found = panel.find.ranges(shown.0, shown.1);
            panel.found_row = panel.plain.as_mut().and_then(|plain| plain.mark(&found));
            if let Some(version) = &mut panel.version {
                version.found = [found, Vec::new()];
            }
        }
    }
}

/// The preview of an undo step, or of it and the step compared with it, older to newer.
fn preview_step(
    panel: &mut Panel,
    parser: &Parser,
    note: &crate::session::Note,
    key: timeline::Key<Target>,
    now: u64,
) {
    let tree = &note.tree;
    let step = |key| match key {
        timeline::Key::Moment(Target::Step(step)) => Some(step),
        _ => None,
    };
    let Some(first) = step(key) else {
        return;
    };
    let children = points::children(tree);
    let when = |step| points::time_of(tree, &children, step);
    let mut ends = [None, Some(first)];
    if let Some(other) = panel.second.and_then(step).filter(|&other| other != first) {
        let older_is_other = (when(other), other) < (when(first), first);
        ends = if older_is_other {
            [Some(other), Some(first)]
        } else {
            [Some(first), Some(other)]
        };
    }
    let text = |at| tree.text_of(at).map(|t| t.to_string());
    let [older, Some(shown)] = ends else {
        return;
    };
    let (Some(shown_text), older_text) = (text(shown), older.map(text)) else {
        panel.error = Some(STALE.into());
        return;
    };
    if older_text == Some(None) {
        panel.error = Some(STALE.into());
        return;
    }
    let older_text = older_text.flatten();
    let stamp = |step| timeline::stamp_of(when(step), now, system_zone);
    panel.caption = match older {
        Some(older) => timeline::between(&stamp(older), &stamp(shown)),
        None => timeline::describe(
            &stamp(shown),
            Some(hibi_semantics::count_text(&shown_text).words),
        ),
    };
    if older_text.as_ref() == Some(&shown_text) {
        show_same(panel, parser, &note.title, &shown_text, None);
    } else {
        let sides = Sides {
            older: older_text.as_deref(),
            shown: &shown_text,
            ends: None,
        };
        show_text(panel, parser, &note.title, sides);
    }
}

#[cfg(test)]
impl super::History {
    /// The formatted page, while one is shown.
    pub(crate) fn page_shown(&self) -> Option<&history_view::Version> {
        self.panel.as_ref()?.version.as_ref()
    }
}
