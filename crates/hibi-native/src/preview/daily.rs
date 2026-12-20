//! A daily note's lists of changed notes, drawn quietly: a small label stands for each marker
//! line, and an empty list doesn't show. A list the caret or selection is in shows as written.

use hibi_workspace::daily::{Block, blocks};
use rune::Span;

use super::{Ctx, EM};
use crate::color;

impl Ctx<'_> {
    /// Runs after the block gaps, which it takes out from under the marker lines.
    pub fn daily_log(&mut self) {
        if !self.src.contains("%% LIST ") {
            return;
        }
        for block in blocks(self.src) {
            self.daily_list(&block);
        }
    }

    fn daily_list(&mut self, block: &Block) {
        let Some(close) = block.close.clone() else {
            return;
        };
        let open = block.open.clone();
        // Markdown reads a marker after an entry as more of that entry, hung and spaced like
        // one. Undone whether or not the source shows, so nothing moves when it does.
        let lines = [self.line_number(open.start), self.line_number(close.start)];
        self.out.indents.retain(|(line, _)| !lines.contains(line));
        self.out
            .gaps
            .retain(|gap| !(open.start..=open.end).contains(&gap.at));
        if self.touched(&(open.start..close.end)) {
            self.marker(open, EM);
            self.marker(close, EM);
        } else if block.is_empty(self.src) {
            // Its lines go with the line break before them, unless that is already gone.
            let before = open
                .start
                .checked_sub(1)
                .filter(|&at| !self.out.concealed.iter().any(|range| range.contains(&at)));
            match before {
                Some(at) => self.conceal(at..close.end),
                None => self.conceal(open.start..(close.end + 1).min(self.src.len())),
            }
        } else {
            self.replace(open.clone(), block.kind.title());
            self.style(
                Span::new(open.start, open.end)
                    .weight(500.0)
                    .size(EM * 0.8)
                    .color(color(self.theme.muted)),
            );
            self.conceal(close);
        }
    }
}
