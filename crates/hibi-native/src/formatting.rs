//! Markdown editing actions shared by the toolbar, keyboard shortcuts and slash menu.

use std::ops::Range;

use hibi_theme::{Colors, metrics};
use rune::{Cx, El, PointerPress, Tx, col, row};
use rune_kit::Kit;

use crate::session::{Note, State};
use crate::{color, editing, icons, menus, ui};

#[derive(Clone, Copy)]
pub enum Format {
    Undo,
    Redo,
    Inline(&'static str, &'static str),
    Heading(u8),
    Paragraph,
    Bullets,
    Numbers,
    Tasks,
    /// A line to an open task, to a done one, and back to a line.
    CycleTask,
    Quote,
    Fence,
    Divider,
    Table,
    Break,
    Link,
    Image,
}

pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub glyph: &'static rune::Icon,
    pub format: Format,
}

macro_rules! action {
    ($id:literal, $label:literal, $glyph:ident, $format:expr) => {
        Action {
            id: $id,
            label: $label,
            glyph: &icons::$glyph,
            format: $format,
        }
    };
}

pub const ACTIONS: &[Action] = &[
    action!("undo", "Undo", UNDO, Format::Undo),
    action!("redo", "Redo", REDO, Format::Redo),
    action!("bold", "Bold", BOLD, Format::Inline("**", "StrongEmphasis")),
    action!("italic", "Italic", ITALIC, Format::Inline("*", "Emphasis")),
    action!("heading-1", "Heading 1", HEADING_1, Format::Heading(1)),
    action!("heading-2", "Heading 2", HEADING_2, Format::Heading(2)),
    action!("bullet-list", "Bullet list", LIST, Format::Bullets),
    action!(
        "numbered-list",
        "Numbered list",
        LIST_ORDERED,
        Format::Numbers
    ),
    action!("checklist", "Checklist", LIST_CHECKS, Format::Tasks),
    action!("link", "Link", LINK, Format::Link),
    action!("image", "Image", IMAGE, Format::Image),
    action!(
        "strike",
        "Strikethrough",
        STRIKE,
        Format::Inline("~~", "Strikethrough")
    ),
    action!(
        "inline-code",
        "Inline code",
        CODE,
        Format::Inline("`", "InlineCode")
    ),
    action!("paragraph", "Paragraph", PILCROW, Format::Paragraph),
    action!("heading-3", "Heading 3", HEADING_2, Format::Heading(3)),
    action!("heading-4", "Heading 4", HEADING_2, Format::Heading(4)),
    action!("heading-5", "Heading 5", HEADING_2, Format::Heading(5)),
    action!("heading-6", "Heading 6", HEADING_2, Format::Heading(6)),
    action!("quote", "Quote", QUOTE, Format::Quote),
    action!("code-block", "Code block", CODE, Format::Fence),
    action!("divider", "Divider", MINUS, Format::Divider),
    action!("hard-break", "Line break", CORNER_DOWN_LEFT, Format::Break),
    action!("table", "Table", TABLE, Format::Table),
];
const INLINE_COUNT: usize = 11;

pub fn toolbar(s: &State, cx: &Cx<State>, theme: &Colors, kit: &Kit) -> Option<El> {
    let note = &s.notes[s.active_note()?];
    if !note.is_formatted() || s.zen || !s.ui.prefs.editor.formatting_toolbar {
        return None;
    }
    let available = cx.window_size().0
        - if s.sidebar {
            crate::sidebar::resize::width(s, cx, crate::sidebar::resize::Side::Left)
        } else {
            0.0
        };
    let count = (((available - 40.0) / 28.0) as usize)
        .saturating_sub(1)
        .min(INLINE_COUNT);
    let mut buttons = row()
        .key("formatting-toolbar")
        .role("toolbar")
        .label("Formatting toolbar")
        .w_full()
        .shrink_by(0.0)
        .px(metrics::SPACE_3)
        .py(metrics::SPACE_1)
        .gap(2.0)
        .radius(metrics::RADIUS_CONTROL)
        .fill(color(theme.surface))
        .border(1.0, color(theme.border));
    for action in &ACTIONS[..count] {
        let on = action.format.active(note);
        let key = format!("format-{}", action.id);
        let button = ui::tool(&key, action.label, action.glyph, on, kit)
            .disabled(!action.format.enabled(note))
            .on_press(move |s: &mut State, tx: &mut Tx| run(s, action.format, tx));
        buttons = buttons.child(button);
    }
    let anchor = cx
        .layout("format-more")
        .map(|[x, y, _, h]| PointerPress { x, y: y + h });
    let overflow = ui::tool(
        "format-more",
        "More formatting actions",
        &icons::ELLIPSIS,
        false,
        kit,
    )
    .on_press(move |s: &mut State, tx: &mut Tx| {
        if let Some(point) = anchor.or_else(|| tx.press_point().map(|point| point.window())) {
            menus::open(s, menus::Target::Formatting(count), point);
        }
    });
    Some(
        col()
            .w_full()
            .px(metrics::SPACE_3)
            .py(metrics::SPACE_1)
            .child(buttons.child(overflow)),
    )
}

