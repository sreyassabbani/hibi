//! GFM table widgets backed by the byte ranges of the Markdown editor.

use std::ops::Range;

use hibi_theme::metrics;
use rune::{Align, El, TextStyle, col, row, text};

use super::{Ctx, Tree, Widget, reveal_source};
use crate::{BODY, color, session::State};

impl Ctx<'_> {
    /// Reveal the table's source if editing or selecting it. A cell click places the
    /// same editor's caret at that cell, so editing needs no separate history.
    pub fn table(&mut self, i: usize, target: Option<usize>) -> bool {
        let range = self.range(i);
        if self.touched(&range) {
            return false;
        }
        let Some(delimiter) = self.child(i, "TableDelimiter") else {
            return false;
        };
        let columns = cells(self.src, self.range(delimiter))
            .into_iter()
            .map(|r| alignment(&self.src[r]))
            .collect::<Vec<_>>();
        if columns.is_empty() {
            return false;
        }
        if self.space_over(range.end, ("table", &self.src[range.clone()])) {
            self.conceal(range);
            return true;
        }
        let rows = self.kids[i]
            .iter()
            .copied()
            .filter(|&k| matches!(self.kind(k), "TableHeader" | "TableRow"));
        let border = color(self.theme.border);
        let mut table = col()
            .key(format!("table-{}", range.start))
            .role("table")
            .column_count(columns.len())
            .border_sides([1.0, 0.0, 0.0, 1.0], border);
        let mut row_count = 0;
        for (r, node) in rows.enumerate() {
            let header = self.kind(node) == "TableHeader";
            let row_range = self.range(node);
            let mut line = row().role("row").row_index(r).items_stretch();
            let mut source_cells = cells(self.src, row_range.clone()).into_iter();
            for (c, &align) in columns.iter().enumerate() {
                let cell = source_cells.next().unwrap_or(row_range.end..row_range.end);
                let at = cell.start;
                let mut element = self
                    .cell_text(node, cell)
                    .key(format!("table-{}-{r}-{c}", range.start))
                    .role(if header { "columnheader" } else { "cell" })
                    .column_index(c)
                    .font(if header {
                        TextStyle {
                            weight: 600.0,
                            ..BODY
                        }
                    } else {
                        BODY
                    })
                    .color(color(self.theme.ink))
                    .align(align)
                    .wrap_anywhere()
                    .w(0.0)
                    .min_w(0.0)
                    .grow(1.0)
                    .px(metrics::SPACE_3)
                    .py(metrics::SPACE_2)
                    .border_sides([0.0, 1.0, 1.0, 0.0], border);
                if let Some(index) = target {
                    element = element.on_press(move |s: &mut State, tx: &mut rune::Tx| {
                        reveal_source(s, index, at, tx);
                    });
                }
                if header {
                    element = element.fill(color(self.theme.surface));
                }
                line = line.child(element);
            }
            table = table.child(line);
            row_count += 1;
        }
        self.conceal(range.clone());
        self.out.widgets.push(Widget::over(
            range.end,
            table.row_count(row_count),
            ("table", &self.src[range.clone()]),
        ));
        true
    }

    fn cell_text(&self, row: usize, cell: Range<usize>) -> El {
        let source = &self.src[cell.clone()];
        // Reuse the same inline decoration rules as the note. Lezer has no
        // TableCell node for an empty cell, so its range comes from the row.
        let nodes = self.kids[row]
            .iter()
            .copied()
            .find(|&k| self.kind(k) == "TableCell" && self.range(k) == cell)
            .map_or_else(Vec::new, |node| {
                self.nodes[node + 1..]
                    .iter()
                    .take_while(|n| n.from < cell.end && n.to <= cell.end)
                    .cloned()
                    .map(|mut n| {
                        n.from -= cell.start;
                        n.to -= cell.start;
                        n
                    })
                    .collect()
            });
        let tree = Tree::new(&nodes);
        let mut cx = Ctx::new(
            source,
            &nodes,
            &tree,
            source.len()..source.len(),
            self.theme,
        );
        for i in 0..nodes.len() {
            cx.node(i);
        }
        for (at, _) in source.match_indices("\\|") {
            cx.conceal(at..at + 1);
        }
        let mut visible = String::new();
        let mut offsets = vec![0; source.len() + 1];
        let mut hidden = cx.out.concealed;
        hidden.sort_unstable_by_key(|r| r.start);
        let mut ranges = hidden.into_iter().peekable();
        let mut hide_until = 0;
        for (at, ch) in source.char_indices() {
            while ranges.peek().is_some_and(|r| r.start <= at) {
                hide_until = hide_until.max(ranges.next().unwrap().end);
            }
            offsets[at] = visible.len();
            if at >= hide_until {
                visible.push(ch);
            }
        }
        offsets[source.len()] = visible.len();
        let spans = cx.out.styles.into_iter().map(|mut span| {
            span.start = offsets[span.start as usize] as u32;
            span.end = offsets[span.end as usize] as u32;
            span
        });
        let strikes = cx
            .out
            .strikes
            .into_iter()
            .map(|(lo, hi, color)| (offsets[lo], offsets[hi], color));
        text(visible)
            .spans(spans.collect::<Vec<_>>())
            .strikes(strikes)
    }
}

fn alignment(delimiter: &str) -> Align {
    match (delimiter.starts_with(':'), delimiter.ends_with(':')) {
        (true, true) => Align::Center,
        (false, true) => Align::End,
        _ => Align::Start,
    }
}

/// Leading and trailing pipes are optional, and a backslash can escape a pipe.
/// Keep empty interior cells, which Lezer leaves out of its syntax tree.
fn cells(source: &str, range: Range<usize>) -> Vec<Range<usize>> {
    let line = source[range.clone()].trim_end_matches([' ', '\t', '\r']);
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    let mut first = true;
    let mut push = |start, end| {
        let field: &str = &line[start..end];
        let trimmed = field.trim_start_matches([' ', '\t']);
        let at = range.start + start + (field.len() - trimmed.len()).min(1);
        if trimmed.is_empty() {
            cells.push(at..at);
        } else {
            let start = range.start + end - trimmed.len();
            cells.push(start..start + trimmed.trim_end_matches([' ', '\t']).len());
        }
    };
    for (at, byte) in line.bytes().enumerate() {
        if byte == b'|' && !escaped {
            if !first || !line[..at].trim().is_empty() {
                push(start, at);
            }
            start = at + 1;
            first = false;
        }
        escaped = byte == b'\\' && !escaped;
    }
    if start < line.len() {
        push(start, line.len());
    }
    cells
}
