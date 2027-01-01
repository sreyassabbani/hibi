//! Live preview: Lezer Markdown nodes become Rune text-input decorations.
//!
//! Syntax is concealed outside the line or lines that hold the selection, as in Electron Hibi.
//! The text model never changes, so both views share one buffer and one undo history. Sizes,
//! weights, colors and margins follow `src/renderer/src/live-preview.css` and the margin rules
//! in `live-preview.ts`; `docs/features.md` lists what a text input cannot express.

mod blocks;
pub(crate) use blocks::CODE_PADDING;
pub mod code;
mod daily;
mod images;
mod inline;
#[cfg(test)]
mod runtime_tests;
mod source;
mod splice;
mod tables;
pub mod task;
#[cfg(test)]
mod tests;
pub mod typeset;
mod window;
#[cfg(test)]
mod window_tests;

use crate::blocks::{BlockTree as Tree, Children};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use hibi_lezer_md::Span as Node;
use hibi_theme::Colors;
use rune::{
    Color, El, LineFill, LineLayout, LineWidgetHeight, PointerButton, PointerEvent, Span,
    SpanStyle, Tx, col, el,
};

use crate::color;
use crate::session::State;
pub use images::{ImageView, Images, picture};
pub use window::{Viewport, Viewports, Window, long, track};

/// The editor's font size, which every `em` below is relative to.
pub const EM: f32 = hibi_theme::type_scale::EDITOR;
/// The editor's line height as a multiple of the font size (`line-height: 1.75`).
pub const LEADING: f32 = 1.75;
/// The height of a line of body text.
const LINE: f32 = EM * LEADING;
/// Chromium's `Mark` and `MarkText` colors, which Electron uses for `==highlights==`.
fn mark_bg() -> Color {
    Color::srgba_u8(255, 255, 0, 255)
}
fn mark_ink() -> Color {
    Color::srgba_u8(0, 0, 0, 255)
}

/// What a click on part of the preview does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Flip the `[ ]` or `[x]` marker that starts at this byte.
    Toggle(usize),
    /// Open a URL in the browser (with ⌘).
    Url(String),
    /// Open a note by wikilink target (with ⌘).
    Wiki(String),
    /// Open a day's note (with ⌘), where daily notes are on.
    Day(hibi_workspace::daily::Date),
}

/// A pressable byte range and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub range: Range<usize>,
    pub action: Action,
}

/// Vertical space below the line that holds byte `at`, with an optional 1px rule `rule` points
/// below its top. A negative `rule` is over the line itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub at: usize,
    pub height: f32,
    pub rule: Option<f32>,
}

pub struct Preview {
    pub concealed: Vec<Range<usize>>,
    pub replacements: Vec<(Range<usize>, String)>,
    pub styles: Vec<Span>,
    /// Letter spacing, by range.
    pub spacing: Vec<(Range<usize>, f32)>,
    pub strikes: Vec<(usize, usize, Option<Color>)>,
    pub fills: Vec<LineFill>,
    pub gaps: Vec<Gap>,
    /// Where each source line of a list starts, and where it wraps to, by line number.
    pub indents: Vec<(usize, LineLayout)>,
    pub hits: Vec<Hit>,
    widgets: Vec<Widget>,
    window: Window,
    /// How many of the note's top-level blocks are drawn in full, and how many there are.
    pub blocks: (usize, usize),
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            concealed: Vec::new(),
            replacements: Vec::new(),
            styles: Vec::new(),
            spacing: Vec::new(),
            strikes: Vec::new(),
            fills: Vec::new(),
            gaps: Vec::new(),
            indents: Vec::new(),
            hits: Vec::new(),
            widgets: Vec::new(),
            window: Window::everything(),
            blocks: (0, 0),
        }
    }
}

/// An element in a space of its own below the line that holds byte `at`.
struct Widget {
    at: usize,
    child: El,
    /// Names what it draws, so the height it was laid out at can stand in for it.
    drawn: u64,
    /// It covers concealed lines, pulled up over the empty one they leave.
    over: bool,
}

impl Widget {
    fn below(at: usize, child: El, drawn: impl Hash) -> Self {
        Self {
            at,
            child,
            drawn: Self::name(false, drawn),
            over: false,
        }
    }