pub fn run(s: &mut State, format: Format, tx: &mut Tx) {
    if s.modal() || s.ui.open {
        return;
    }
    let Some(index) = s.active_note() else { return };
    let note = &mut s.notes[index];
    if !note.is_formatted() || !format.enabled(note) || note.edit.is_composing() {
        return;
    }
    let selection = editing::selection(&note.edit);
    if !matches!(format, Format::Undo | Format::Redo) {
        let end = selection
            .end
            .saturating_sub(usize::from(!selection.is_empty()));
        if crate::frontmatter::contains(note.nodes(), selection.start)
            || editing::in_code(note, selection.start)
            || editing::in_code(note, end)
        {
            return;
        }
    }
    match format {
        Format::Undo => note.edit.undo(),
        Format::Redo => note.edit.redo(),
        Format::Link | Format::Image => {
            menus::format_link(s, matches!(format, Format::Image), tx);
            return;
        }
        _ => {
            let Some(change) = format.change(note, selection) else {
                return;
            };
            write(note, change);
        }
    }
    finish(s, index, tx);
}

pub struct Change {
    pub range: Range<usize>,
    pub text: String,
    /// Offsets into the new text.
    pub selection: Range<usize>,
}

pub fn write(note: &mut Note, change: Change) {
    let Change {
        range,
        mut text,
        mut selection,
    } = change;
    if text.contains('\n') && note.edit.text.contains("\r\n") {
        let new_crs = |end: usize| {
            text.bytes()
                .take(end)
                .enumerate()
                .filter(|&(i, b)| b == b'\n' && (i == 0 || text.as_bytes()[i - 1] != b'\r'))
                .count()
        };
        selection =
            selection.start + new_crs(selection.start)..selection.end + new_crs(selection.end);
        let mut with_crlf = String::with_capacity(text.len() + new_crs(text.len()));
        for segment in text.split_inclusive('\n') {
            if let Some(line) = segment
                .strip_suffix('\n')
                .filter(|line| !line.ends_with('\r'))
            {
                with_crlf.push_str(line);
                with_crlf.push_str("\r\n");
            } else {
                with_crlf.push_str(segment);
            }
        }
        text = with_crlf;
    }
    let start = range.start;
    let reversed = note.edit.anchor > note.edit.focus;
    note.edit.undo_group(|edit| {
        editing::replace(edit, range, &text);
        if reversed {
            edit.set_selection(start + selection.end, start + selection.start);
        } else {
            edit.set_selection(start + selection.start, start + selection.end);
        }
    });
}

pub fn finish(s: &mut State, index: usize, tx: &mut Tx) {
    s.edited(index, tx);
    tx.focus(s.editor(), false);
}

impl Format {
    pub fn enabled(self, note: &Note) -> bool {
        let (undo, redo) = note.edit.history_len();
        match self {
            Self::Undo => undo > 0,
            Self::Redo => redo > 0,
            _ => true,
        }
    }

    fn active(self, note: &Note) -> bool {
        if !matches!(
            self,
            Self::Inline(..)
                | Self::Heading(_)
                | Self::Bullets
                | Self::Numbers
                | Self::Tasks
                | Self::Quote
        ) {
            return false;
        }
        let source = &note.edit.text;
        let selection = editing::selection(&note.edit);
        if let Self::Inline(_, kind) = self {
            return inline_node(note, &selection, kind).is_some();
        }
        let range = editing::line_at(source, selection.start);
        self.matches_prefix(line_prefix(&source[range]).1)
    }

    fn matches_prefix(self, prefix: &str) -> bool {
        match self {
            Self::Heading(level) => prefix.len() == level as usize + 1 && prefix.starts_with('#'),
            Self::Bullets => matches!(prefix, "- " | "+ " | "* "),
            Self::Numbers => {
                prefix.starts_with(|c: char| c.is_ascii_digit()) && !prefix.contains('[')
            }
            Self::Tasks => prefix.contains('['),
            Self::Quote => prefix.starts_with('>'),
            _ => false,
        }
    }

