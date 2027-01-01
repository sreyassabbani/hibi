//! One preview made of stretches of two: a comparison's page is drawn as each version is drawn,
//! without parsing what it holds of both.

use std::ops::Range;

use rune::LineFill;
use rune::col;

use super::{Gap, Preview, Widget, Window};
use crate::history_compose::{Age, Composite};
use crate::history_text::line_starts;

/// Where a point of one version is on the page. At the seam of two stretches, `after` takes
/// the one that ends there.
fn point(page: &Composite, age: Age, at: usize, after: bool) -> Option<usize> {
    page.pieces
        .iter()
        .filter(|p| p.from == age)
        .find(|p| {
            if after {
                p.source < at && at <= p.source + p.len
            } else {
                p.source <= at && at < p.source + p.len
            }
        })
        .map(|p| at - p.source + p.at)
}

/// A background cut into stretches, as a code block compared line by line is, is one again, so
/// its corners round only at its ends.
fn joined(mut fills: Vec<LineFill>, text: &str) -> Vec<LineFill> {
    fills.sort_by_key(|f| f.start);
    let mut out: Vec<LineFill> = Vec::new();
    for fill in fills {
        let same = out.iter_mut().rev().find(|had| {
            had.bg == fill.bg
                && had.left_bar == fill.left_bar
                && had.radius == fill.radius
                && (had.outset_x, had.outset_y) == (fill.outset_x, fill.outset_y)
        });
        match same {
            // Nothing but the end of a line between them.
            Some(had)
                if text
                    .get(had.end as usize..fill.start as usize)
                    .is_none_or(|between| between.is_empty() || between == "\n") =>
            {
                had.end = had.end.max(fill.end);
            }
            _ => out.push(fill),
        }
    }
    out
}

impl Preview {
    /// The preview of `page`, made from the previews of its two versions.
    pub fn splice(page: &Composite, old: (Preview, &str), new: (Preview, &str)) -> Preview {
        let mut out = Preview {
            window: Window::everything(),
            ..Preview::default()
        };
        let composed = line_starts(&page.text);
        for (age, (preview, source)) in [(Age::Old, old), (Age::New, new)] {
            let places = |range: Range<usize>| page.places(age, &range);
            for range in preview.concealed {
                out.concealed.extend(places(range));
            }
            for (range, with) in preview.replacements {
                // What is shown instead stands for all of its range or none.
                if let [to] = places(range.clone()).as_slice()
                    && to.len() == range.len()
                {
                    out.replacements.push((to.clone(), with));
                }
            }
            for span in preview.styles {
                for to in places(span.start as usize..span.end as usize) {
                    let mut span = span.clone();
                    (span.start, span.end) = (to.start as u32, to.end as u32);
                    out.styles.push(span);
                }
            }
            for (range, points) in preview.spacing {
                out.spacing
                    .extend(places(range).into_iter().map(|to| (to, points)));
            }
            for (start, end, ink) in preview.strikes {
                out.strikes.extend(
                    places(start..end)
                        .into_iter()
                        .map(|to| (to.start, to.end, ink)),
                );
            }
            for fill in preview.fills {
                for to in places(fill.start as usize..fill.end as usize) {
                    let mut fill = fill;
                    (fill.start, fill.end) = (to.start as u32, to.end as u32);
                    out.fills.push(fill);
                }
            }
            for gap in preview.gaps {
                let at = point(page, age, gap.at, false).or_else(|| point(page, age, gap.at, true));
                out.gaps.extend(at.map(|at| Gap { at, ..gap }));
            }
            let lines = line_starts(source);
            for (line, layout) in preview.indents {
                let to = lines.get(line).and_then(|&at| point(page, age, at, false));
                if let Some(to) = to {
                    // A line takes the layout of what begins it.
                    let line = composed.partition_point(|&start| start <= to) - 1;
                    if composed[line] == to {
                        out.indents.push((line, layout));
                    }
                }
            }
            for widget in preview.widgets {
                let first = point(page, age, widget.at, widget.over);
                let at = first.or_else(|| point(page, age, widget.at, !widget.over));
                let Some(at) = at else { continue };
                // The same widget of both versions is two elements.
                let child = col()
                    .key(format!("history-widget-{age:?}-{}", widget.at))
                    .w_full()
                    .child(widget.child);
                out.widgets.push(Widget {
                    at,
                    child,
                    ..widget
                });
            }
        }
        out.fills = joined(out.fills, &page.text);
        out.concealed.sort_by_key(|r| r.start);
        out.gaps.sort_by_key(|g| g.at);
        out.widgets.sort_by_key(|w| w.at);
        out.indents.sort_by_key(|i| i.0);
        out
    }
}
