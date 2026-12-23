use std::cell::RefCell;
use std::ops::Range;

use hibi_theme::metrics;
use rune::{El, Key, KeyEvent, Mods, TextEdit, TextHighlight, Tx, col, row, text};
use rune_kit::{
    ControlSize, FindBar, FindBarAppearance, IconButton, IconButtonVariant, Kit, TextInput,
};
use unicode_normalization::UnicodeNormalization;

use crate::{State, icons, preview::Window};

mod hidden;

const LABEL: &str = "Find in document";
const QUERY: &str = "editor-find-query";
const REPLACEMENT: &str = "editor-replacement";
const ACTIVE_MATCH: &str = "editor-find-active-match";

#[derive(Default)]
pub struct EditorFind {
    open: bool,
    replacing: bool,
    note: Option<usize>,
    query: TextEdit,
    replacement: TextEdit,
    cache: RefCell<Matches>,
}

impl EditorFind {
    pub fn hide(&mut self) {
        self.open = false;
        self.replacing = false;
        *self.cache.get_mut() = Matches::default();
    }
}

#[derive(Default)]
struct Matches {
    key: Option<(usize, u64, bool)>,
    items: Vec<Match>,
}

struct Match {
    segments: Vec<Range<usize>>,
}

impl Match {
    fn range(&self) -> Range<usize> {
        self.segments[0].start..self.segments.last().unwrap().end
    }

    fn editable(&self) -> bool {
        self.segments.len() == 1
    }
}

fn selection(edit: &TextEdit) -> Range<usize> {
    edit.anchor.min(edit.focus)..edit.anchor.max(edit.focus)
}

fn current(matches: &[Match], selected: &Range<usize>) -> Option<usize> {
    let i = matches.partition_point(|item| item.range().start < selected.start);
    matches
        .get(i)
        .filter(|item| item.range() == *selected)
        .map(|_| i)
}

fn matches(s: &State, i: usize) -> std::cell::Ref<'_, Vec<Match>> {
    let note = &s.notes[i];
    let key = (i, note.edit.content_revision(), s.in_source(i));
    if s.find.cache.borrow().key != Some(key) {
        let query = &s.find.query.text;
        let source = &note.edit.text;
        let items = if query.is_empty() {
            Vec::new()
        } else if s.in_source(i) {
            literal_ranges(source, query)
                .into_iter()
                .map(|range| Match {
                    segments: vec![range],
                })
                .collect()
        } else {
            // No line is revealed, so moving between matches never changes which Markdown
            // syntax participates in search.
            let hidden = hidden::ranges(source, note.nodes(), note.tree_index());
            visible_matches(source, hidden, query)
        };
        *s.find.cache.borrow_mut() = Matches {
            key: Some(key),
            items,
        };
    }
    std::cell::Ref::map(s.find.cache.borrow(), |cache| &cache.items)
}

/// Search the native preview's visible source runs and retain their byte provenance.
/// Replacement widgets (such as checkboxes) are presentation, without editable text.
fn visible_matches(source: &str, mut hidden: Vec<Range<usize>>, query: &str) -> Vec<Match> {
    hidden.sort_unstable_by_key(|range| range.start);
    let mut visible = String::new();
    let mut runs: Vec<(Range<usize>, usize)> = Vec::new();
    let mut from = 0;
    for hidden in hidden
        .into_iter()
        .chain(std::iter::once(source.len()..source.len()))
    {
        if from < hidden.start {
            let start = visible.len();
            visible.push_str(&source[from..hidden.start]);
            runs.push((start..visible.len(), from));
        }
        from = from.max(hidden.end);
    }
    literal_ranges(&visible, query)
        .into_iter()
        .map(|range| {
            let first = runs.partition_point(|(run, _)| run.end <= range.start);
            let segments = runs[first..]
                .iter()
                .take_while(|(run, _)| run.start < range.end)
                .map(|(run, from)| {
                    let start = range.start.max(run.start) - run.start;
                    let end = range.end.min(run.end) - run.start;
                    from + start..from + end
                })
                .collect();
            Match { segments }
        })
        .collect()
}

fn fold(text: &str) -> impl Iterator<Item = char> + '_ {
    text.nfkd()
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ς' { 'σ' } else { c })
}

