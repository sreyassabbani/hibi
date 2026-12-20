//! In-editor suggestions for slash commands. The note field keeps keyboard focus.

use std::ops::Range;

use hibi_theme::{Colors, metrics};
use rune::{Cx, El, Key, KeyEvent, Mods, ScrollSpec, Tx, col, row, text};
use rune_kit::{Kit, Placement, popover};

use crate::formatting::{self, Change};
use crate::session::State;
use crate::{UI, color, editing, ui};

const LIST: &str = "slash-results";
const ROW: f32 = 30.0;

#[derive(Default)]
pub struct Slash {
    dismissed: Option<(u64, u64, usize)>,
    selected: usize,
}

struct Command {
    id: &'static str,
    label: &'static str,
    keywords: &'static str,
    snippet: &'static str,
    caret: usize,
}

const FRONTMATTER: Command = Command {
    id: "frontmatter",
    label: "Add frontmatter",
    keywords: "properties yaml metadata",
    snippet: "",
    caret: 0,
};

const COMMANDS: &[Command] = {
    const fn cmd(
        id: &'static str,
        label: &'static str,
        keywords: &'static str,
        snippet: &'static str,
        caret: usize,
    ) -> Command {
        Command {
            id,
            label,
            keywords,
            snippet,
            caret,
        }
    }
    &[
        cmd("text", "Text", "paragraph normal", "", 0),
        cmd("heading-1", "Heading 1", "h1 title", "# ", 2),
        cmd("heading-2", "Heading 2", "h2 title", "## ", 3),
        cmd("heading-3", "Heading 3", "h3 title", "### ", 4),
        cmd("heading-4", "Heading 4", "h4 title", "#### ", 5),
        cmd("heading-5", "Heading 5", "h5 title", "##### ", 6),
        cmd("heading-6", "Heading 6", "h6 title", "###### ", 7),
        cmd("bullets", "Bullet list", "unordered ul", "- ", 2),
        cmd("numbered", "Numbered list", "ordered ol", "1. ", 3),
        cmd("tasks", "Checklist", "todo task checkbox", "- [ ] ", 6),
        cmd("quote", "Quote", "blockquote", "> ", 2),
        cmd("code", "Code block", "fence", "```\n\n```", 4),
        cmd(
            "table",
            "Table",
            "columns rows",
            "|  |  |\n| --- | --- |\n|  |  |\n|  |  |",
            2,
        ),
        cmd(
            "divider",
            "Divider",
            "separator rule horizontal",
            "---\n",
            4,
        ),
        cmd("bold", "Bold", "strong", "****", 2),
        cmd("italic", "Italic", "emphasis", "**", 1),
        cmd("inline-code", "Inline code", "monospace", "``", 1),
        cmd("link", "Link", "url", "[]()", 1),
        cmd("wikilink", "Wikilink", "wiki note link", "[[]]", 2),
        cmd("image", "Image", "picture attachment", "![]()", 2),
        cmd(
            "math",
            "Display math",
            "latex katex equation",
            "$$\n\n$$",
            3,
        ),
        cmd(
            "typst",
            "Typst block",
            "typeset equation",
            "```typst\n\n```",
            9,
        ),
    ]
};

fn current(s: &State) -> Option<(usize, Range<usize>, &str)> {
    if s.ui.open
        || s.modal()
        || !s.ui.prefs.editor.slash_commands
        || crate::helix::commanding(s)
    {
        return None;
    }
    let index = s.active_note()?;
    let note = &s.notes[index];
    let edit = &note.edit;
    let end = edit.focus;
    if !note.is_formatted() || !edit.focused || edit.anchor != end || edit.is_composing() {
        return None;
    }
    let guard = edit.text.ceil_char_boundary(end.saturating_sub(193));
    if guard > 0
        && edit.text.as_bytes()[guard - 1] != b'\n'
        && !edit.text[guard..end].contains('\n')
    {
        return None;
    }
    let tail = &edit.text[guard..end];
    let mut start = tail.rfind('\n').map_or(guard, |pos| guard + pos + 1);
    start += edit.text[start..end]
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    let query = edit.text[start..end].strip_prefix('/')?;
    if query.chars().count() > 48
        || !query
            .chars()
            .all(|c| c.is_alphanumeric() || c == ' ' || c == '-')
        || s.slash.dismissed == Some((edit.model_id(), edit.content_revision(), start))
        || editing::in_code(note, start)
        || crate::frontmatter::contains(&note.nodes, start)
    {
        return None;
    }
    Some((index, start..end, query))
}