    /// Stands in for whole concealed lines. They leave one empty line behind, which the arrow
    /// keys need to bring the source back, so the widget is pulled up to cover it.
    fn over(at: usize, child: El, drawn: impl Hash) -> Self {
        Self {
            at,
            child: col().w_full().child(child.mt(-LINE)),
            drawn: Self::name(true, drawn),
            over: true,
        }
    }

    fn name(over: bool, drawn: impl Hash) -> u64 {
        let mut hasher = DefaultHasher::new();
        (over, drawn).hash(&mut hasher);
        hasher.finish()
    }
}

/// What a preview is rendering: an open note tab, or a read-only excerpt of a file.
#[derive(Clone, Copy)]
pub(crate) enum Target<'a> {
    Note(usize),
    ReadOnly { file: Option<&'a std::path::Path> },
}

impl<'a> Target<'a> {
    pub(crate) fn note(self) -> Option<usize> {
        match self {
            Self::Note(index) => Some(index),
            Self::ReadOnly { .. } => None,
        }
    }

    pub(crate) fn file<'s>(self, s: &'s State) -> Option<&'s std::path::Path>
    where
        'a: 's,
    {
        match self {
            Self::Note(index) => match &s.notes[index].origin {
                crate::session::Origin::File(path) => Some(path.as_path()),
                _ => None,
            },
            Self::ReadOnly { file } => file,
        }
    }
}

/// What building the preview reads and writes.
pub(crate) struct Ctx<'a> {
    pub src: &'a str,
    pub nodes: &'a [Node],
    pub parent: &'a [Option<usize>],
    pub kids: &'a Children,
    pub sel: Range<usize>,
    pub theme: &'a Colors,
    pub out: Preview,
    /// Whether quote marks show around the caret. Vim and Helix edit them as text.
    pub marks_shown: bool,
    /// A line to keep highlighted even when an inline-math widget draws over it.
    pub chosen_line: Option<Range<usize>>,
    /// Where each line starts, filled when a list first needs line numbers.
    starts: Vec<usize>,
    /// The ordered lists numbered so far: where each starts, and its items.
    lists: HashMap<usize, (usize, Vec<usize>)>,
}

impl<'a> Ctx<'a> {
    fn new(
        src: &'a str,
        nodes: &'a [Node],
        tree: &'a Tree,
        sel: Range<usize>,
        theme: &'a Colors,
    ) -> Self {
        Self {
            src,
            nodes,
            parent: &tree.parent,
            kids: &tree.children,
            sel,
            theme,
            out: Preview::default(),
            marks_shown: false,
            chosen_line: None,
            starts: Vec::new(),
            lists: HashMap::new(),
        }
    }

    pub fn kind(&self, i: usize) -> &str {
        self.nodes[i].kind
    }

    pub fn range(&self, i: usize) -> Range<usize> {
        self.nodes[i].from..self.nodes[i].to
    }

