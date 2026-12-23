//! Task checkboxes: two glyphs of our own font stand for `[ ]` and `[x]`, hanging in the list's
//! gutter. `tools/marks-font.py` draws them.
//!
//! The editor's family list names our font after the UI face, so the two glyphs need no style of
//! their own. Rune reads every span style for every paragraph, so one per task made a keystroke
//! cost paragraphs × tasks.

use rune::{Family, Span, TextStyle};

use super::{Action, Ctx, EM, Hit};
use crate::color;

pub const FONT: &[u8] = include_bytes!("../../../../assets/fonts/HibiMarks.ttf");
/// The editor's family: the UI face, then ours for the boxes it lacks.
pub const EDITOR_FAMILY: Family = Family::Named("Geist, Hibi Marks");
pub const OPEN: &str = "\u{e000}";
pub const DONE: &str = "\u{e001}";

/// The width the box and the space after it take before the item's text.
pub fn width() -> f32 {
    let style = TextStyle::new(EM, 400.0).family(crate::SANS);
    1.2 * EM + rune::text::measure(" ", &[], style, None).0
}

impl Ctx<'_> {
    /// The task that starts list item `item`, if one does. A marker after the item's first
    /// block is text, as on GitHub.
    pub fn task_of(&self, item: usize) -> Option<usize> {
        let &first = self.kids[item].get(1)?;
        (self.kind(first) == "Task").then_some(first)
    }

    /// The checkbox that stands for `[ ]` and `[x]`, and the click that flips it.
    pub fn task(&mut self, i: usize) {
        let Some(task) = self.parent[i].filter(|&p| self.kind(p) == "Task") else {
            return;
        };
        let Some(item) = self.parent[task].filter(|&p| self.kind(p) == "ListItem") else {
            return;
        };
        if self.task_of(item) != Some(task) {
            return;
        }
        let range = self.range(i);
        let done = self.text(i).contains(['x', 'X']);
        self.replace(range.clone(), if done { DONE } else { OPEN });
        let ink = if done {
            self.theme.accent
        } else {
            self.theme.muted
        };
        // The box keeps one size in headings, so it stays in the gutter.
        self.style(Span::new(range.start, range.end).size(EM).color(color(ink)));
        if done {
            let end = self.range(task).end;
            let muted = color(self.theme.muted);
            self.style(Span::new(range.end, end).color(muted));
        }
        self.out.hits.push(Hit {
            action: Action::Toggle(range.start),
            range,
        });
    }
}