fn choices(s: &State, index: usize, query: &str) -> Vec<&'static Command> {
    let query = query.trim().to_lowercase();
    let mut matches: Vec<_> = COMMANDS
        .iter()
        .chain((crate::frontmatter::end(&s.notes[index].nodes) == 0).then_some(&FRONTMATTER))
        .filter(|cmd| {
            let label = cmd.label.to_ascii_lowercase();
            query
                .split_whitespace()
                .all(|term| label.contains(term) || cmd.keywords.contains(term))
        })
        .collect();
    matches.sort_by_key(|cmd| {
        !cmd.label.eq_ignore_ascii_case(&query)
            && !cmd.keywords.split_whitespace().any(|word| word == query)
    });
    matches
}

pub fn changed(s: &mut State) {
    s.slash.selected = 0;
    s.slash.dismissed = None;
}

pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods != Mods::NONE || !tx.focus_within(s.editor()) {
        return false;
    }
    let Some((index, range, query)) = current(s) else {
        return false;
    };
    let options = choices(s, index, query);
    if options.is_empty() {
        return false;
    }
    let len = options.len();
    let selected = s.slash.selected.min(len - 1);
    match event.key {
        Key::Escape => {
            let edit = &s.notes[index].edit;
            s.slash.dismissed = Some((edit.model_id(), edit.content_revision(), range.start));
        }
        Key::Up | Key::Down => {
            s.slash.selected = if event.key == Key::Up {
                (selected + len - 1) % len
            } else {
                (selected + 1) % len
            };
            let y = s.slash.selected.saturating_sub(4) as f32 * ROW;
            tx.scroll_to_instant(LIST, 0.0, y);
        }
        Key::Enter | Key::Tab => insert(s, options[selected], tx),
        _ => return false,
    }
    true
}

fn insert(s: &mut State, command: &Command, tx: &mut Tx) {
    let Some((index, range, _)) = current(s) else {
        return;
    };
    if command.id == FRONTMATTER.id {
        crate::frontmatter::insert(s, Some(range), tx);
        return;
    }
    let note = &mut s.notes[index];
    let offset = command.caret;
    formatting::write(
        note,
        Change {
            range,
            text: command.snippet.into(),
            selection: offset..offset,
        },
    );
    s.slash = Slash::default();
    formatting::finish(s, index, tx);
}

pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, kit: &Kit, overlays: &mut Vec<El>) {
    let Some((index, _, query)) = current(s) else {
        return;
    };
    let options = choices(s, index, query);
    if options.is_empty() {
        return;
    }
    let Some(rect) = cx.caret(s.editor()) else {
        return;
    };
    let selected = s.slash.selected.min(options.len() - 1);
    let rows = options.into_iter().enumerate().map(|(position, command)| {
        let row = row()
            .key(format!("slash-{}", command.id))
            .role("option")
            .label(command.label)
            .a11y_selected(selected == position)
            .h(ROW)
            .shrink_by(0.0)
            .w_full()
            .px(metrics::SPACE_2)
            .center_y()
            .radius(metrics::RADIUS_CONTROL)
            .hover(kit.c.hover)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut State, tx: &mut Tx| insert(s, command, tx))
            .child(text(command.label).font(UI).color(color(theme.ink)));
        if position == selected {
            ui::selected(
                row,
                "slash-highlight",
                kit.c.pressed,
                metrics::RADIUS_CONTROL,
            )
        } else {
            row
        }
    });
    let menu = col()
        .key("slash-menu")
        .role("listbox")
        .label("Slash commands")
        .w(280.0)
        .max_h(252.0)
        .clip_rounded(metrics::RADIUS_POPOVER)
        .padding(metrics::MENU_PADDING)
        .child(
            col()
                .key(LIST)
                .w_full()
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(rows),
        );
    let menu = popover::raised(kit, menu, metrics::RADIUS_POPOVER);
    overlays.push(popover::anchored_rect(
        kit,
        menu,
        rect,
        Placement::BottomStart,
        4.0,
    ));
}