    pub fn text(&self, i: usize) -> &'a str {
        &self.src[self.range(i)]
    }

    pub fn child(&self, i: usize, kind: &str) -> Option<usize> {
        self.kids[i].iter().copied().find(|&k| self.kind(k) == kind)
    }

    pub fn ancestor(&self, mut i: usize, f: impl Fn(&str) -> bool) -> Option<usize> {
        while let Some(p) = self.parent[i] {
            if f(self.kind(p)) {
                return Some(p);
            }
            i = p;
        }
        None
    }

    /// Whether the selection's lines touch `range`, so its syntax stays visible.
    pub fn touched(&self, range: &Range<usize>) -> bool {
        self.sel.start < range.end && self.sel.end >= range.start
    }

    /// The font size of the text around node `i`.
    pub fn size(&self, i: usize) -> f32 {
        let heading = self.ancestor(i, |k| heading_level(k).is_some()).or(Some(i));
        heading
            .and_then(|h| heading_level(self.kind(h)))
            .map_or(EM, heading_size)
    }

    pub fn conceal(&mut self, range: Range<usize>) {
        if range.start < range.end {
            self.out.concealed.push(range);
        }
    }

    pub fn replace(&mut self, range: Range<usize>, text: impl Into<String>) {
        if range.start < range.end {
            self.out.replacements.push((range, text.into()));
        }
    }

    /// Adds only the space of a [`Widget::over`] whose height is known, where that is all
    /// `spaced` would use of it, and says whether it did.
    pub(crate) fn space_over(&mut self, at: usize, drawn: impl Hash) -> bool {
        let drawn = Widget::name(true, drawn);
        let spaces = self.out.window.spaces(at, drawn);
        if spaces {
            let child = el();
            self.out.widgets.push(Widget {
                at,
                child,
                drawn,
                over: true,
            });
        }
        spaces
    }

    pub fn style(&mut self, span: Span) {
        self.out.styles.push(span);
    }

    /// `.hibi-lp-marker`: syntax under the selection is muted, regular and 0.8em.
    pub fn marker(&mut self, range: Range<usize>, size: f32) {
        if range.start < range.end {
            let span = Span::new(range.start, range.end)
                .weight(400.0)
                .size(size * 0.8)
                .color(color(self.theme.muted));
            self.out.styles.push(span);
        }
    }

    /// Hide `range` off the active lines; show it as a muted marker on them.
    pub fn syntax(&mut self, range: Range<usize>, size: f32, revealed: bool) {
        if revealed {
            self.marker(range, size);
        } else {
            self.conceal(range);
        }
    }

    /// The range extended over the spaces or tabs that follow it on its line.
    pub fn with_space(&self, range: Range<usize>) -> Range<usize> {
        let spaces = self.src.as_bytes()[range.end..]
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        range.start..range.end + spaces
    }

    pub fn line_start(&self, at: usize) -> usize {
        self.src[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    pub fn line_end(&self, at: usize) -> usize {
        self.src[at..].find('\n').map_or(self.src.len(), |i| at + i)
    }
}

pub fn heading_level(kind: &str) -> Option<usize> {
    let level = kind
        .strip_prefix("ATXHeading")
        .or_else(|| kind.strip_prefix("SetextHeading"))?;
    level.parse().ok().filter(|n| (1..=6).contains(n))
}

/// `.hibi-lp-h1` to `.hibi-lp-h6`.
pub fn heading_size(level: usize) -> f32 {
    [30.0, 24.0, 20.0, 17.0, 17.0, 17.0][level - 1]
}

impl Preview {
    pub fn new(source: &str, nodes: &[Node], selection: Range<usize>, theme: &Colors) -> Self {
        let tree = Tree::new(nodes);
        let mut cx = Ctx::new(source, nodes, &tree, selection, theme);
        for i in 0..nodes.len() {
            cx.node(i);
        }
        for (range, day) in crate::daily::mentions(source, nodes) {
            let action = Action::Day(day);
            cx.out.hits.push(Hit { range, action });
        }
        cx.gaps();
        cx.out
    }

    /// The preview of a part of a note, rendered with the same widgets as a regular tab
    /// (tables, images, LaTeX/Typst math and Typst blocks), read-only and with all syntax hidden.
    pub fn excerpt(
        s: &State,
        source: &str,
        nodes: &[Node],
        file: Option<&std::path::Path>,
        chosen: Range<usize>,
        images: &mut ImageView<'_>,
        theme: &Colors,
    ) -> Self {
        let tree = Tree::new(nodes);
        let mut cx = Ctx::new(source, nodes, &tree, usize::MAX..usize::MAX, theme);
        cx.chosen_line = Some(chosen);
        let typst_math = file
            .and_then(|path| s.workspace_for_file(path))
            .or_else(|| s.workspace.as_ref().map(|ws| ws.root.as_path()))
            .and_then(|root| s.ui.prefs.canonical_workspace_prefs(root))
            .is_some_and(|prefs| prefs.typst_display_math);
        cx.render_all(s, Target::ReadOnly { file }, false, typst_math, images);
        cx.out
    }

    /// Submits math and Typst jobs for an excerpt without building widgets, so a neighbor
    /// excerpt's formulas are ready before the user selects it.
    pub fn warm_excerpt(
        s: &State,
        source: &str,
        nodes: &[Node],
        file: Option<&std::path::Path>,
        theme: &Colors,
    ) {
        let tree = Tree::new(nodes);
        let cx = Ctx::new(source, nodes, &tree, usize::MAX..usize::MAX, theme);
        let typst_math = file
            .and_then(|path| s.workspace_for_file(path))
            .or_else(|| s.workspace.as_ref().map(|ws| ws.root.as_path()))
            .and_then(|root| s.ui.prefs.canonical_workspace_prefs(root))
            .is_some_and(|prefs| prefs.typst_display_math);
        cx.warm_typeset(s, file, typst_math);
    }

    /// The preview of an open note, with its tables and local images drawn as widgets. They
    /// decorate the same input, which keeps owning the selection, edits and undo history.
    /// `caret` is whether the syntax around the caret shows.
    #[cfg(test)]
    pub fn document(
        s: &State,
        index: usize,
        caret: bool,
        images: &mut ImageView<'_>,
        theme: &Colors,
    ) -> Self {
        Self::within(s, index, caret, Window::everything(), images, theme)
    }

    /// [`Self::document`], drawing only what is in `window` in full.
    pub fn within(
        s: &State,
        index: usize,
        caret: bool,
        window: Window,
        images: &mut ImageView<'_>,
        theme: &Colors,
    ) -> Self {
        let note = &s.notes[index];
        let active = if caret && s.ui.prefs.editor.markers {
            note.frozen_reveal
                .clone()
                .unwrap_or_else(|| note.active_lines())
        } else {
            usize::MAX..usize::MAX
        };
        let tree = note.tree_index();
        let mut cx = Ctx::new(&note.edit.text, note.nodes(), tree, active, theme);
        cx.out.window = window;
        cx.marks_shown = s.editing_keys() != crate::prefs::Keybindings::Standard;
        let typst_math = s.typst_display_math(index);
        cx.render_all(s, Target::Note(index), caret, typst_math, images);
        cx.out.drop_paint_outside_window();
        cx.out
    }

    /// Colors, underlines, strikes and backgrounds move no text, so only the window needs
    /// them. Sizes, weights and faces stay everywhere: they decide where lines wrap.
    fn drop_paint_outside_window(&mut self) {
        if self.window.is_everything() {
            return;
        }
        let window = &self.window;
        self.styles.retain(|span| {
            span.size.is_some()
                || span.weight.is_some()
                || span.mono
                || span.italic
                || window.touches(span.start as usize..span.end as usize)
        });
        self.strikes
            .retain(|&(start, end, _)| window.touches(start..end));
        self.fills
            .retain(|fill| window.touches(fill.start as usize..fill.end as usize));
    }

    /// Draws `child` in a space of its own below the line that holds byte `at`.
    pub fn below(&mut self, at: usize, child: El, name: impl Hash) {
        self.widgets.push(Widget::below(at, child, name));
        // Widgets are added top to bottom.
        self.widgets.sort_by_key(|widget| widget.at);
    }

    /// Offers every widget's edge to `edge`, with the source the widget stands for, and draws what
    /// it gives back over the widget's left side, moving nothing. Returns those sources.
    pub fn edge_widgets(
        &mut self,
        mut edge: impl FnMut(&Range<usize>) -> Option<(El, f32)>,
    ) -> Vec<Range<usize>> {
        let mut covered = Vec::new();
        for widget in &mut self.widgets {
            // A widget drawn for source that stays in view stands for none of it.
            let from = self.concealed.iter().filter(|c| c.end == widget.at);
            let Some(from) = from.map(|c| c.start).min() else {
                continue;
            };
            let range = from..widget.at;
            if let Some((bar, opacity)) = edge(&range) {
                let top = if widget.over { -LINE } else { 0.0 };
                let child = std::mem::replace(&mut widget.child, el());
                let child = col().w_full().opacity(opacity).child(child);
                widget.child = col().w_full().child(child).child(bar.pin(
                    Some(-10.0),
                    Some(top),
                    None,
                    Some(0.0),
                ));
            }
            covered.push(range);
        }
        covered
    }

    /// Puts the preview on the editor.
    pub fn decorate(self, editor: El, theme: &Colors) -> El {
        self.decorate_in(editor, theme, None)
    }

    /// Puts the preview on the editor of pane `pane`, whose `view` keeps what it has measured.
    pub fn decorate_in(
        mut self,
        mut editor: El,
        theme: &Colors,
        view: Option<(usize, &RefCell<Viewport>)>,
    ) -> El {
        let mut layouts = Vec::new();
        for (line, layout) in std::mem::take(&mut self.indents) {
            if layouts.len() <= line {
                layouts.resize(line + 1, LineLayout::default());
            }
            layouts[line] = layout;
        }
        // Add widgets together before the remaining decorations, rebuilding the map once.
        editor = match view {
            Some((pane, view)) if !self.window.is_everything() => {
                self.spaced(editor, theme, pane, view)
            }
            _ => {
                let widgets = std::mem::take(&mut self.widgets)
                    .into_iter()
                    .map(|widget| (widget.at, LineWidgetHeight::Auto, widget.child));
                let gaps = std::mem::take(&mut self.gaps).into_iter().map(|gap| {
                    (
                        gap.at,
                        LineWidgetHeight::Fixed(gap.height),
                        gap_widget(&gap, theme),
                    )
                });
                editor.line_widgets(widgets.chain(gaps))
            }
        };
        // Every one of these calls makes Rune map everything the field already holds again, so the
        // long lists go on last.
        editor
            .line_layouts(layouts)
            .line_fills(self.fills)
            .strikes(self.strikes)
            .span_styles(self.spacing.into_iter().map(|(range, points)| {
                SpanStyle::new(range.start, range.end).letter_spacing(points)
            }))
            .conceal(self.concealed)
            .replace_ranges(self.replacements)
            .spans(self.styles)
    }

    /// Adds the widgets and gaps in the window, and a spacer for each run of those outside it
    /// whose heights are known. A widget that has never been laid out is added once to measure.
    fn spaced(&mut self, editor: El, theme: &Colors, pane: usize, view: &RefCell<Viewport>) -> El {
        /// Limits on one spacer, which bound how far a line outside the window can be from its
        /// true place.
        const ITEMS: usize = 96;
        const HEIGHT: f32 = 1600.0;
        enum Piece {
            Widget(Widget),
            Gap(Gap),
        }
        let mut pieces: Vec<(usize, Piece)> = std::mem::take(&mut self.widgets)
            .into_iter()
            .map(|widget| (widget.at, Piece::Widget(widget)))
            .chain(
                std::mem::take(&mut self.gaps)
                    .into_iter()
                    .map(|gap| (gap.at, Piece::Gap(gap))),
            )
            .collect();
        // A stable sort keeps a line's widgets above its gap.
        pieces.sort_by_key(|(at, _)| *at);
        let mut spacers: Vec<Vec<(usize, f32)>> = Vec::new();
        let mut run: Vec<(usize, f32)> = Vec::new();
        let mut total = 0.0;
        let mut widgets = Vec::new();
        let mut close = |widgets: &mut Vec<_>, run: &mut Vec<(usize, f32)>, total: &mut f32| {
            let height = std::mem::take(total);
            if run.is_empty() {
                return;
            }
            let at = run[0].0;
            spacers.push(std::mem::take(run));
            widgets.push((at, LineWidgetHeight::Fixed(height), el()));
        };
        for (at, piece) in pieces {
            let height = match &piece {
                _ if self.window.holds(at) => None,
                Piece::Gap(gap) => Some(gap.height),
                Piece::Widget(widget) => view.borrow().height(widget.drawn),
            };
            if let Some(height) = height {
                if run.len() >= ITEMS || total + height > HEIGHT {
                    close(&mut widgets, &mut run, &mut total);
                }
                run.push((at, height));
                total += height;
                continue;
            }
            close(&mut widgets, &mut run, &mut total);
            let widget = match piece {
                Piece::Gap(gap) => (
                    gap.at,
                    LineWidgetHeight::Fixed(gap.height),
                    gap_widget(&gap, theme),
                ),
                Piece::Widget(Widget { child, drawn, .. }) => {
                    let known = view.borrow().fixed(drawn).filter(|_| self.window.typed());
                    let child =
                        child.on_layout_tx(move |s: &mut State, [_, _, _, h], tx: &mut Tx| {
                            let now = tx.clock();
                            s.viewports.pane(pane).borrow_mut().measured(drawn, h, now);
                            // A height that turns out wrong draws again.
                            if known.is_none_or(|known| (known - h).abs() <= 0.5) {
                                tx.live_only();
                            }
                        });
                    match known {
                        // The column keeps the widget's own height to measure.
                        Some(height) => (
                            at,
                            LineWidgetHeight::Fixed(height),
                            col().w_full().child(child),
                        ),
                        None => (at, LineWidgetHeight::Auto, child),
                    }
                }
            };
            widgets.push(widget);
        }
        close(&mut widgets, &mut run, &mut total);
        view.borrow_mut().set_spacers(spacers);
        editor.line_widgets(widgets)
    }
}

fn reveal_source(s: &mut State, index: usize, at: usize, tx: &mut Tx) {
    if s.active_note() == Some(index) {
        s.notes[index].frozen_reveal = None;
        s.notes[index].edit.set_caret(at);
        tx.focus(s.editor(), false);
    }
}

impl Ctx<'_> {
    fn render_all(
        &mut self,
        s: &State,
        target: Target<'_>,
        caret: bool,
        typst_math: bool,
        images: &mut ImageView<'_>,
    ) {
        let mut drawn_to = 0;
        for i in 0..self.nodes.len() {
            // Nodes inside a widget are already part of it.
            if self.nodes[i].from < drawn_to {
                continue;
            }
            let drawn = match self.kind(i) {
                "Frontmatter" => {
                    if let Some(index) = target.note() {
                        self.frontmatter_widget(s, index, caret, i);
                        true
                    } else {
                        false
                    }
                }
                "Table" => self.table(i, target.note()),
                "Image" => self.image(i, s, target, images),
                "BlockMath" => {
                    if target.note().is_some()
                        && !typst_math
                        && crate::settings::offer::reads_as_typst(self.text(i))
                    {
                        s.ui.offer.seen.set(true);
                    }
                    let drawn = self.block_math(i, s, target, typst_math);
                    if !drawn {
                        self.block_math_source(i, if typst_math { "typst" } else { "latex" });
                    }
                    drawn
                }
                "FencedCode" => self.typst_block(i, s, target),
                _ => false,
            };
            if drawn {
                drawn_to = self.range(i).end;
            } else {
                self.node(i);
            }
        }
        self.inline_math(s, target);
        if crate::daily::enabled(s) {
            self.days();
        }
        self.gaps();
        self.daily_log();
    }

    /// Draws each `@2026.12.20` as a link.
    fn days(&mut self) {
        for (range, _) in crate::daily::mentions(self.src, self.nodes) {
            let revealed = self.touched(&range);
            self.link_text(range.start + 1..range.end);
            self.syntax(range.start..range.start + 1, EM, revealed);
        }
    }

    /// The YAML is editable as soon as the caret or selection enters it.
    fn frontmatter_widget(&mut self, s: &State, index: usize, caret: bool, node: usize) {
        use crate::{UI, icons};
        use hibi_theme::metrics;
        use rune::{icon, row, text};

        let range = self.range(node);
        let note = &s.notes[index];
        if caret && note.edit.focused && note.edit.anchor.min(note.edit.focus) <= range.end {
            return;
        }
        let props = row()
            .key("frontmatter-properties")
            .role("button")
            .label("Edit properties")
            .help("Edit properties")
            .focusable(true)
            .center_y()
            .h(32.0)
            .gap(metrics::SPACE_2)
            .px(metrics::SPACE_2)
            .radius(metrics::RADIUS_CONTROL)
            .hover(color(self.theme.hover))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                crate::frontmatter_panel::open(s, index, tx)
            })
            .child(
                icon(&icons::SLIDERS, metrics::ICON_SIZE)
                    .color(color(self.theme.muted))
                    .a11y_hidden(),
            )
            .child(text("Properties").font(UI).color(color(self.theme.muted)));
        self.out
            .widgets
            .push(Widget::over(range.end, props, "properties"));
        self.conceal(range);
    }

    fn node(&mut self, i: usize) {
        match self.kind(i) {
            kind if heading_level(kind).is_some() => self.heading(i),
            "HeaderMark" => self.header_mark(i),
            "Emphasis" | "StrongEmphasis" | "Strikethrough" | "Highlight" => self.emphasis(i),
            "InlineCode" => self.inline_code(i),
            "Link" => self.link(i),
            "Autolink" => self.autolink(i),
            "URL" => self.bare_url(i),
            "WikiLink" => self.wiki_link(i),
            "Escape" => self.escape(i),
            "ListMark" => self.list_mark(i),
            "TaskMarker" => self.task(i),
            "Blockquote" => self.blockquote(i),
            "FencedCode" | "CodeBlock" => self.code_block(i),
            "HorizontalRule" => self.rule(i),
            "Hashtag" => {
                let node = &self.nodes[i];
                self.style(Span::new(node.from, node.to).color(color(self.theme.accent)));
            }

            _ => {}
        }
    }
}

