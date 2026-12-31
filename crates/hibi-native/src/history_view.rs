//! The selected version as a tab draws it, with what its span changed marked on the text. Added
//! words are tinted and removed ones leave a red mark. Nothing marked moves the text: tints and
//! marks are paint, and what answers the pointer lies over the page.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use hibi_lezer_md::{Parser, Span as Node};
use hibi_theme::{Colors, metrics};
use rune::{Color, El, ScrollSpec, TextEdit, TextHighlight, Tx, col, el, row, text, text_input};
use rune_kit::{Kit, ScrollBar};

use crate::history_diff::{self, Diff, MATCH, PointAt, PutBack};
use crate::history_marks::Marks;
use crate::preview::Preview;
use crate::session::Origin;
use crate::{BODY, State, UI, color, peek};

/// How the preview shows the span.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    /// The line diff.
    #[default]
    Source,
    /// The shown text, formatted and marked.
    Rendered,
}

/// The element that scrolls the formatted page.
pub const PAGE: &str = "history-rendered";
const FIELD: &str = "history-version-text";
/// Longer versions are only shown as source: the renderer draws all of its text at once.
const RENDER_LIMIT: usize = 256 * 1024;
const BAR_W: f32 = 3.0;
/// The width that answers the pointer over a removal's mark.
const HIT_W: f32 = 11.0;

/// The newer text of the span, and what to mark on it.
pub struct Version {
    edit: TextEdit,
    nodes: Vec<Node>,
    pub marks: Marks,
    /// How much of the text stands in front of the version, to make a passage render.
    pub lead: usize,
    /// The filter's phrase, in the shown text and in the older one.
    pub found: [Vec<Range<usize>>; 2],
    /// Where the removals, then the tops and then the ends of the changed blocks, then those
    /// of the edge bars, were laid out, in the page's content.
    places: Vec<Option<[f32; 4]>>,
    /// Tells one page's layout from the next's.
    id: u64,
}

impl Version {
    pub fn new(text: &str, parser: &Parser, marks: Marks) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            nodes: parser.parse(text).unwrap_or_default(),
            edit: TextEdit::new(text),
            marks,
            lead: 0,
            found: Default::default(),
            places: Vec::new(),
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.edit.text
    }

    pub fn is(&self, id: u64) -> bool {
        self.id == id
    }
}

/// What the page is drawn with.
pub struct Page<'a> {
    pub diff: &'a Diff,
    /// Said above a page with nothing to mark.
    pub same: Option<&'a str>,
    pub note: usize,
    pub put: PutBack,
    pub point: PointAt,
}

