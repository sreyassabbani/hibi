//! In-editor suggestions for slash commands. The note field keeps keyboard focus.

use std::ops::Range;

use hibi_theme::Colors;
use rune::{Cx, El, KeyEvent, Tx};
use rune_kit::Kit;

use crate::editing;
use crate::formatting::{self, Change};
use crate::session::State;
use crate::suggest::{self, Item, Look, Pressed};

const LOOK: Look = Look {
    menu: "slash-menu",
    list: "slash-results",
    highlight: "slash-highlight",
    row: "slash",
    name: "Slash commands",
};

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
    if s.ui.open || s.modal() || !s.ui.prefs.editor.slash_commands || crate::helix::commanding(s) {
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
        || s.suggest.dismissed == Some((edit.model_id(), edit.content_revision(), start))
        || editing::in_code(note, start)
        || crate::frontmatter::contains(note.nodes(), start)
    {
        return None;
    }
    Some((index, start..end, query))
}

fn choices(s: &State, index: usize, query: &str) -> Vec<&'static Command> {
    let query = query.trim().to_lowercase();
    let mut matches: Vec<_> = COMMANDS
        .iter()
        .chain((crate::frontmatter::end(s.notes[index].nodes()) == 0).then_some(&FRONTMATTER))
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

pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !tx.focus_within(s.editor()) {
        return false;
    }
    let Some((index, range, query)) = current(s) else {
        return false;
    };
    let options = choices(s, index, query);
    let edit = &s.notes[index].edit;
    let spot = (edit.model_id(), edit.content_revision(), range.start);
    match suggest::key(&mut s.suggest, &LOOK, spot, options.len(), event, tx) {
        Pressed::Accept(selected) => insert(s, options[selected], tx),
        Pressed::Handled => {}
        Pressed::Other => return false,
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
    s.suggest = Default::default();
    formatting::finish(s, index, tx);
}

pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, kit: &Kit, overlays: &mut Vec<El>) {
    let Some((index, _, query)) = current(s) else {
        return;
    };
    let options = choices(s, index, query);
    let items = options
        .iter()
        .map(|command| Item {
            id: command.id.into(),
            label: command.label.into(),
            detail: None,
        })
        .collect();
    let accept = move |s: &mut State, position: usize, tx: &mut Tx| {
        insert(s, options[position], tx);
    };
    suggest::overlay(s, cx, theme, kit, &LOOK, items, accept, overlays);
}
