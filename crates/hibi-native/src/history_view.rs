//! A version, or a comparison of two, as a tab draws it. A comparison is one page made by
//! [`history_compose`]: what was taken out stays in its place, struck through, and what was put
//! in is tinted. The page can't be edited; what answers the pointer lies over it.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use hibi_lezer_md::{Parser, Span as Node};
use hibi_theme::{Colors, metrics};
use rune::{
    Color, El, LineFill, ScrollSpec, Span, TextEdit, TextHighlight, Tx, col, el, row, text,
    text_input,
};
use rune_kit::{Kit, ScrollBar};

use crate::history_compose::{self as compose, Age, Composite, Side};
use crate::history_diff::{self, Diff, MATCH, PointAt, PutBack};
use crate::preview::Preview;
use crate::session::Origin;
use crate::{BODY, State, UI, color, peek};

/// How the preview shows what is selected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    /// Markdown, or the line diff.
    #[default]
    Source,
    /// Formatted.
    Rendered,
}

/// The element that scrolls the formatted page.
pub const PAGE: &str = "history-rendered";
pub const FIELD: &str = "history-version-text";
/// Longer pages are only shown as source: the renderer draws all of its text at once.
const RENDER_LIMIT: usize = 256 * 1024;
const BAR_W: f32 = 3.0;
/// The most of a change its description repeats, in characters.
const SHORT: usize = 80;
/// Below this contrast between the added tint and the page, added words are underlined too.
const FAINT: f32 = 1.25;

struct Text {
    text: String,
    nodes: Vec<Node>,
    /// How much of the text stands in front of the version, to make a passage render.
    lead: usize,
}

/// The formatted page of a version, or of two compared.
pub struct Version {
    old: Option<Text>,
    new: Text,
    pub composite: Composite,
    edit: TextEdit,
    /// The filter's phrase, in what is shown and in what it is compared with.
    pub found: [Vec<Range<usize>>; 2],
    /// Where the tops and then the ends of the changes, and then of the restyled runs, were
    /// laid out, in the page's content.
    places: Vec<Option<[f32; 4]>>,
    /// Tells one page's layout from the next's.
    id: u64,
}