/// The formatted page of `version`, marked.
pub fn page(s: &State, version: &Version, page: Page, theme: &Colors, k: &Kit) -> El {
    let source = &version.edit.text;
    let muted = color(theme.muted);
    if source.len() > RENDER_LIMIT {
        return col().w_full().padding(metrics::SPACE_4).child(
            text("This version is too long to render. Show its source instead.")
                .key("history-preview")
                .font(UI)
                .color(muted)
                .wrap(),
        );
    }
    let mut images = s.images.share();
    let mut preview = Preview::excerpt(
        s,
        source,
        &version.nodes,
        match &s.notes[page.note].origin {
            Origin::File(path) => Some(path.as_path()),
            _ => None,
        },
        usize::MAX..usize::MAX,
        &mut images,
        theme,
    );
    let marks = &version.marks;
    let added = color(theme.status_success);
    let removed = color(theme.status_danger);

    // A widget that stands for changed source says so on its edge.
    let covered = preview.edge_widgets(|range| {
        let new = marks.added.iter().any(|r| overlaps(r, range));
        let gone = marks.removed.iter().any(|r| within(r.at, range));
        (new || gone).then(|| {
            el().key(format!("history-edge-{}", range.start))
                .w(BAR_W)
                .radius(BAR_W / 2.0)
                .fill(if new { added } else { removed })
                .a11y_hidden()
        })
    });
    let hidden = hidden(&preview.concealed, &version.nodes);
    let (tinted, edges) = tints(&marks.added, &hidden, &covered, &version.nodes, source);
    let tint = history_diff::added_tint(theme, k.dark);
    let mut highlights: Vec<TextHighlight> = tinted
        .into_iter()
        .map(|range| {
            TextHighlight::new(range, tint)
                .pad(0.0)
                .vpad(0.0)
                .radius(3.0)
        })
        .collect();
    let find = history_diff::find_colors(k);
    let [found, gone] = &version.found;
    for range in found {
        highlights.push(find.highlight(range.clone(), true).pad(0.0));
    }
    if let Some(first) = found.first() {
        highlights.push(TextHighlight::caret(first.start, Color::TRANSPARENT).key(MATCH));
    }
    // A phrase only the older text has is found on the mark of what was taken.
    let lost = found
        .is_empty()
        .then(|| gone.first())
        .flatten()
        .and_then(|range| marks.removed.iter().position(|r| overlaps(&r.old, range)));
    for (i, removal) in marks.removed.iter().enumerate() {
        let widget = covered.iter().any(|range| within(removal.at, range));
        if lost == Some(i) {
            highlights.push(
                TextHighlight::caret(removal.at, find.current_bg)
                    .caret_width(BAR_W * 3.0)
                    .radius(3.0)
                    .key(MATCH),
            );
        }
        let ink = if widget { Color::TRANSPARENT } else { removed };
        highlights.push(
            TextHighlight::caret(removal.at, ink)
                .caret_width(BAR_W)
                .caret_inset(2.0)
                .radius(BAR_W / 2.0)
                .key(format!("history-removed-{i}")),
        );
    }
    for (i, block) in marks.blocks.iter().enumerate() {
        let (start, end) = if block.is_empty() {
            let at = marks.removed.iter().find(|r| r.block == i).map(|r| r.at);
            let at = at.unwrap_or(block.start);
            (at, at)
        } else {
            (block.start, block.end)
        };
        for (at, name) in [(start, "top"), (end, "end")] {
            highlights.push(
                TextHighlight::caret(at, Color::TRANSPARENT)
                    .key(format!("history-block-{name}-{i}")),
            );
        }
    }

    for (i, edge) in edges.iter().enumerate() {
        for (at, name) in [(edge.start, "top"), (edge.end, "end")] {
            highlights.push(
                TextHighlight::caret(at, Color::TRANSPARENT).key(format!("history-bar-{name}-{i}")),
            );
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

    let count = marks.removed.len();
    let blocks = marks.blocks.len();
    let keys: Vec<String> = (0..count)
        .map(|i| format!("history-removed-{i}"))
        .chain((0..blocks).map(|i| format!("history-block-top-{i}")))
        .chain((0..blocks).map(|i| format!("history-block-end-{i}")))
        .chain((0..edges.len()).map(|i| format!("history-bar-top-{i}")))
        .chain((0..edges.len()).map(|i| format!("history-bar-end-{i}")))
        .collect();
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
                        .children(over(version, &covered, edges.len(), &page, theme, k)),
                )
                .scroll_bar(k),
        )
}