/// The element that fills a gap: nothing, or the 1px rule of a `---`.
pub fn gap_widget(gap: &Gap, theme: &Colors) -> El {
    match gap.rule {
        Some(top) => col()
            .w_full()
            .child(el().w_full().h(1.0).mt(top).fill(color(theme.border))),
        None => el(),
    }
}

/// A press on the editor, seen without taking it from the text field. A checkbox flips with a
/// plain click; links and wikilinks open with ⌘, so a plain click still places the caret in them.
pub fn press(
    editor: &'static str,
    index: usize,
    button: PointerButton,
    point: PointerEvent,
    tx: &mut Tx,
) {
    let inside = (0.0..=point.w).contains(&point.x) && (0.0..=point.h).contains(&point.y);
    if button != PointerButton::Primary || !inside {
        return;
    }
    let command = tx.mods().cmd;
    let tag_click = tx.mods().shift && !command;
    let click = command.then(|| tx.mods().shift);
    tx.text_offset_at(
        editor,
        point.window_x,
        point.window_y,
        move |s: &mut State, offset, tx| {
            if let Some(offset) = offset {
                if tag_click && let Some(tag) = tag_at(&s.notes[index], offset) {
                    crate::sidebar::show_tag(s, &tag, tx);
                } else {
                    s.motion.click = click;
                    activate(s, index, offset, command, tx);
                    s.motion.click = None;
                }
            }
        },
    );
}

