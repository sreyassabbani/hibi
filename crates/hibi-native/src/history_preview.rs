//! What History puts in its preview for the selected row, or the two rows being compared.

use std::sync::Arc;

use hibi_lezer_md::Parser;
use rune::Tx;
use rune_kit::diff::FileDiff;

use super::{Panel, STALE, Shows, Target, read_more};
use crate::State;
use crate::history_diff;
use crate::history_marks;
use crate::history_points as points;
use crate::history_timeline::{self as timeline, At, system_zone};
use crate::history_view::{self, Show};

fn clear_preview(panel: &mut Panel) {
    panel.version = None;
    panel.stats = None;
    panel.shows = Shows::Nothing;
    panel.caption.clear();
}

/// The ends of what the preview shows, when they are versions of the timeline.
type Ends = (Option<At<Target>>, At<Target>);

/// Puts `shown` in the preview, as its changes from `base`. `older` says there was a text to
/// change from.
fn show_text(
    panel: &mut Panel,
    parser: &Parser,
    path: &str,
    base: &str,
    shown: &str,
    older: bool,
    ends: Option<Ends>,
) {
    let file = FileDiff::from_texts_with_context(path, base, shown, 2);
    let mut marks = history_marks::marks(&file, base, shown);
    // A passage is numbered from where it stands in its note, and rendered as it is there.
    let scope = panel.scope.as_ref().zip(ends);
    let above = scope.map_or([0; 2], |(scope, (base, shown))| {
        let base = base.map_or(0, |at| scope.lines_above(at));
        [base, scope.lines_above(shown)]
    });
    let frame = scope.map_or_else(Default::default, |(scope, (_, at))| scope.frame(at, parser));
    let whole = format!("{}{shown}{}", frame.0, frame.1);
    marks.shift(frame.0.len());
    let mut version = history_view::Version::new(&whole, parser, marks);
    version.lead = frame.0.len();
    panel.version = Some(version);
    panel.shows = Shows::Text;
    panel.stats = Some((file.additions(), file.deletions()));
    panel.diff.set(file);
    panel.diff.number_from(above);
    // The note's text, or its passage, which a change is put back into.
    let current = match ends.and_then(|_| panel.timeline.text(At::Now)) {
        Some(text) => text.clone(),
        None => panel.now.clone(),
    };
    panel.diff.compare(base, shown, current, older);
}

/// Puts a text that differs from nothing in the preview, with the words that say so.
fn show_same(
    panel: &mut Panel,
    parser: &Parser,
    path: &str,
    shown: &str,
    why: &str,
    at: Option<At<Target>>,
) {
    let ends = at.map(|at| (Some(at), at));
    show_text(panel, parser, path, shown, shown, false, ends);
    panel.shows = Shows::Same(why.to_owned());
}

fn same_text(shown_is_now: bool) -> &'static str {
    if shown_is_now {
        "The text is the same as now."
    } else {
        "This edit didn’t change the text."
    }
}

/// Scrolls to the marked phrase, once for each row, choice and query it is shown for.
fn jump(panel: &mut Panel, compare: timeline::Mode, show: Show, tx: Option<&mut Tx>) {
    let Some(row) = panel.found_row.clone() else {
        panel.jumped = None;
        return;
    };
    let at = (
        panel.selected,
        panel.second,
        compare,
        show,
        panel.query.text.clone(),
    );
    if let Some(tx) = tx
        && panel.jumped.as_ref() != Some(&at)
    {
        panel.jumped = Some(at);
        let (scroll, row) = match show {
            Show::Source => (history_diff::DIFF, row),
            Show::Rendered => (history_view::PAGE, "history-version-text".to_owned()),
        };
        tx.scroll_center_highlight_unless_visible_in_instant(scroll, row, history_diff::MATCH);
    }
}

/// Draws the preview for the selected row, reading what it still needs.
pub(super) fn refresh(s: &mut State, tx: Option<&mut Tx>) {
    let now = s.history.now();
    let (compare, show) = (s.history.compare, s.history.show);
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    clear_preview(panel);
    panel.found_row = None;
    let note = &s.notes[panel.note];
    // Rows name steps by place, which an edit or a reload since may have moved.
    if panel.revision != note.tree.revision {
        panel.selected = None;
        panel.error = Some(STALE.into());
        return;
    }
    panel.error = None;
    let Some(key) = panel.selected else {
        return;
    };
    if panel.all_steps {
        if let timeline::Key::Moment(Target::Step(step)) = key {
            preview_step(panel, &s.parser, note, step, compare, now);
        }
    } else if let Some(missing) = preview_row(panel, &s.parser, &note.title, key, compare) {
        panel.shows = Shows::Loading;
        read_more(s, missing, tx);
    } else {
        jump(panel, compare, show, tx);
    }
}