fn literal_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let needle: String = fold(query).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    if text.is_ascii() {
        return text
            .to_ascii_lowercase()
            .match_indices(&needle)
            .map(|(start, found)| start..start + found.len())
            .collect();
    }

    let (folded, pieces) = fold_in_pieces(text);
    let after = |at: usize| {
        let i = pieces.partition_point(|piece| piece.folded as usize <= at);
        pieces
            .get(i)
            .map_or(folded.len(), |piece| piece.folded as usize)
    };
    // The source byte at folded byte `at`, if a whole cluster starts or ends there;
    // otherwise the next folded byte where one does.
    let boundary = |at: usize| {
        if at == folded.len() {
            return Ok(text.len());
        }
        let piece = &pieces[pieces.partition_point(|piece| piece.folded as usize <= at) - 1];
        let within = at - piece.folded as usize;
        if !piece.plain {
            return if within == 0 {
                Ok(piece.source as usize)
            } else {
                Err(after(at))
            };
        }
        // CR and LF are one cluster.
        if folded.as_bytes()[at] == b'\n' && at > 0 && folded.as_bytes()[at - 1] == b'\r' {
            Err(at + 1)
        } else {
            Ok(piece.source as usize + within)
        }
    };
    let mut ranges = Vec::new();
    let mut cursor = 0;
    while let Some(relative) = folded[cursor..].find(&needle) {
        let start = cursor + relative;
        let end = start + needle.len();
        match boundary(start) {
            Ok(from) => {
                if let Ok(to) = boundary(end) {
                    ranges.push(from..to);
                    cursor = end;
                } else {
                    cursor = match boundary(start + 1) {
                        Ok(_) => start + 1,
                        Err(next) => next,
                    };
                }
            }
            Err(next) => cursor = next,
        }
    }
    ranges
}

/// Where a stretch of folded text came from: either one grapheme cluster, or plain ASCII,
/// which folds byte for byte.
struct Piece {
    folded: u32,
    source: u32,
    plain: bool,
}

/// Folds `text`, segmenting clusters only around the bytes that aren't ASCII, so one curly
/// quote doesn't cost a table entry for every byte of a long note.
fn fold_in_pieces(text: &str) -> (String, Vec<Piece>) {
    let bytes = text.as_bytes();
    // Two ASCII bytes are always separate clusters, except CR LF.
    let splits = |at: usize| {
        bytes[at - 1].is_ascii() && bytes[at].is_ascii() && &bytes[at - 1..=at] != b"\r\n"
    };
    let mut folded = String::with_capacity(text.len());
    let mut pieces = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let other = from + ascii_prefix(&bytes[from..]);
        let mut start = other;
        if other < text.len() && start > from {
            // The ASCII byte before may take a combining mark.
            start -= 1;
            if start > from && &bytes[start - 1..=start] == b"\r\n" {
                start -= 1;
            }
        }
        if start > from {
            pieces.push(Piece {
                folded: folded.len() as u32,
                source: from as u32,
                plain: true,
            });
            let at = folded.len();
            folded.push_str(&text[from..start]);
            folded[at..].make_ascii_lowercase();
        }
        if other == text.len() {
            break;
        }
        let mut end = other + 1;
        while end < text.len() && !splits(end) {
            end += 1;
        }
        for (at, cluster) in rune::text::segmenter::grapheme_indices(&text[start..end]) {
            pieces.push(Piece {
                folded: folded.len() as u32,
                source: (start + at) as u32,
                plain: false,
            });
            folded.extend(fold(cluster));
        }
        from = end;
    }
    (folded, pieces)
}

/// How many bytes at the start of `bytes` are ASCII.
fn ascii_prefix(bytes: &[u8]) -> usize {
    let mut at = 0;
    for chunk in bytes.chunks(64) {
        if !chunk.is_ascii() {
            return at + chunk.iter().take_while(|b| b.is_ascii()).count();
        }
        at += chunk.len();
    }
    at
}

pub fn open(s: &mut State, tx: &mut Tx) {
    show(s, tx);
}

pub fn open_replace(s: &mut State, tx: &mut Tx) {
    if show(s, tx) {
        s.find.replacing = true;
    }
}

fn show(s: &mut State, tx: &mut Tx) -> bool {
    let Some(i) = s.active_note() else {
        return false;
    };
    s.ui.open = false;
    reset_on_tab_change(s, Some(i), tx);
    if !s.find.open {
        s.find.open = true;
        first(s, tx);
    }
    let end = s.find.query.text.len();
    s.find.query.set_selection(0, end);
    tx.focus(QUERY, false);
    true
}

fn close(s: &mut State, tx: &mut Tx) {
    s.find.hide();
    tx.focus(s.editor(), false);
}

/// Electron mounts a fresh editor on a tab change, keeping the window's find bar open.
pub fn reset_on_tab_change(s: &mut State, note: Option<usize>, tx: &mut Tx) -> bool {
    if s.find.note == note {
        return false;
    }
    let open = s.find.open;
    s.find = EditorFind {
        open,
        note,
        ..Default::default()
    };
    if open && note.is_some() {
        tx.focus(QUERY, false);
        return true;
    }
    false
}

pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    // The kit handles Escape in the query field. Other focus targets use the
    // window shortcut so Escape works even after clicking into the document.
    if s.find.open
        && !s.ui.open
        && !s.palette.is_open()
        && !s.confirm_quit
        && event.key == Key::Escape
        && event.mods == Mods::default()
        && !tx.focus_within(QUERY)
        && !(tx.focus_within(REPLACEMENT) && s.find.replacement.preedit().is_some())
        && s.active_note()
            .is_some_and(|i| s.notes[i].edit.preedit().is_none())
    {
        close(s, tx);
        return true;
    }
    false
}

pub fn view_changed(s: &mut State, tx: &mut Tx) {
    if s.find.open {
        first(s, tx);
    }
    tx.focus(s.editor(), false);
}

fn query_changed(s: &mut State, tx: &mut Tx) {
    s.find.cache.get_mut().key = None;
    first(s, tx);
}

fn first(s: &mut State, tx: &mut Tx) {
    if let Some(i) = s.active_note() {
        let range = matches(s, i).first().map(Match::range);
        select(s, i, range, tx);
    }
}

fn select(s: &mut State, i: usize, range: Option<Range<usize>>, tx: &mut Tx) {
    if let Some(range) = range {
        s.notes[i].edit.set_selection(range.start, range.end);
        tx.scroll_center_highlight_unless_visible_in_instant(
            s.pane().scroller(),
            s.editor(),
            ACTIVE_MATCH,
        );
    }
}

fn step(s: &mut State, forward: bool, tx: &mut Tx) {
    let Some(i) = s.active_note() else { return };
    let range = {
        let matches = matches(s, i);
        let selected = selection(&s.notes[i].edit);
        let index = if forward {
            let after = matches.partition_point(|m| m.range().start < selected.end);
            if after == matches.len() { 0 } else { after }
        } else {
            let before = matches.partition_point(|m| m.range().start < selected.start);
            before
                .checked_sub(1)
                .unwrap_or_else(|| matches.len().saturating_sub(1))
        };
        matches.get(index).map(Match::range)
    };
    select(s, i, range, tx);
}

fn replace_one(s: &mut State, tx: &mut Tx) {
    replace(s, false, tx);
}

fn replace_all(s: &mut State, tx: &mut Tx) {
    replace(s, true, tx);
}

fn replace(s: &mut State, all: bool, tx: &mut Tx) {
    let Some(i) = s.active_note() else { return };
    let note = &s.notes[i];
    let selected = selection(&note.edit);
    let ranges = {
        let matches = matches(s, i);
        if all {
            if matches.iter().any(|m| !m.editable()) {
                return;
            }
            matches.iter().map(Match::range).collect::<Vec<_>>()
        } else {
            let Some(m) = current(&matches, &selected).and_then(|at| matches.get(at)) else {
                return;
            };
            if !m.editable() {
                return;
            }
            vec![m.range()]
        }
    };
    let Some(first) = ranges.first() else { return };
    let replacement = &s.find.replacement.text;
    let caret = first.start + replacement.len();
    let mut text = String::with_capacity(note.edit.text.len());
    let mut copied = 0;
    for range in ranges {
        text.push_str(&note.edit.text[copied..range.start]);
        text.push_str(replacement);
        copied = range.end;
    }
    text.push_str(&note.edit.text[copied..]);
    if text != note.edit.text {
        let note = &mut s.notes[i];
        note.edit.replace_text_recorded(text);
        s.edited(i, tx);
    }
    s.notes[i].edit.set_caret(caret);
    if !all {
        step(s, true, tx);
    }
}

pub fn highlights(s: &State, i: usize, pane: usize, k: &Kit) -> Vec<TextHighlight> {
    if !s.find.open {
        return Vec::new();
    }
    let selected = selection(&s.notes[i].edit);
    let mut paint = k.find_highlight_colors();
    paint.bg = k.c.bg_accent.alpha(0.22);
    paint.current_bg = k.c.bg_accent.alpha(0.40);
    paint.current_ring = Some((k.c.bg_accent, 1.0));
    // A long note paints only near what shows, which is tracked and redrawn on scroll. Typeset
    // documents aren't tracked, so they paint everything.
    let window = if s.notes[i].engine().is_none() {
        s.viewports.window(s, pane, i)
    } else {
        Window::everything()
    };
    let mut highlights = Vec::new();
    for m in matches(s, i).iter() {
        let active = m.range() == selected;
        for (j, range) in m.segments.iter().enumerate() {
            // The active match is always there to scroll to.
            if !active && !window.touches(range.clone()) {
                continue;
            }
            let highlight = paint.highlight(range.clone(), active).radius(0.0).pad(0.0);
            highlights.push(if active && j == 0 {
                highlight.key(ACTIVE_MATCH)
            } else {
                highlight
            });
        }
    }
    highlights
}