impl Version {
    /// `old` and `new` are each a whole text and how much of it stands in front of the version.
    pub fn new(
        old: Option<(String, usize)>,
        new: (String, usize),
        parser: &Parser,
        theme: &Colors,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let read = |(text, lead): (String, usize)| Text {
            nodes: parser.parse(&text).unwrap_or_default(),
            text,
            lead,
        };
        let (old, new) = (old.map(read), read(new));
        let composite = match &old {
            Some(old) => {
                // What is concealed doesn't depend on the colors.
                let hidden =
                    |t: &Text| Preview::new(&t.text, &t.nodes, usize::MAX..usize::MAX, theme);
                let (a, b) = (hidden(old), hidden(&new));
                compose::compose(side(old, &a), side(&new, &b))
            }
            None => compose::alone(&new.text),
        };
        Self {
            edit: TextEdit::new(composite.text.clone()),
            composite,
            old,
            new,
            found: Default::default(),
            places: Vec::new(),
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub fn is(&self, id: u64) -> bool {
        self.id == id
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.edit.text
    }

    /// The lines of each version a change stands for, as [`history_diff::Block`] counts them,
    /// without what frames a passage.
    pub fn blocks(&self) -> Vec<history_diff::Block> {
        let lines = |text: Option<&Text>, range: &Range<usize>| {
            let Some(Text { text, lead, .. }) = text else {
                return 1..1;
            };
            let front = text[..*lead].matches('\n').count() as u32;
            let line = |at: usize| {
                let past = at == text.len() && !text.is_empty() && !text.ends_with('\n');
                text[..at].matches('\n').count() as u32 + 1 + u32::from(past)
            };
            let from = line(range.start);
            let to = if range.is_empty() {
                from
            } else {
                line(range.end)
            };
            from.saturating_sub(front).max(1)..to.saturating_sub(front).max(1)
        };
        self.composite
            .regions
            .iter()
            .map(|region| {
                let (mut old, mut new) = (region.old.clone(), region.new.clone());
                // A block alone at the end takes the blank line before it along, or putting
                // it back would run it into the block above.
                if new.is_empty()
                    && let Some(text) = &self.old
                {
                    old = with_blank(&text.text, old);
                } else if old.is_empty() {
                    new = with_blank(&self.new.text, new);
                }
                history_diff::Block {
                    old: lines(self.old.as_ref(), &old),
                    new: lines(Some(&self.new), &new),
                }
            })
            .collect()
    }

    /// Where the found phrase is on the page.
    fn found(&self) -> Vec<Range<usize>> {
        let leads = [self.new.lead, self.old.as_ref().map_or(0, |t| t.lead)];
        let mut all: Vec<Range<usize>> = [Age::New, Age::Old]
            .into_iter()
            .zip(&self.found)
            .zip(leads)
            .flat_map(|((age, ranges), lead)| {
                ranges
                    .iter()
                    .flat_map(move |r| self.composite.places(age, &(r.start + lead..r.end + lead)))
            })
            .collect();
        all.sort_by_key(|r| r.start);
        all
    }
}

/// `range`, with the blank lines before it when nothing is written after it.
fn with_blank(text: &str, range: Range<usize>) -> Range<usize> {
    let head = text[..range.start].trim_end();
    if range.is_empty() || head.is_empty() || !text[range.end..].trim().is_empty() {
        return range;
    }
    let start = text[head.len()..range.start]
        .find('\n')
        .map_or(range.start, |at| head.len() + at + 1);
    start..range.end
}

fn side<'a>(text: &'a Text, preview: &'a Preview) -> Side<'a> {
    Side {
        text: &text.text,
        nodes: &text.nodes,
        concealed: &preview.concealed,
        replacements: &preview.replacements,
    }
}

/// What the page is drawn with.
pub struct Page<'a> {
    /// The changes that can be put back.
    pub changes: &'a Diff,
    /// Said above a page with nothing to mark.
    pub same: Option<&'a str>,
    pub note: usize,
    pub put: PutBack,
    pub point: PointAt,
}

/// What was taken out, as it reads on the page: soft, and struck through.
fn gone_ink(theme: &Colors) -> Color {
    history_diff::blend(color(theme.muted), color(theme.status_danger), 0.55)
}

fn underlined(theme: &Colors, tint: Color) -> bool {
    let page = color(theme.background);
    let over = history_diff::blend(page, Color { a: 1.0, ..tint }, tint.a);
    let (a, b) = (page.luminance() + 0.05, over.luminance() + 0.05);
    a.max(b) / a.min(b) < FAINT
}

/// The formatted page of `version`, marked.
pub fn page(s: &State, version: &Version, page: Page, theme: &Colors, k: &Kit) -> El {
    let muted = color(theme.muted);
    if version.edit.text.len() > RENDER_LIMIT {
        return col().w_full().padding(metrics::SPACE_4).child(
            text("This version is too long to render. Show its source instead.")
                .key("history-preview")
                .font(UI)
                .color(muted)
                .wrap(),
        );
    }
    let mut images = s.images.share();
    let file = match &s.notes[page.note].origin {
        Origin::File(path) => Some(path.as_path()),
        _ => None,
    };
    let mut drawn = |t: &Text| {
        let chosen = usize::MAX..usize::MAX;
        Preview::excerpt(s, &t.text, &t.nodes, file, chosen, &mut images, theme)
    };
    let composite = &version.composite;
    let new = drawn(&version.new);
    let mut preview = match &version.old {
        Some(old) => {
            let older = drawn(old);
            Preview::splice(composite, (older, &old.text), (new, &version.new.text))
        }
        None => new,
    };

    let danger = color(theme.status_danger);
    let success = color(theme.status_success);
    let gone = gone_ink(theme);
    let tint = history_diff::added_tint(theme, k.dark);
    for range in composite.removed.iter().chain(&composite.old_blocks) {
        preview
            .styles
            .push(Span::new(range.start, range.end).color(gone));
        preview.strikes.push((range.start, range.end, Some(gone)));
    }
    // Not by color alone: struck for what went, a line under what came where the tint is faint.
    if underlined(theme, tint) {
        for range in &composite.added {
            let mut span = Span::new(range.start, range.end);
            span.underline = Some(success);
            preview.styles.push(span);
        }
    }
    let wash = Color {
        a: tint.a * 0.5,
        ..tint
    };
    for range in &composite.new_blocks {
        let mut fill = LineFill::new(range.start, range.end)
            .bg(wash)
            .left_bar(BAR_W, success)
            .radius(3.0);
        // The edge stands beside the words, not on them.
        fill.outset_x = BAR_W * 3.0;
        preview.fills.push(fill);
    }
    let overlaps = |all: &[Range<usize>], range: &Range<usize>| {
        all.iter()
            .any(|r| r.start < range.end && range.start < r.end)
    };
    // A widget that stands for what came or went says so on its edge.
    preview.edge_widgets(|range| {
        let new = overlaps(&composite.new_blocks, range) || overlaps(&composite.added, range);
        let old = overlaps(&composite.old_blocks, range) || overlaps(&composite.removed, range);
        (new || old).then(|| {
            let bar = el()
                .key(format!("history-edge-{}", range.start))
                .w(BAR_W)
                .radius(BAR_W / 2.0)
                .fill(if old { danger } else { success })
                .a11y_hidden();
            (bar, if old { 0.55 } else { 1.0 })
        })
    });
    for (i, moved) in composite.moved.iter().enumerate() {
        let label = row().w_full().justify_end().child(
            text("moved")
                .key(format!("history-moved-{i}"))
                .role("note")
                .label("Moved here")
                .font(peek::small())
                .color(muted),
        );
        preview.below(moved.end, label, ("moved", i));
    }

    // Writing that only looks different is tinted more lightly than what is new.
    let marked = composite.added.iter().map(|range| (range, tint));
    let restyled = composite.formatted.iter().map(|(range, _)| (range, wash));
    let mut highlights: Vec<TextHighlight> = marked
        .chain(restyled)
        .map(|(range, tint)| {
            TextHighlight::new(range.clone(), tint)
                .pad(0.0)
                .vpad(0.0)
                .radius(3.0)
        })
        .collect();
    let find = history_diff::find_colors(k);
    let found = version.found();
    for range in &found {
        highlights.push(find.highlight(range.clone(), true).pad(0.0));
    }
    if let Some(first) = found.first() {
        highlights.push(TextHighlight::caret(first.start, Color::TRANSPARENT).key(MATCH));
    }

    // Where each change and each restyled run starts and ends, without the space around it.
    let spots: Vec<Range<usize>> = composite
        .regions
        .iter()
        .map(|r| r.at.clone())
        .chain(composite.formatted.iter().map(|f| f.0.clone()))
        .map(|range| {
            let part = &composite.text[range.clone()];
            let start = range.start + (part.len() - part.trim_start().len());
            start.min(range.end)..(start + part.trim().len()).min(range.end)
        })
        .collect();
    let mut keys = Vec::new();
    for (name, end) in [("top", false), ("end", true)] {
        for (i, spot) in spots.iter().enumerate() {
            let key = format!("history-spot-{name}-{i}");
            let at = if end { spot.end } else { spot.start };
            highlights.push(TextHighlight::caret(at, Color::TRANSPARENT).key(key.clone()));
            keys.push(key);
        }
    }

    let field = text_input(&version.edit, BODY)
        .key(FIELD)
        .label("Version")
        .read_only(true)
        .w_full()
        .color(color(theme.ink));
    let field = preview
        .decorate(field, theme)
        .text_highlights(highlights)
        .inert();

    let id = version.id;
    // Fills the page, so that a new page or another size reads the places again.
    let watch = (!keys.is_empty()).then(|| {
        el().key(format!("history-places-{id}"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .a11y_hidden()
            .inert()
            .on_layout_tx(move |_: &mut State, _, tx: &mut Tx| {
                tx.read_highlights_after_layout(
                    PAGE,
                    keys.clone(),
                    move |s: &mut State, read, tx| {
                        let places: Vec<_> = read
                            .highlights
                            .iter()
                            .map(|h| h.as_ref().map(|h| h.content_rect(read.scroll_offset)))
                            .collect();
                        match s.history.page(id) {
                            Some(version) if version.places != places => version.places = places,
                            _ => tx.live_only(),
                        }
                    },
                );
            })
    });

    col()
        .key("history-preview")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            col()
                .key(PAGE)
                .on_scroll_offset_state(crate::history::tip_scrolled(1))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        .child(
                            col()
                                .w_full()
                                .px(metrics::SPACE_4)
                                .py(metrics::SPACE_3)
                                .gap(metrics::SPACE_2)
                                .children(page.same.map(|same| {
                                    text(same.to_owned())
                                        .key("history-same")
                                        .role("status")
                                        .font(peek::small())
                                        .color(muted)
                                        .wrap()
                                }))
                                .child(field),
                        )
                        .children(watch)
                        .children(over(version, &page, k)),
                )
                .scroll_bar(k),
        )
}

fn short(writing: &str) -> String {
    let words = writing.split_whitespace().collect::<Vec<_>>().join(" ");
    match words.char_indices().nth(SHORT) {
        Some((end, _)) => format!("{}…", words[..end].trim_end()),
        None => words,
    }
}

/// What a change is read out as.
fn described(region: &compose::Region) -> String {
    let (removed, added) = (short(&region.removed), short(&region.added));
    match (removed.is_empty(), added.is_empty()) {
        (false, false) => format!("Removed: {removed}. Added: {added}"),
        (false, true) => format!("Removed: {removed}"),
        (true, false) => format!("Added: {added}"),
        (true, true) => "Formatting changed".to_owned(),
    }
}

/// What lies over the page: for each change, a band that names it and shows its put-back
/// button, and for each restyled run, what changed about it.
fn over(version: &Version, page: &Page, k: &Kit) -> Vec<El> {
    let composite = &version.composite;
    let (regions, restyled) = (composite.regions.len(), composite.formatted.len());
    let spots = regions + restyled;
    if version.places.len() != 2 * spots {
        return Vec::new();
    }
    let span = |i: usize| Some((version.places[i]?, version.places[spots + i]?));
    let mut out = Vec::new();
    for (i, region) in composite.regions.iter().enumerate() {
        let Some((top, end)) = span(i) else {
            continue;
        };
        let height = (end[1] + end[3] - top[1]).max(top[3]);
        let point = page.point;
        out.push(
            col()
                .key(format!("history-change-{i}"))
                .role("note")
                .label(described(region))
                .pin(Some(0.0), Some(top[1]), Some(0.0), None)
                .h(height)
                .hover_group()
                .on_hover_change(move |s: &mut State, inside, _| {
                    if inside {
                        point(s, i);
                    }
                })
                .children(page.changes.button(i, page.put, page.point, k)),
        );
    }
    for (i, (_, said)) in composite.formatted.iter().enumerate() {
        let Some((top, end)) = span(regions + i) else {
            continue;
        };
        // On one line, over the run; over several, across them.
        let one = (end[1] - top[1]).abs() < 1.0;
        let width = one.then(|| (end[0] - top[0]).max(BAR_W));
        let left = if one { top[0] } else { metrics::SPACE_4 };
        let right = (!one).then_some(metrics::SPACE_4 + 28.0);
        let mut note = el()
            .key(format!("history-formatted-{i}"))
            .role("note")
            .label(said.clone())
            .help(said.clone())
            .pin(Some(left), Some(top[1]), right, None)
            .h((end[1] + end[3] - top[1]).max(top[3]));
        if let Some(width) = width {
            note = note.w(width);
        }
        out.push(note);
    }
    out
}