fn tag_at(note: &crate::session::Note, offset: usize) -> Option<String> {
    note.nodes()
        .iter()
        .find(|node| node.kind == "Hashtag" && node.from <= offset && offset <= node.to)
        .map(|node| note.edit.text[node.from..node.to].to_owned())
}

/// What a click at byte `offset` of note `index` does, run with ⌘ held or not.
pub fn activate(s: &mut State, index: usize, offset: usize, command: bool, tx: &mut Tx) {
    let days = crate::daily::enabled(s);
    let Some(hit) = hits(s, index)
        .iter()
        .filter(|hit| days || !matches!(hit.action, Action::Day(_)))
        .find(|hit| hit.range.start <= offset && offset <= hit.range.end)
        .cloned()
    else {
        return;
    };
    match hit.action {
        Action::Toggle(at) if !command => toggle(s, index, at, tx),
        Action::Url(url) if command => {
            if !s.open_local_link(&url, tx)
                && let Err(err) = tx.open_url(&url)
            {
                s.error = Some(format!("Couldn\u{2019}t open {url}. {err}"));
            }
        }
        Action::Wiki(target) if command => s.open_link(&target, tx),
        Action::Day(day) if command => crate::daily::open_day(s, day, tx),
        _ => {}
    }
}

/// What a click can do in note `index`, found once for each parse.
fn hits(s: &State, index: usize) -> &[Hit] {
    let note = &s.notes[index];
    // Hit targets don't depend on color, so either appearance's scheme works.
    let theme = &s.ui.scheme(true).colors;
    note.hits
        .get_or_init(|| Preview::new(&note.edit.text, note.nodes(), 0..0, theme).hits)
}