/// The preview of a timeline row, or of it and the one compared with it. Returns the commits
/// that must be read first.
fn preview_row(
    panel: &mut Panel,
    parser: &Parser,
    path: &str,
    key: timeline::Key<Target>,
    compare: timeline::Mode,
) -> Option<Vec<usize>> {
    let second = panel.second;
    let restore = panel.timeline.restore(key);
    let other = second.and_then(|key| panel.timeline.restore(key));
    // Two rows compare their own texts, older to newer, whatever was chosen.
    let span = match second {
        Some(_) => panel.timeline.span(timeline::Mode::ThisEdit, key, second),
        None => panel.timeline.span(compare, key, None),
    };
    let ends = span.map(|span| [span.base, Some(span.shown)]);
    let mut missing: Vec<usize> = [restore, other]
        .into_iter()
        .map(|id| id.map(At::Moment))
        .chain(ends.into_iter().flatten())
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
    let text = |at| panel.timeline.text(at).cloned().unwrap_or_default();
    let Some(span) = span else {
        let shown: Arc<str> = text(At::Now);
        let why = if panel.scope.is_some() {
            "This is the passage now."
        } else {
            "This is the note now."
        };
        show_same(panel, parser, path, &shown, why, Some(At::Now));
        return None;
    };
    panel.caption = panel.timeline.caption(span);
    let base = span.base.map(text).unwrap_or_default();
    let shown = text(span.shown);
    if base != shown {
        let ends = Some((span.base, span.shown));
        show_text(
            panel,
            parser,
            path,
            &base,
            &shown,
            span.base.is_some(),
            ends,
        );
        mark(panel, key, (span.base, &base), (span.shown, &shown));
    } else {
        let why = if second.is_some() {
            "Both have the same text."
        } else {
            same_text(span.shown == At::Now)
        };
        show_same(panel, parser, path, &shown, why, Some(span.shown));
    }
    None
}

/// Marks the phrase the filter found, on behalf of the row `key`.
fn mark(
    panel: &mut Panel,
    key: timeline::Key<Target>,
    base: (Option<At<Target>>, &Arc<str>),
    shown: (At<Target>, &Arc<str>),
) {
    let at = match key {
        timeline::Key::Now => Some(At::Now),
        _ => panel.timeline.restore(key).map(At::Moment),
    };
    let hit = at.and_then(|at| panel.find.found.hits.get(&at).copied());
    if let (Some(hit), Some(file)) = (hit, panel.diff.file()) {
        let [in_old, in_new] = panel.find.places(file, base, shown, hit);
        let marks = history_diff::Marks::new(base.1, &in_old, shown.1, &in_new);
        panel.found_row = panel.diff.mark(marks);
        if let Some(version) = &mut panel.version {
            let lead = version.lead;
            let in_new = in_new.into_iter().map(|r| r.start + lead..r.end + lead);
            version.found = [in_new.collect(), in_old];
        }
    }
}

/// The preview of an undo step: what it changed, or what changed since.
fn preview_step(
    panel: &mut Panel,
    parser: &Parser,
    note: &crate::session::Note,
    step: Option<usize>,
    compare: timeline::Mode,
    now: u64,
) {
    let tree = &note.tree;
    let Some(text) = tree.text_of(step) else {
        panel.error = Some(STALE.into());
        return;
    };
    let children = points::children(tree);
    let stamp = |step| timeline::stamp_of(points::time_of(tree, &children, step), now, system_zone);
    let words = |text: &str| Some(hibi_semantics::count_text(text).words);
    let (base, shown, base_stamp, shown_stamp) = match compare {
        timeline::Mode::ThisEdit => {
            let parent = step.map(|i| tree.steps[i].parent);
            let base = match parent {
                Some(parent) => match tree.text_of(parent) {
                    Some(base) => Some(base.to_string()),
                    None => {
                        panel.error = Some(STALE.into());
                        return;
                    }
                },
                None => None,
            };
            (base, text.to_string(), parent.map(stamp), stamp(step))
        }
        timeline::Mode::SinceThen => (
            Some(text.to_string()),
            note.edit.text.clone(),
            Some(stamp(step)),
            "Now".to_owned(),
        ),
    };
    panel.caption = timeline::caption(base_stamp.as_deref(), &shown_stamp, words(&shown));
    let older = base.is_some();
    let base = base.unwrap_or_default();
    if base == shown {
        let why = same_text(shown == note.edit.text);
        show_same(panel, parser, &note.title, &shown, why, None);
    } else {
        show_text(panel, parser, &note.title, &base, &shown, older, None);
    }
}

#[cfg(test)]
impl super::History {
    /// The formatted page's text and what is marked on it.
    pub(crate) fn page_marks(&self) -> Option<(&str, &crate::history_marks::Marks)> {
        let version = self.panel.as_ref()?.version.as_ref()?;
        Some((version.text(), &version.marks))
    }
}