    fn marker(self, position: usize) -> String {
        match self {
            Self::Heading(level) => "#".repeat(level as usize) + " ",
            Self::Bullets => "- ".into(),
            Self::Numbers => format!("{}. ", position + 1),
            Self::Tasks => "- [ ] ".into(),
            Self::Quote => "> ".into(),
            _ => String::new(),
        }
    }

    fn change(self, note: &Note, selection: Range<usize>) -> Option<Change> {
        let source = &note.edit.text;
        let selected = &source[selection.clone()];
        match self {
            Self::Inline(delimiter, kind) => inline(note, selection, delimiter, kind),
            Self::Heading(_)
            | Self::Paragraph
            | Self::Bullets
            | Self::Numbers
            | Self::Tasks
            | Self::CycleTask
            | Self::Quote => {
                let from = editing::line_at(source, selection.start).start;
                let end_at = if selected.ends_with('\n') {
                    selection.end - 1
                } else {
                    selection.end
                };
                let end = editing::line_at(source, end_at).end;
                let to = if end > from && source.as_bytes()[end - 1] == b'\r' && end < source.len()
                {
                    end - 1
                } else {
                    end
                };
                let lines = &source[from..to];
                let many = lines.contains('\n');
                // The least advanced line decides where the whole selection goes next.
                let least = lines
                    .split('\n')
                    .filter(|line| !many || !line.trim().is_empty())
                    .map(|line| task_state(task_parts(line).1))
                    .min()
                    .unwrap_or(TaskState::None);
                let remove = lines
                    .split('\n')
                    .all(|line| self.matches_prefix(line_prefix(line).1));
                let mut text = String::new();
                let mut caret = 0;
                for (i, line) in lines.split('\n').enumerate() {
                    if i > 0 {
                        text.push('\n');
                    }
                    let cycle = matches!(self, Self::CycleTask);
                    let (indent, prefix, body) = if cycle {
                        task_parts(line)
                    } else {
                        line_prefix(line)
                    };
                    text.push_str(indent);
                    if cycle && many && line.trim().is_empty() {
                        text.push_str(prefix);
                    } else if cycle {
                        text.push_str(&next_task(prefix, least));
                    } else if !remove {
                        text.push_str(&self.marker(i));
                    }
                    if i == 0 {
                        let skipped = indent.len() + prefix.len();
                        caret = text.len() + (selection.start - from).saturating_sub(skipped);
                        caret = caret.min(text.len() + body.len());
                    }
                    text.push_str(body);
                }
                let selection = if selection.is_empty() {
                    caret..caret
                } else {
                    0..text.len()
                };
                (text != lines).then_some(Change {
                    range: from..to,
                    text,
                    selection,
                })
            }
            Self::Fence => {
                let fence = "`".repeat(fence_width(selected).max(3));
                let body = format!("{fence}\n{selected}\n{fence}");
                let start = fence.len() + 1;
                Some(insert_block(
                    source,
                    selection,
                    body,
                    start..start + selected.len(),
                ))
            }
            Self::Divider => {
                let body = "---\n".to_owned();
                Some(insert_block(source, selection, body, 4..4))
            }
            Self::Table => Some(insert_block(
                source,
                selection,
                "|  |  |\n| --- | --- |\n|  |  |\n|  |  |".into(),
                2..2,
            )),
            Self::Break => Some(Change {
                range: selection,
                text: "  \n".into(),
                selection: 3..3,
            }),
            _ => None,
        }
    }
}

fn line_prefix(line: &str) -> (&str, &str, &str) {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let tail = &line[indent..];
    let heading = tail.bytes().take_while(|&b| b == b'#').count();
    let len = if (1..=6).contains(&heading) && tail[heading..].starts_with(' ') {
        heading + 1
    } else {
        editing::prefix(line).map_or(0, |prefix| prefix.marker.len())
    };
    (&line[..indent], &tail[..len], &tail[len..])
}

/// How far along a line is as a task.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TaskState {
    None,
    Open,
    Done,
}

fn task_state(prefix: &str) -> TaskState {
    if prefix.contains("[ ]") {
        TaskState::Open
    } else if prefix.contains("[x]") || prefix.contains("[X]") {
        TaskState::Done
    } else {
        TaskState::None
    }
}

/// [`line_prefix`] with any quote marks counted as indentation, so quoted lines stay quoted.
fn task_parts(line: &str) -> (&str, &str, &str) {
    let quoted = line.len() - line.trim_start_matches([' ', '\t', '>']).len();
    let (indent, prefix, body) = line_prefix(&line[quoted..]);
    (&line[..quoted + indent.len()], prefix, body)
}