/// Opens the link or wikilink that holds the caret. Returns whether there was one.
pub fn follow(s: &mut State, index: usize, tx: &mut Tx) -> bool {
    let note = &s.notes[index];
    if note.edit.anchor != note.edit.focus {
        return false;
    }
    let at = note.edit.focus;
    let days = crate::daily::enabled(s);
    let linked = hits(s, index).iter().any(|hit| {
        hit.range.start <= at
            && at <= hit.range.end
            && match hit.action {
                Action::Toggle(_) => false,
                Action::Day(_) => days,
                Action::Url(_) | Action::Wiki(_) => true,
            }
    });
    if linked {
        activate(s, index, at, true, tx);
        return true;
    }
    // A pointer only hits the visible alias. The keyboard can also be in its
    // revealed target, including in Source view.
    if let Some(target) = note
        .nodes()
        .iter()
        .find(|n| n.kind == "WikiTarget" && n.from <= at && at <= n.to)
    {
        let name = note.edit.text[target.from..target.to].to_owned();
        s.open_link(&name, tx);
        return true;
    }
    false
}

/// Flip the `[ ]` or `[x]` that starts at `at` as one edit, apart from the typing around it.
fn toggle(s: &mut State, index: usize, at: usize, tx: &mut Tx) {
    let note = &mut s.notes[index];
    let text = &note.edit.text;
    let Some(marker @ (" " | "x" | "X")) = text.get(at + 1..at + 2) else {
        return;
    };
    if text.get(at..at + 1) != Some("[") || text.get(at + 2..at + 3) != Some("]") {
        return;
    }
    let mut next = text.clone();
    next.replace_range(at + 1..at + 2, if marker == " " { "x" } else { " " });
    // A recorded replacement is its own undo step, which `amend_text` would fold into the
    // step before it. It moves the caret to the end, so put the selection back.
    let (anchor, focus) = (note.edit.anchor, note.edit.focus);
    note.edit.replace_text_recorded(next);
    note.edit.set_selection(anchor, focus);
    s.edited(index, tx);
    tx.focus(s.editor(), false);
}