/// What lies over the page: for each changed block, a band that shows its put-back button,
/// holding the hit areas of its removal marks.
fn over(
    version: &Version,
    covered: &[Range<usize>],
    edges: usize,
    page: &Page,
    theme: &Colors,
    k: &Kit,
) -> Vec<El> {
    let marks = &version.marks;
    let (count, blocks) = (marks.removed.len(), marks.blocks.len());
    if version.places.len() != count + 2 * (blocks + edges) {
        return Vec::new();
    }
    let removed = color(theme.status_danger);
    let place = |at: usize| version.places[at];
    let mut out = Vec::new();
    // Beside what nothing shows of: a rule or a fence. The field would clip a bar of its own.
    let bars = count + 2 * blocks;
    for i in 0..edges {
        let (Some(top), Some(end)) = (place(bars + i), place(bars + edges + i)) else {
            continue;
        };
        out.push(
            el().key(format!("history-bar-{i}"))
                .pin(Some(metrics::SPACE_4 - 10.0), Some(top[1]), None, None)
                .size(BAR_W, (end[1] + end[3] - top[1]).max(top[3]))
                .radius(BAR_W / 2.0)
                .fill(color(theme.status_success))
                .a11y_hidden(),
        );
    }
    for i in 0..blocks {
        let (Some(top), Some(end)) = (place(count + i), place(count + blocks + i)) else {
            continue;
        };
        let block = &marks.blocks[i];
        // A block that ends its line ends where the next one starts.
        let whole = !block.is_empty() && version.edit.text[..block.end].ends_with('\n');
        let bottom = if whole { end[1] } else { end[1] + end[3] };
        let height = (bottom - top[1]).max(top[3]);
        let point = page.point;
        let mut band = col()
            .key(format!("history-region-{i}"))
            .pin(Some(0.0), Some(top[1]), Some(0.0), None)
            .h(height)
            .hover_group()
            .on_hover_change(move |s: &mut State, inside, _| {
                if inside {
                    point(s, i);
                }
            })
            .children(page.diff.button(i, page.put, page.point, k));
        for (n, removal) in marks.removed.iter().enumerate() {
            let Some([x, y, w, h]) = place(n) else {
                continue;
            };
            if removal.block != i {
                continue;
            }
            let tip = removal.tip();
            // A mark under a widget is drawn in the margin beside it instead: on the widget's
            // edge bar where that is red, else clear of the green one.
            let under = covered.iter().find(|range| within(removal.at, range));
            let widget = under.is_some();
            let added = under.is_some_and(|c| marks.added.iter().any(|r| overlaps(r, c)));
            let left = if widget {
                let beside = if added { BAR_W * 2.0 } else { 0.0 };
                metrics::SPACE_4 - 10.0 + BAR_W / 2.0 - beside
            } else {
                x + w / 2.0
            };
            let mark = widget.then(|| {
                el().w(BAR_W)
                    .h(h - 4.0)
                    .radius(BAR_W / 2.0)
                    .fill(removed)
                    .a11y_hidden()
            });
            band = band.child(
                row()
                    .key(format!("history-removal-{n}"))
                    .role("note")
                    .label(tip.clone())
                    .help(tip)
                    .pin(Some(left - HIT_W / 2.0), Some(y - top[1]), None, None)
                    .size(HIT_W, h)
                    .center()
                    .children(mark),
            );
        }
        out.push(band);
    }
    out
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Whether a removal at `at` was inside the source `range`, or just before it.
fn within(at: usize, range: &Range<usize>) -> bool {
    range.start <= at && at < range.end
}

/// What of the source never shows: what is concealed, and the marks of code fences, which can be
/// drawn clear to keep their line.
fn hidden(concealed: &[Range<usize>], nodes: &[Node]) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> = concealed.to_vec();
    all.extend(
        nodes
            .iter()
            .filter(|n| n.kind == "CodeMark")
            .map(|n| n.from..n.to),
    );
    all.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(all.len());
    for range in all {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// Whether any writing in `range` shows. `hidden` is in order and apart.
fn shows(source: &str, range: Range<usize>, hidden: &[Range<usize>]) -> bool {
    let mut at = range.start;
    let first = hidden.partition_point(|h| h.end <= at);
    for h in &hidden[first..] {
        if h.start >= range.end {
            break;
        }
        if h.start > at && !source[at..h.start].trim().is_empty() {
            return true;
        }
        at = at.max(h.end);
    }
    at < range.end && !source[at..range.end].trim().is_empty()
}

/// Turns the added ranges into what to tint and what to mark at its edge. Syntax that never
/// shows tints what it formats, on the same lines; where that shows nothing either, as with a
/// rule or a fence, the block is marked at its edge. What a widget stands for is the widget's.
fn tints(
    added: &[Range<usize>],
    hidden: &[Range<usize>],
    covered: &[Range<usize>],
    nodes: &[Node],
    source: &str,
) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (mut tint, mut edges) = (Vec::new(), Vec::new());
    for range in added {
        if covered.iter().any(|c| overlaps(range, c)) {
            continue;
        }
        if shows(source, range.clone(), hidden) {
            tint.push(range.clone());
            continue;
        }
        if source[range.clone()].trim().is_empty() {
            continue;
        }
        let line = source[..range.start].rfind('\n').map_or(0, |i| i + 1)
            ..source[range.end..]
                .find('\n')
                .map_or(source.len(), |i| range.end + i);
        // The nodes holding the syntax, innermost first.
        let mut holding: Vec<&Node> = nodes
            .iter()
            .filter(|n| n.from <= range.start && n.to >= range.end)
            .filter(|n| !matches!(n.kind, "Document" | "BulletList" | "OrderedList"))
            .collect();
        holding.reverse();
        holding.sort_by_key(|n| n.to - n.from);
        let formatted = holding.iter().find_map(|node| {
            let part = node.from.max(line.start)..node.to.min(line.end);
            shows(source, part.clone(), hidden).then_some(part)
        });
        match formatted {
            Some(part) => tint.push(part),
            None => {
                let block = holding.iter().find(|n| {
                    matches!(
                        n.kind,
                        "FencedCode" | "CodeBlock" | "BlockMath" | "Table" | "HorizontalRule"
                    )
                });
                edges.push(block.map_or(line, |n| n.from..n.to));
            }
        }
    }
    tint.dedup();
    edges.dedup();
    (tint, edges)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is tinted and what is edged when everything `marked` names is added.
    fn tinted(source: &str, added: &[&str]) -> (Vec<String>, Vec<String>) {
        let nodes = Parser::new().unwrap().parse(source).unwrap();
        let concealed: Vec<Range<usize>> = nodes
            .iter()
            .filter(|n| n.kind.ends_with("Mark"))
            .map(|n| n.from..n.to)
            .chain(
                nodes
                    .iter()
                    .filter(|n| n.kind == "HorizontalRule")
                    .map(|n| n.from..n.to),
            )
            .collect();
        let mut at = 0;
        let added: Vec<_> = added
            .iter()
            .map(|part| {
                let from = at + source[at..].find(part).unwrap();
                at = from + part.len();
                from..at
            })
            .collect();
        let hidden = hidden(&concealed, &nodes);
        let (tint, edges) = tints(&added, &hidden, &[], &nodes, source);
        let said = |all: Vec<Range<usize>>| all.iter().map(|r| source[r.clone()].into()).collect();
        (said(tint), said(edges))
    }

    #[test]
    fn syntax_that_never_shows_tints_what_it_formats() {
        let (tint, edges) = tinted("Say *a joy* now\n", &["*", "*"]);
        assert_eq!((tint, edges), (vec!["*a joy*".to_owned()], vec![]));
        let (tint, _) = tinted("## Title\n", &["#"]);
        assert_eq!(tint, ["## Title"]);
        let (tint, edges) = tinted("plain words\n", &["words"]);
        assert_eq!((tint, edges), (vec!["words".to_owned()], vec![]));
    }

    #[test]
    fn a_rule_or_a_fence_with_nothing_to_tint_is_edged() {
        let (tint, edges) = tinted("a\n\n---\n", &["---"]);
        assert_eq!((tint, edges), (vec![], vec!["---".to_owned()]));
        let (_, edges) = tinted("```\ncode\n```\n", &["```"]);
        assert_eq!(edges, ["```\ncode\n```"]);
    }
}