/// The marker a line starting with `prefix` gets when the least advanced line is `least`.
fn next_task(prefix: &str, least: TaskState) -> String {
    let bullet = prefix.starts_with(['-', '*', '+']);
    let number = prefix.starts_with(|c: char| c.is_ascii_digit());
    match least {
        TaskState::None if task_state(prefix) != TaskState::None => prefix.into(),
        TaskState::None if bullet || number => format!("{} [ ] ", prefix.trim_end()),
        TaskState::None => "- [ ] ".into(),
        TaskState::Open => prefix.replacen("[ ]", "[x]", 1),
        // A numbered line keeps its number.
        TaskState::Done if number => format!("{} ", prefix.split(' ').next().unwrap_or_default()),
        TaskState::Done => String::new(),
    }
}

fn inline_node<'a>(
    note: &'a Note,
    range: &Range<usize>,
    kind: &str,
) -> Option<&'a hibi_lezer_md::Span> {
    note.nodes()[..note
        .nodes()
        .partition_point(|node| node.from <= range.start)]
        .iter()
        .rev()
        .find(|node| {
            node.kind == kind
                && range.end <= node.to
                && (!range.is_empty() || (node.from < range.start && range.start < node.to))
        })
}

fn inline(note: &Note, range: Range<usize>, token: &str, kind: &str) -> Option<Change> {
    let source = &note.edit.text;
    let selected = &source[range.clone()];
    if selected.contains('\n') || editing::in_code(note, range.start) {
        return None;
    }
    if let Some(node) = inline_node(note, &range, kind) {
        let original = &source[node.from..node.to];
        let width = if kind == "InlineCode" {
            original.bytes().take_while(|&b| b == b'`').count()
        } else {
            token.len()
        };
        let body = original.get(width..original.len().checked_sub(width)?)?;
        let padded = kind == "InlineCode"
            && body.starts_with(' ')
            && body.ends_with(' ')
            && !body.trim_matches(' ').is_empty();
        let body = if padded {
            &body[1..body.len() - 1]
        } else {
            body
        };
        let skip = width + usize::from(padded);
        let start = (range.start - node.from)
            .saturating_sub(skip)
            .min(body.len());
        let end = (range.end - node.from).saturating_sub(skip).min(body.len());
        return Some(Change {
            range: node.from..node.to,
            text: body.into(),
            selection: start..end,
        });
    }
    if !selected.is_empty() && selected.trim().is_empty() {
        return None;
    }
    let delimiter = if kind == "InlineCode" {
        "`".repeat(fence_width(selected))
    } else {
        token.into()
    };
    let leading = selected.len() - selected.trim_start().len();
    let core = selected.trim();
    let trailing = &selected[leading + core.len()..];
    let pad = if kind == "InlineCode" && (core.starts_with('`') || core.ends_with('`')) {
        " "
    } else {
        ""
    };
    let start = leading + delimiter.len() + pad.len();
    Some(Change {
        range,
        text: format!(
            "{}{delimiter}{pad}{core}{pad}{delimiter}{trailing}",
            &selected[..leading]
        ),
        selection: start..start + core.len(),
    })
}

fn fence_width(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0) + 1
}

fn insert_block(
    source: &str,
    range: Range<usize>,
    body: String,
    selection: Range<usize>,
) -> Change {
    let before = &source[..range.start];
    let after = &source[range.end..];
    let gap = |count: usize| "\n".repeat(2_usize.saturating_sub(count));
    let lead = if before.is_empty() {
        String::new()
    } else {
        gap(before
            .bytes()
            .rev()
            .take_while(|b| matches!(b, b'\r' | b'\n'))
            .filter(|&b| b == b'\n')
            .count())
    };
    let trailing = body.bytes().rev().take_while(|&b| b == b'\n').count();
    let tail = if after.is_empty() {
        String::new()
    } else {
        gap(trailing
            + after
                .bytes()
                .take_while(|b| matches!(b, b'\r' | b'\n'))
                .filter(|&b| b == b'\n')
                .count())
    };
    let offset = lead.len();
    Change {
        range,
        text: lead + &body + &tail,
        selection: offset + selection.start..offset + selection.end,
    }
}

/// Markdown labels and destinations share the same escaping between the toolbar and dialog.
pub fn link_text(label: &str, destination: &str, image: bool) -> String {
    let mut label_escaped = String::new();
    for c in label.chars() {
        if matches!(c, '\\' | '[' | ']') {
            label_escaped.push('\\');
        }
        label_escaped.push(c);
    }
    let destination = destination
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
        .replace(' ', "%20");
    let mark = if image { "!" } else { "" };
    format!("{mark}[{label_escaped}]({destination})")
}