/// A note that uses every construct the preview renders, for the `preview` scenes.
pub const SHOWCASE: &str = r#"# Live preview

A paragraph with **strong**, *emphasis*, ~~strikethrough~~, ==highlight== and `inline code`. Read the [Hibi guide](https://docs.hibi.garden/) or open [[Reading list]] and [[Reading list|your reading]].

## Lists

- A bullet
  - A nested bullet
    - And one deeper
- Another bullet

1. First step
1. Second step
1. Third step

- [ ] An open task
- [x] A finished task

### Code

```rust
fn main() {
    // Say hello
    let name = "Hibi";
    println!("Hello, {name}! {}", 42);
}
```

#### Quotes and rules

> Writing is a way of paying attention.

> [!tip] Remember
> Callouts take their color from the type.

---

##### Fifth level
###### Sixth level

The caret rests on this line, so every marker above stays hidden.
"#;

/// Load [`SHOWCASE`] as the first sample note with the caret just after `needle`, or on the last
/// line when `needle` is empty.
pub fn showcase_at(s: &mut State, needle: &str) {
    s.samples();
    let note = &mut s.notes[0];
    note.edit = rune::TextEdit::new(SHOWCASE).into();
    let at = if needle.is_empty() {
        SHOWCASE.len() - 1
    } else {
        SHOWCASE.find(needle).expect("caret target") + needle.len()
    };
    note.edit.set_caret(at);
    note.reparse(&s.parser);
}

/// A table and a local image, for the `preview-media` scene.
pub fn media(s: &mut State) {
    s.workspace_scene(false);
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        return;
    };
    let image = r##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="120"><rect width="320" height="120" rx="8" fill="#8caaee"/></svg>"##;
    let text = "# Seeds\n\n| Plant | Sow | Days |\n| :--- | :---: | ---: |\n| **Basil** | April | 60 |\n| Chives | March | `80` |\n\n![A blue bed](bed.svg)\n\nThe caret rests here.\n";
    let _ = std::fs::write(root.join("bed.svg"), image);
    let _ = std::fs::write(root.join("Seeds.md"), text);
    if s.open_file(&root.join("Seeds.md")).is_ok()
        && let Some(i) = s.active_note()
    {
        s.notes[i].edit.set_caret(text.len());
    }
}

