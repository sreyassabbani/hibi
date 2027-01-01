//! One version's Markdown source: colored as the editor colors source, numbered by line, and
//! built only where it can be seen.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use hibi_lezer_md::Parser;
use hibi_theme::Colors;
use rune::{El, ScrollSpec, Span, TextHighlight, col, row, text};
use rune_kit::{Kit, ScrollBar};

use crate::State;
use crate::history_diff::{self, LINE_H, MATCH, Palette};
use crate::preview::Preview;

/// The element holding the view, and the one that scrolls in it.
pub const SOURCE: &str = "history-source";
pub const SOURCE_SCROLL: &str = "history-source/scroll";

/// One line: what it says, how it is colored, and where the filter's phrase is in it.
#[derive(Default)]
struct Line {
    text: String,
    spans: Vec<Span>,
    strikes: Vec<(usize, usize, Option<rune::Color>)>,
}

pub struct Plain {
    text: Rc<str>,
    /// The bytes of `text` that are shown: the rest only makes a passage parse as it does in
    /// its note.
    shown: Range<usize>,
    /// How many lines of the note come before what is shown.
    above: u32,
    nodes: Vec<hibi_lezer_md::Span>,
    typst: bool,
    /// Found phrases, as bytes of `text`.
    found: Vec<Range<usize>>,
    /// The lines as last drawn, and the colors they were drawn in.
    drawn: RefCell<Option<(Colors, Rc<Vec<Line>>)>>,
}

impl Plain {
    pub fn new(text: &str, shown: Range<usize>, above: u32, parser: &Parser, typst: bool) -> Self {
        Self {
            text: text.into(),
            shown,
            above,
            nodes: parser.parse(text).unwrap_or_default(),
            typst,
            found: Vec::new(),
            drawn: RefCell::default(),
        }
    }

    /// Marks `found`, as bytes of what is shown. Returns the row of the first one.
    pub fn mark(&mut self, found: &[Range<usize>]) -> Option<String> {
        let from = self.shown.start;
        self.found = found.iter().map(|r| r.start + from..r.end + from).collect();
        let first = self.found.first()?.start;
        let line = self.text[from..first].matches('\n').count();
        Some(row_key(line))
    }

    #[cfg(test)]
    pub fn marked(&self) -> Vec<String> {
        self.found
            .iter()
            .map(|r| self.text[r.clone()].into())
            .collect()
    }

    fn lines(&self, theme: &Colors) -> Rc<Vec<Line>> {
        if let Some((drawn, lines)) = &*self.drawn.borrow()
            && drawn == theme
        {
            return lines.clone();
        }
        let preview = Preview::source_text(&self.text, &self.nodes, self.typst, theme);
        let shown = &self.text[self.shown.clone()];
        let mut starts = Vec::new();
        let mut lines = Vec::new();
        let mut at = self.shown.start;
        for line in shown.split_inclusive('\n') {
            starts.push(at..at + line.trim_end_matches(['\n', '\r']).len());
            lines.push(Line {
                text: line.trim_end_matches(['\n', '\r']).to_owned(),
                ..Line::default()
            });
            at += line.len();
        }
        // The lines a range of `text` covers, with its bytes in each.
        let over = |range: Range<usize>, each: &mut dyn FnMut(usize, Range<usize>)| {
            let first = starts.partition_point(|line| line.end <= range.start);
            for (i, line) in starts.iter().enumerate().skip(first) {
                if line.start >= range.end {
                    break;
                }
                let (from, to) = (range.start.max(line.start), range.end.min(line.end));
                if from < to {
                    each(i, from - line.start..to - line.start);
                }
            }
        };
        for span in &preview.styles {
            over(span.start as usize..span.end as usize, &mut |i, r| {
                let mut span = span.clone();
                (span.start, span.end) = (r.start as u32, r.end as u32);
                lines[i].spans.push(span);
            });
        }
        for &(start, end, ink) in &preview.strikes {
            over(start..end, &mut |i, r| {
                lines[i].strikes.push((r.start, r.end, ink))
            });
        }
        let lines = Rc::new(lines);
        *self.drawn.borrow_mut() = Some((*theme, lines.clone()));
        lines
    }
}

fn row_key(line: usize) -> String {
    format!("history-source-line-{}", line + 1)
}

/// The source, as rows.
pub fn view(plain: &Plain, theme: &Colors, k: &Kit) -> El {
    let lines = plain.lines(theme);
    let palette = Palette::new(theme, k);
    let above = plain.above;
    let digits = (lines.len() + above as usize).to_string().len();
    let number_w = digits as f32 * 6.1 + 8.0;
    // Found phrases by line: one may run over several.
    let from = plain.shown.start;
    let mut found: Vec<(usize, Range<usize>)> = Vec::new();
    for range in &plain.found {
        let mut at = range.start;
        for piece in plain.text[range.clone()].split_inclusive('\n') {
            let start = plain.text[..at].rfind('\n').map_or(0, |i| i + 1).max(from);
            let line = plain.text[from..start].matches('\n').count();
            let end = at + piece.trim_end_matches(['\n', '\r']).len();
            if end > at {
                found.push((line, at - start..end - start));
            }
            at += piece.len();
        }
    }
    let count = lines.len();
    let rows = col().key("history-source-rows").w_full().virtual_rows(
        count,
        LINE_H,
        |_: &State, at| row_key(at).into(),
        move |_: &State, at| {
            let Some(line) = lines.get(at) else {
                return rune::el();
            };
            let marked: Vec<Range<usize>> = found
                .iter()
                .filter(|(i, _)| *i == at)
                .map(|(_, r)| r.clone())
                .collect();
            let n = at as u32 + 1 + above;
            let mut code = text(line.text.clone())
                .key(format!("history-source-text-{}", at + 1))
                .font(palette.code)
                .color(palette.ink)
                .w_full()
                .wrap_anywhere()
                .spans(line.spans.clone())
                .strikes(line.strikes.clone());
            if !marked.is_empty() {
                let first = found.first().is_some_and(|(i, _)| *i == at);
                code = code.text_highlights(marked.into_iter().enumerate().map(|(i, range)| {
                    let mark: TextHighlight = palette.find.highlight(range, true).pad(0.0);
                    if first && i == 0 {
                        mark.key(MATCH)
                    } else {
                        mark
                    }
                }));
            }
            row()
                .key(row_key(at))
                .role("listitem")
                .w_full()
                .min_h(LINE_H)
                .items_stretch()
                .child(history_diff::number_cell(
                    format!("history-source-number-{}", at + 1),
                    Some(n),
                    number_w,
                    palette.faint,
                    &palette,
                ))
                .child(col().grow(1.0).min_w(0.0).pl(8.0).pr(12.0).child(code))
        },
    );
    col().key(SOURCE).w_full().grow(1.0).min_h(0.0).child(
        col()
            .key("history-preview")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(
                col()
                    .key(SOURCE_SCROLL)
                    .on_scroll_offset_state(crate::history::tip_scrolled(1))
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .py(hibi_theme::metrics::SPACE_2)
                    .child(rows)
                    .scroll_bar(k),
            ),
    )
}