fn icon_button(icon: &'static rune::Icon, help: &str, disabled: bool) -> IconButton {
    IconButton::new(icon)
        .help(help)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(disabled)
}

pub fn bar(s: &State, i: usize, kit: &Kit) -> Option<El> {
    if !s.find.open {
        return None;
    }
    let matches = matches(s, i);
    let active = current(&matches, &selection(&s.notes[i].edit));
    let status = if s.find.query.text.is_empty() {
        String::new()
    } else if matches.is_empty() {
        "No results".into()
    } else {
        format!("{}/{}", active.map_or(0, |i| i + 1), matches.len())
    };
    let toggle = icon_button(
        if s.find.replacing {
            kit.glyph.chevron_down
        } else {
            kit.glyph.caret_right
        },
        if s.find.replacing {
            "Hide replacement"
        } else {
            "Show replacement"
        },
        false,
    )
    .on_press(|s: &mut State, tx: &mut Tx| {
        s.find.replacing = !s.find.replacing;
        tx.focus(if s.find.replacing { REPLACEMENT } else { QUERY }, false);
    })
    .build(kit)
    .key("editor-find-toggle-replace");
    // The panel supplies the shared surface for both rows.
    let mut bar_kit = kit.clone();
    bar_kit.c.layer_01 = rune::Color::TRANSPARENT;
    let find = FindBar::new(&s.find.query)
        .key("editor-find")
        .input_key(QUERY)
        .previous_key("editor-find-previous")
        .next_key("editor-find-next")
        .close_key("editor-find-close")
        .status_key("editor-find-status")
        .label(LABEL)
        .placeholder(LABEL)
        .matches(active, matches.len())
        .status_text(status)
        .previous_shortcut("Shift+Enter")
        .next_shortcut("Enter")
        .close_label("Close find")
        .close_shortcut("Escape")
        .control_size(ControlSize::Small)
        .appearance(FindBarAppearance::Inline)
        .option(toggle)
        .on_edit(|s: &mut State| &mut s.find.query)
        .on_change(query_changed)
        .on_step(step)
        .on_close(close)
        .build(&bar_kit);
    let panel = col()
        .key("editor-find-panel")
        .w_full()
        .max_w(440.0)
        .radius(metrics::RADIUS_CONTROL)
        .border(1.0, kit.c.border_base)
        .fill(kit.c.layer_01)
        .child(find);
    let panel = if s.find.replacing {
        let can_replace = active.is_some_and(|i| matches[i].editable());
        let can_replace_all = !matches.is_empty() && matches.iter().all(Match::editable);
        let input = TextInput::new(&s.find.replacement)
            .width(None)
            .plain()
            .placeholder("Replace with")
            .label("Replace with")
            .on_edit(|s: &mut State| &mut s.find.replacement)
            .on_key_preview(|s: &mut State, event, tx| {
                if event.key == Key::Enter
                    && event.mods == Mods::default()
                    && s.find.replacement.preedit().is_none()
                {
                    replace_one(s, tx);
                    return true;
                }
                false
            })
            .build(kit)
            .key(REPLACEMENT)
            .grow(1.0)
            .min_w(0.0);
        let panel = panel.child(
            row()
                .w_full()
                .px(metrics::SPACE_2)
                .gap(metrics::SPACE_1)
                .center_y()
                .child(input)
                .child(
                    icon_button(&icons::ARROW_RIGHT, "Replace current match", !can_replace)
                        .on_press(replace_one)
                        .build(kit)
                        .key("editor-replace-one")
                        .keeps_text_selection()
                        .press_on_return(),
                )
                .child(
                    icon_button(
                        &icons::CHEVRONS_RIGHT,
                        "Replace all matches",
                        !can_replace_all,
                    )
                    .on_press(replace_all)
                    .build(kit)
                    .key("editor-replace-all")
                    .keeps_text_selection()
                    .press_on_return(),
                ),
        );
        if !matches.is_empty() && !can_replace_all {
            panel.child(
                text("Use Source view to replace matches across Markdown syntax.")
                    .font(kit.ty.small)
                    .color(kit.c.text_muted)
                    .px(metrics::SPACE_2)
                    .pb(metrics::SPACE_1),
            )
        } else {
            panel
        }
    } else {
        panel
    };
    Some(
        row()
            .w_full()
            .px(metrics::SPACE_3)
            .justify_end()
            .child(panel),
    )
}

pub fn showcase(s: &mut State) {
    s.samples();
    s.find = EditorFind {
        open: true,
        replacing: true,
        note: Some(0),
        query: TextEdit::new("read"),
        replacement: TextEdit::new("review"),
        ..Default::default()
    };
    let range = matches(s, 0).first().map(Match::range).unwrap();
    s.notes[0].edit.set_selection(range.start, range.end);
}

#[cfg(test)]
mod tests;