/// LaTeX and Typst inside a Markdown note, for the `preview-math` scene.
pub fn math(s: &mut State) {
    s.samples();
    let source = r"# Waves

Euler gave us $e^{i\pi} + 1 = 0$, and a *plane wave* is $\psi(x,t) = A e^{i(kx - \omega t)}$ for $k \in \mathbb{R}$.

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$

- The mean is $\bar x = \frac{1}{n}\sum_{i=1}^n x_i$
- A matrix $\begin{pmatrix} a & b \\ c & d \end{pmatrix}$ in a list

```typst
#set text(size: 12pt)
$ sum_(k=1)^n k = (n(n+1))/2 $
```

The caret rests here.
";
    let note = &mut s.notes[0];
    note.edit = rune::TextEdit::new(source).into();
    note.edit.set_caret(source.len());
    note.reparse(&s.parser);
}

pub fn typst_scene(s: &mut State) {
    s.workspace_scene(false);
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        return;
    };
    let source = "= A quieter desk\n\nKeep ideas *close* to where you find them.\n\n$ integral_0^1 x dif x = 1/2 $\n\n#table(columns: 2, [Plant], [Sow], [Basil], [April])\n";
    let _ = std::fs::write(root.join("Desk.typ"), source);
    let _ = s.open_file(&root.join("Desk.typ"));
}

/// A Typst document with no compiler to set it.
pub fn typst_setup_scene(s: &mut State) {
    typst_scene(s);
    s.ui.prefs.typst = Some("/nowhere/typst".into());
}

pub fn showcase(s: &mut State) {
    showcase_at(s, "");
}
