//! Backlinks and workspace search over the page. Each match appears beside a preview of its note.
//!
//! The Backlinks view's index says which notes link here. A thread reads those, and the lines
//! are found in what it read, so the index doesn't have to remember where its links are.

mod workspace;

use std::ops::Range;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use hibi_theme::{Colors, metrics, type_scale};
use rune::{
    Cx, El, Key, KeyEvent, LineFill, ScrollSpec, TextEdit, TextHighlight, TextStyle, Transition,
    Tx, WakeKey, col, icon, row, spacer, text, text_input,
};
use rune_headless::toast::Toast;
use rune_kit::Kit;

use crate::links::Paths;
use crate::note_index::{Reference, children, line_label};
use crate::palette::{dialog, hint, hint_bar, marked, query_field, search_bar, selection};
use crate::preview::{CODE_PADDING, Preview};
use crate::session::{Origin, State};
use crate::sidebar::backlinks::{Source, read_sources};
use crate::sidebar::{
    self, Backlinks, View,
    search::{fold, match_range},
};
use crate::{BODY, SANS, UI, color, icons, ui};

const QUERY: &str = "peek-query";
const LINES: &str = "peek-lines";
const PAGE: &str = "peek-page";
const NOTE: &str = "peek-note";
const LINK: &str = "peek-link";
const WAKE: WakeKey = WakeKey::new(0x4849_504b);
const NOTICE_WAKE: WakeKey = WakeKey::new(0x4849_504e);

const NOTICE_SECS: f64 = 2.5;
pub(crate) const WIDTH: f32 = 920.0;
/// How much of the panel lists lines. The rest shows the note.
pub(crate) const LIST_SHARE: f32 = 0.38;
pub(crate) const HEADING_HEIGHT: f32 = 30.0;
/// The space over each note's name but the first.
pub(crate) const NOTE_GAP: f32 = 6.0;

pub(crate) fn panel_height(window_height: f32) -> f32 {
    (window_height * 0.58).clamp(200.0, 480.0)
}
/// How far around a line its note is shown, in bytes. The preview is drawn whole.
const AROUND: usize = 6 * 1024;
/// How many neighbor excerpts stay parsed for instant stepping between backlinks.
const CACHE_CAP: usize = 8;
/// How many lines ahead (and one behind) to pre-parse and warm math/Typst jobs for.
const LOOKAHEAD: usize = 2;
/// The most lines listed at once. The count beside the filter says how many there are.
const MAX_LINES: usize = 500;
/// How many characters a row keeps before its link.
const LEAD: usize = 28;

/// Only text survives dismissal. Each opening reads the current notes and drafts
/// and owns new result channels, so an old job cannot overwrite a new search.
#[derive(Default)]
pub struct Queries {
    workspace: String,
    backlinks: String,
}

#[derive(Default)]
pub struct Peek {
    /// The note whose backlinks these are, while the peek is open.
    target: Option<String>,
    search: Option<workspace::Search>,
    /// The notes being read, and then what was in them.
    job: Option<Receiver<Vec<Source>>>,
    found: bool,
    sources: Vec<Source>,
    lines: Vec<Line>,
    /// Some notes couldn't be read, so lines may be missing.
    incomplete: bool,
    query: TextEdit,
    /// The lines that match the query.
    matches: Vec<usize>,
    /// An index into `matches`.
    selected: usize,
    excerpt: Option<Excerpt>,
    cache: Vec<Excerpt>,
    /// Tracks `cx.system_dark()` so lookahead math uses the active appearance's ink color.
    dark: std::cell::Cell<bool>,
    notice: Option<(String, Option<f64>)>,
}

/// A line that links to the note.
struct Line {
    source: usize,
    /// Counted from 1.
    number: usize,
    range: Range<usize>,
    link: Range<usize>,
    label: String,
}

/// The part of a note around a line, parsed on its own.
struct Excerpt {
    source: usize,
    /// Where it is in the note.
    range: Range<usize>,
    edit: TextEdit,
    nodes: Vec<hibi_lezer_md::Span>,
}

impl Peek {
    fn workspace(root: std::path::PathBuf, query: &str, now: f64) -> Self {
        let mut search = workspace::Search::new(root);
        let empty = query.trim().is_empty();
        if !empty {
            search.start(now);
        }
        Self {
            search: Some(search),
            query: TextEdit::new(query),
            found: empty,
            ..Self::default()
        }
    }

    /// Whether it is on screen and owns the keyboard.
    pub fn is_open(&self) -> bool {
        self.target.is_some() || self.searching()
    }

    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    /// Whether it is waiting to hear which notes link to its target.
    pub fn needs_index(&self) -> bool {
        self.search.is_none() && self.target.is_some() && self.job.is_none() && !self.found
    }

    /// The Markdown in the preview.
    #[cfg(test)]
    pub fn previewed(&self) -> Option<&str> {
        Some(&self.excerpt.as_ref()?.edit.text)
    }

    /// The label of the chosen line.
    #[cfg(test)]
    pub fn chosen_label(&self) -> Option<&str> {
        Some(&self.chosen()?.label)
    }

    fn chosen(&self) -> Option<&Line> {
        self.lines.get(*self.matches.get(self.selected)?)
    }

    /// Finds the lines of the notes just read that link to `target`.
    fn take(&mut self, sources: Vec<Source>, target: &str, index: &Backlinks, paths: &Paths) {
        for (i, source) in sources.iter().enumerate() {
            let text = &source.text;
            let mut links: Vec<Range<usize>> = source
                .refs
                .iter()
                .filter(|(_, r)| index.leads_to(&source.path, r, paths).as_deref() == Some(target))
                .map(|(range, _)| range.clone())
                .collect();
            links.sort_by_key(|range| range.start);
            let signs: Vec<usize> = source
                .refs
                .iter()
                .filter(|(_, r)| matches!(r, Reference::Day(_)) && index.days_on())
                .map(|(range, _)| range.start)
                .collect();
            let (mut counted, mut number) = (0, 1);
            for link in links {
                let start = text[..link.start].rfind('\n').map_or(0, |at| at + 1);
                let end = text[start..].find('\n').map_or(text.len(), |at| start + at);
                // A line with several links to the note is one line.
                if (self.lines.last()).is_some_and(|l| l.source == i && l.range.start == start) {
                    continue;
                }
                number += text[counted..start].matches('\n').count();
                counted = start;
                let line = start..end;
                let (label, at) = line_label(text, &source.nodes, line, link.clone(), &signs);
                self.lines.push(Line {
                    source: i,
                    number,
                    range: start..end,
                    link,
                    label: shorten(label, at),
                });
            }
        }
        self.sources = sources;
        self.filter();
    }

    /// Keeps the lines that have every word of the query, in their text or their note's path.
    fn filter(&mut self) {
        let words = words(&self.query.text);
        let mut lower = String::new();
        self.matches = (0..self.lines.len())
            .filter(|&i| {
                let line = &self.lines[i];
                let path = &self.sources[line.source].path;
                words.iter().all(|word| {
                    match_range(&line.label, word, &mut lower).is_some()
                        || match_range(path, word, &mut lower).is_some()
                })
            })
            .take(MAX_LINES)
            .collect();
        self.selected = 0;
    }
}

fn words(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_owned).collect()
}

/// Where `words` are in `label`, in order and apart.
fn marks(label: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut lower = String::new();
    let mut found: Vec<Range<usize>> = words
        .iter()
        .filter_map(|word| match_range(label, word, &mut lower))
        .collect();
    found.sort_by_key(|range| range.start);
    let mut marks: Vec<Range<usize>> = Vec::new();
    for range in found {
        match marks.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => marks.push(range),
        }
    }
    marks
}

/// Drops the start of a long line, up to a word, so the link at `at` shows in its row.
fn shorten(label: String, at: usize) -> String {
    let Some((from, _)) = label[..at].char_indices().rev().nth(LEAD) else {
        return label;
    };
    let from = label[from..at]
        .find(char::is_whitespace)
        .map_or(from, |space| from + space);
    format!("…{}", label[from..].trim_start())
}

/// The part of `source` to show around `line`: whole blocks if they fit, without properties.
fn around(source: &Source, line: &Range<usize>) -> Range<usize> {
    let text = &source.text;
    let start = crate::frontmatter::end(&source.nodes).min(line.start);
    let blocks = || {
        let inside = source.nodes.get(1..).unwrap_or_default();
        children(inside).map(|(block, _)| block)
    };
    let from = if line.start - start <= AROUND {
        start
    } else {
        let least = line.start - AROUND;
        let whole = blocks()
            .map(|block| block.from)
            .find(|from| (least..=line.start).contains(from));
        // Inside a block longer than that, such as a list: an item that isn't nested.
        let nested = |at: usize| text[at..].starts_with([' ', '\t']);
        let mut lines = text
            .match_indices('\n')
            .map(|(at, _)| at + 1)
            .filter(|at| (least..=line.start).contains(at));
        whole
            .or_else(|| lines.find(|&at| !nested(at)))
            .unwrap_or(line.start)
    };
    let to = if text.len() - line.end <= AROUND {
        text.len()
    } else {
        let most = line.end + AROUND;
        let whole = blocks()
            .map(|block| block.to)
            .filter(|to| (line.end..=most).contains(to))
            .last();
        whole
            .or_else(|| {
                let mut ends = text.match_indices('\n').map(|(at, _)| at);
                ends.rfind(|at| (line.end..=most).contains(at))
            })
            .unwrap_or(line.end)
    };
    from..to
}

/// ⌘; without a sidebar to show backlinks in.
pub fn toggle(s: &mut State, tx: &mut Tx) {
    if s.peek.target.is_some() {
        close(s, tx);
        return;
    }
    if s.modal() {
        return;
    }
    if s.showing(View::Backlinks) || s.sidebar && !s.zen {
        sidebar::toggle_backlinks(s, tx);
        return;
    }
    s.ui.open = false;
    let Some(ws) = &s.workspace else {
        return say(s, "Open a workspace to see backlinks", tx);
    };
    let Some(target) = s.active_relative().filter(|path| ws.tree.contains(path)) else {
        return say(s, "Open a note to see its backlinks", tx);
    };
    s.peek = Peek {
        target: Some(target),
        query: TextEdit::new(&s.peek_queries.backlinks),
        ..Peek::default()
    };
    focus_query(s, tx);
    tx.wake_at_key(WAKE, tx.clock());
}

/// Opens workspace search without changing the sidebar or zen mode.
pub fn show_search(s: &mut State, tx: &mut Tx) {
    if s.peek.searching() {
        close(s, tx);
        return;
    }
    if s.modal() {
        return;
    }
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        return;
    };
    s.ui.open = false;
    s.peek = Peek::workspace(root, &s.peek_queries.workspace, tx.clock());
    if !s.peek.found {
        tx.wake_at_key(WAKE, tx.clock());
    }
    focus_query(s, tx);
}

fn say(s: &mut State, message: &str, tx: &mut Tx) {
    s.peek.notice = Some((message.to_owned(), None));
    tx.wake_at_key(NOTICE_WAKE, tx.clock());
}

/// Closes the peek and puts focus back where the person was typing.
fn close(s: &mut State, tx: &mut Tx) {
    let peek = std::mem::take(&mut s.peek);
    tx.cancel_wake(WAKE);
    if peek.is_open() {
        let last = if peek.searching() {
            &mut s.peek_queries.workspace
        } else {
            &mut s.peek_queries.backlinks
        };
        *last = peek.query.text.to_string();
        s.focus_active(tx);
    }
}

fn focus_query(s: &mut State, tx: &mut Tx) {
    let field = &mut s.peek.query;
    field.set_selection(0, field.text.len());
    tx.focus_when_shown(QUERY, false);
}

pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let told = match &mut s.peek.notice {
        Some((_, due @ None)) => {
            *due = Some(now + NOTICE_SECS);
            tx.wake_at_key(NOTICE_WAKE, now + NOTICE_SECS);
            true
        }
        Some((_, Some(due))) if now >= *due => {
            s.peek.notice = None;
            true
        }
        _ => false,
    };
    if s.peek.searching() {
        return workspace::poll(s, now, tx) || told;
    }
    let Some(target) = s.peek.target.clone() else {
        return told;
    };
    // Another tab came up before there was anything to show.
    if s.active_relative().as_ref() != Some(&target) {
        close(s, tx);
        return true;
    }
    if s.peek.found {
        return told;
    }
    if s.peek.job.is_none() && !s.backlinks.loading() {
        read(s, &target);
    }
    if let Some(job) = &s.peek.job {
        match job.try_recv() {
            Err(TryRecvError::Empty) => {}
            read => {
                let sources = read.unwrap_or_default();
                let asked = s.backlinks.sources(&target).count();
                let mut peek = std::mem::take(&mut s.peek);
                peek.incomplete = s.backlinks.incomplete(&target) || sources.len() < asked;
                if let Some(paths) = s.document_paths() {
                    peek.take(sources, &target, &s.backlinks, paths);
                }
                peek.job = None;
                peek.found = true;
                s.peek = peek;
                tx.cancel_wake(WAKE);
                choose(s, 0, tx);
                return true;
            }
        }
    }
    tx.wake_at_key(WAKE, now + 1.0 / 60.0);
    told
}

/// Starts reading the notes that link to `target`. Open ones are read from their buffers.
fn read(s: &mut State, target: &str) {
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        return;
    };
    let notes = s
        .backlinks
        .sources(target)
        .map(|path| {
            let full = root.join(path);
            let open = s
                .notes
                .iter()
                .find(|note| matches!(&note.origin, Origin::File(file) if *file == full));
            (path.to_owned(), open.map(|note| note.edit.text.to_string()))
        })
        .collect();
    let waker = s.waker.clone();
    let (send, job) = mpsc::channel();
    std::thread::spawn(move || {
        if send.send(read_sources(&root, notes)).is_ok()
            && let Some(wake) = waker
        {
            wake();
        }
    });
    s.peek.job = Some(job);
}

/// Selects the match at `at` and brings its line to the middle of the preview, gliding there
/// if the note already shows it.
fn choose(s: &mut State, at: usize, tx: &mut Tx) {
    let peek = &mut s.peek;
    peek.selected = at;
    let Some(line) = peek.matches.get(at).map(|&i| &peek.lines[i]) else {
        peek.excerpt = None;
        return;
    };
    let source_idx = line.source;
    if !workspace::request_preview(s, source_idx, tx) {
        s.peek.excerpt = None;
        return;
    }
    let peek = &mut s.peek;
    let line = &peek.lines[peek.matches[at]];
    let source = &peek.sources[line.source];
    let near = |e: &Excerpt, source_idx: usize, range: &Range<usize>| {
        // Enough of the note shows on both sides, or all there is.
        let src = &peek.sources[source_idx];
        let room = AROUND / 4;
        e.source == source_idx
            && e.range.start <= range.start
            && range.end <= e.range.end
            && (e.range.start + room <= range.start
                || e.range.start <= crate::frontmatter::end(&src.nodes))
            && (range.end + room <= e.range.end || e.range.end == src.text.len())
    };
    let source_idx = line.source;
    let line_range = line.range.clone();
    let same = (peek.excerpt.as_ref()).is_some_and(|e| near(e, source_idx, &line_range));
    if !same {
        let next = if let Some(pos) = peek
            .cache
            .iter()
            .position(|e| near(e, source_idx, &line_range))
        {
            peek.cache.remove(pos)
        } else {
            let range = around(source, &line_range);
            let text = &source.text[range.clone()];
            Excerpt {
                source: source_idx,
                nodes: s.parser.parse(text).unwrap_or_default(),
                edit: TextEdit::new(text),
                range,
            }
        };
        if let Some(old) = peek.excerpt.replace(next) {
            peek.cache.push(old);
            if peek.cache.len() > CACHE_CAP {
                peek.cache.remove(0);
            }
        }
    }
    if s.peek.search.is_none() {
        warm_neighbors(s, at);
    }
    if same {
        tx.scroll_center_highlight_in(PAGE, NOTE, LINK);
    } else {
        tx.scroll_center_highlight_in_instant(PAGE, NOTE, LINK);
    }
}

/// Pre-parses neighboring backlink excerpts and submits their math/Typst jobs so stepping
/// through the list shows typeset formulas immediately.
fn warm_neighbors(s: &mut State, at: usize) {
    let count = s.peek.matches.len();
    let mut neighbors = Vec::with_capacity(LOOKAHEAD + 1);
    for step in 1..=LOOKAHEAD {
        if at + step < count {
            neighbors.push(at + step);
        }
    }
    if let Some(prev) = at.checked_sub(1) {
        neighbors.push(prev);
    }
    let theme = &s.ui.scheme(s.peek.dark.get()).colors;
    let root = s.workspace.as_ref().map(|ws| ws.root.clone());
    for idx in neighbors {
        let line_idx = s.peek.matches[idx];
        let (source_idx, line_range) = {
            let line = &s.peek.lines[line_idx];
            (line.source, line.range.clone())
        };
        let src = &s.peek.sources[source_idx];
        let room = AROUND / 4;
        let matches_excerpt = |e: &Excerpt| {
            e.source == source_idx
                && e.range.start <= line_range.start
                && line_range.end <= e.range.end
                && (e.range.start + room <= line_range.start
                    || e.range.start <= crate::frontmatter::end(&src.nodes))
                && (line_range.end + room <= e.range.end || e.range.end == src.text.len())
        };
        if s.peek.excerpt.as_ref().is_some_and(matches_excerpt) {
            continue;
        }
        let pos = if let Some(pos) = s.peek.cache.iter().position(matches_excerpt) {
            pos
        } else {
            let range = around(src, &line_range);
            let text = &src.text[range.clone()];
            let excerpt = Excerpt {
                source: source_idx,
                nodes: s.parser.parse(text).unwrap_or_default(),
                edit: TextEdit::new(text),
                range,
            };
            let file = root.as_ref().map(|r| r.join(&src.path));
            Preview::warm_excerpt(
                s,
                &excerpt.edit.text,
                &excerpt.nodes,
                file.as_deref(),
                theme,
            );
            s.peek.cache.push(excerpt);
            if s.peek.cache.len() > CACHE_CAP {
                s.peek.cache.remove(0);
            }
            s.peek.cache.len() - 1
        };
        // Keep recently warmed excerpts toward the back.
        let last = s.peek.cache.len() - 1;
        s.peek.cache.swap(pos, last);
    }
}

fn filter(s: &mut State, tx: &mut Tx) {
    if s.peek.searching() {
        workspace::changed(&mut s.peek, tx);
        return;
    }
    s.peek.filter();
    choose(s, 0, tx);
    tx.scroll_to_instant(LINES, 0.0, 0.0);
}

fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let (at, count) = (s.peek.selected, s.peek.matches.len());
    let to = match event.key {
        Key::Escape => {
            close(s, tx);
            return true;
        }
        Key::Enter if event.mods.cmd => {
            open(s, true, tx);
            return true;
        }
        Key::PageDown | Key::PageUp => {
            tx.scroll_page(PAGE, if event.key == Key::PageDown { 1 } else { -1 });
            return true;
        }
        Key::Down => (at + 1) % count.max(1),
        Key::Up => at.checked_sub(1).unwrap_or(count.saturating_sub(1)),
        Key::Home => 0,
        Key::End => count.saturating_sub(1),
        _ => return false,
    };
    if count > 0 {
        choose(s, to, tx);
        // The first line brings its note's name back with it.
        if to == 0 {
            tx.scroll_to_instant(LINES, 0.0, 0.0);
        } else {
            tx.scroll_into_view_in(LINES, row_key(to));
        }
    }
    true
}

fn row_key(at: usize) -> String {
    format!("peek-row-{at}")
}

/// Opens the chosen line's note with the caret at its link.
fn open(s: &mut State, right: bool, tx: &mut Tx) {
    let Some(line) = s.peek.chosen() else { return };
    let (path, at) = (s.peek.sources[line.source].path.clone(), line.link.start);
    let search_match = s
        .peek
        .search
        .as_ref()
        .map(|_| (line.link.clone(), fold(s.peek.query.text.trim())));
    close(s, tx);
    let split = right && s.can_split();
    let go = move |s: &mut State, tx: &mut Tx| {
        let same = !split && s.active_relative().as_ref() == Some(&path);
        s.jump(|s| s.open_workspace_file(&path, tx));
        if s.active_relative().as_ref() != Some(&path) {
            return;
        }
        if let Some(i) = s.active_note() {
            let edit = &s.notes[i].edit;
            // Do not navigate to a stale search result if the note changed.
            if search_match.as_ref().is_some_and(|(range, needle)| {
                edit.text
                    .get(range.clone())
                    .is_none_or(|text| match_range(text, needle, &mut String::new()).is_none())
            }) {
                say(s, "Search result changed.", tx);
                return;
            }
            // The file may have changed since it was read.
            let mut at = at.min(edit.text.len());
            while !edit.text.is_char_boundary(at) {
                at -= 1;
            }
            if same && edit.range() != (at, at) {
                s.mark_location();
            }
            s.notes[i].edit.set_caret(at);
        }
        s.focus_active(tx);
        tx.focus_when_shown(s.editor(), false);
    };
    if split {
        s.open_right(go, tx);
    } else {
        go(s, tx);
    }
}

pub(crate) fn small() -> TextStyle {
    TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(16.0)
}

pub(crate) fn section_heading(title: El, detail: Option<&str>, theme: &Colors) -> El {
    row()
        .w_full()
        .h(HEADING_HEIGHT)
        .px(10.0)
        .gap(metrics::SPACE_2)
        .center_y()
        .child(title)
        .children(detail.filter(|d| !d.is_empty()).map(|detail| {
            ui::path(
                text(detail.to_owned()).font(small()),
                0..detail.len(),
                theme,
            )
            .truncate()
            .shrink()
            .min_w(0.0)
        }))
}

/// A note's name over its lines, with its folder beside it.
fn heading(s: &State, source: &Source, words: &[String], theme: &Colors) -> El {
    let (folder, name) = source.path.rsplit_once('/').unwrap_or(("", &source.path));
    let name = ui::display_name(name, s.ui.prefs.hide_md_extensions);
    let style = TextStyle {
        weight: 500.0,
        ..UI
    };
    let (ink, accent) = (color(theme.ink), color(theme.accent));
    section_heading(
        marked(name, &marks(name, words), style, ink, accent),
        (!folder.is_empty()).then_some(folder),
        theme,
    )
}

fn line_row(s: &State, at: usize, line: &Line, words: &[String], theme: &Colors) -> El {
    let (ink, accent) = (color(theme.ink), color(theme.accent));
    row()
        .key(row_key(at))
        .role("option")
        .label(format!(
            "{}, {}, line {}",
            line.label, s.peek.sources[line.source].path, line.number
        ))
        .a11y_selected(at == s.peek.selected)
        .w_full()
        .h(metrics::SIDEBAR_ROW_HEIGHT)
        .pl(10.0 + metrics::SPACE_3)
        .pr(10.0)
        .gap(metrics::SPACE_3)
        .center_y()
        .radius(metrics::RADIUS_CONTROL)
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let right = tx.mods().cmd;
            choose(s, at, tx);
            open(s, right, tx);
        })
        .on_pointer_move_local(move |s: &mut State, _, tx: &mut Tx| {
            if s.peek.selected == at {
                tx.live_only();
            } else {
                choose(s, at, tx);
            }
        })
        .child(
            marked(&line.label, &marks(&line.label, words), UI, ink, accent)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            text(line.number.to_string())
                .font(sidebar::search::LINE_NUMBER)
                .color(color(theme.muted))
                .a11y_hidden(),
        )
}

fn list(s: &State, theme: &Colors) -> El {
    let peek = &s.peek;
    let words = words(&peek.query.text);
    let mut list = col().w_full().padding(metrics::MENU_PADDING);
    let mut y = metrics::MENU_PADDING;
    let mut before = None;
    for (at, &i) in peek.matches.iter().enumerate() {
        let line = &peek.lines[i];
        if before != Some(line.source) {
            let gap = if before.is_some() { NOTE_GAP } else { 0.0 };
            before = Some(line.source);
            list = list.child(heading(s, &peek.sources[line.source], &words, theme).mt(gap));
            y += gap + HEADING_HEIGHT;
        }
        if at == peek.selected {
            list = list.child(selection(y, metrics::SIDEBAR_ROW_HEIGHT, theme));
        }
        y += metrics::SIDEBAR_ROW_HEIGHT;
        list = list.child(line_row(s, at, line, &words, theme));
    }
    list
}

/// The chosen line in its note, drawn as the note's own page draws it.
fn page(s: &State, line: &Line, excerpt: &Excerpt, theme: &Colors) -> El {
    let within = |range: &Range<usize>| {
        let at = |byte: usize| byte.clamp(excerpt.range.start, excerpt.range.end);
        at(range.start) - excerpt.range.start..at(range.end) - excerpt.range.start
    };
    let (chosen, link) = (within(&line.range), within(&line.link));
    let file = s
        .workspace
        .as_ref()
        .map(|ws| ws.root.join(&s.peek.sources[line.source].path));
    let mut images = s.images.share();
    let mut preview = Preview::excerpt(
        s,
        &excerpt.edit.text,
        &excerpt.nodes,
        file.as_deref(),
        chosen.clone(),
        &mut images,
        theme,
    );
    preview.fills.push(
        LineFill::new(chosen.start, chosen.end)
            .bg(color(theme.active))
            .outset(CODE_PADDING, 0.0),
    );
    let field = text_input(&excerpt.edit, BODY)
        .key(NOTE)
        .label("Preview")
        .read_only(true)
        .w_full()
        .color(color(theme.ink));
    preview
        .decorate(field, theme)
        .text_highlights([TextHighlight::new(link, color(theme.accent).alpha(0.18)).key(LINK)])
        .inert()
}

pub(crate) fn empty_panel(
    glyph: &'static rune::Icon,
    title: &str,
    detail: &str,
    detail_key: Option<&'static str>,
    height: f32,
    lower: bool,
    theme: &Colors,
) -> El {
    let muted = color(theme.muted);
    col()
        .role("status")
        .w_full()
        .h(height)
        .min_h(0.0)
        .center()
        .gap(metrics::SPACE_1)
        .child(
            icon(glyph, metrics::SPACE_6)
                .color(muted)
                .mb(metrics::SPACE_2)
                .a11y_hidden(),
        )
        .child(
            text(ui::case(lower, title))
                .font(TextStyle::new(type_scale::HEADING, 500.0).family(SANS))
                .color(color(theme.ink)),
        )
        .children((!detail.is_empty()).then(|| {
            let mut line = text(ui::case(lower, detail)).font(UI).color(muted);
            if let Some(key) = detail_key {
                line = line.key(key);
            }
            match detail.find("[[") {
                Some(i) => ui::code(line, i..i + 2, theme),
                None => line,
            }
        }))
}

/// Keep the field and footer still while the worker runs and when a filter
/// narrows to zero. Empty panels show the scope instead of unavailable actions.
fn empty(s: &State, height: f32, theme: &Colors) -> El {
    let peek = &s.peek;
    let searching = peek.searching();
    let (title, detail) = if searching && peek.query.text.trim().is_empty() {
        (
            "Search all notes",
            "Find a word or phrase, including in unsaved edits.",
        )
    } else if searching && !peek.found {
        ("Searching workspace…", "")
    } else if searching {
        (
            "No matches found",
            "Try a shorter phrase or a different spelling.",
        )
    } else if !peek.found {
        ("Looking for backlinks…", "")
    } else if peek.lines.is_empty() {
        (
            "No notes link here",
            "Type [[ in another note and choose this one.",
        )
    } else {
        (
            "No backlinks match",
            "Clear the filter to see all backlinks.",
        )
    };
    let glyph = if searching {
        &icons::FILE_SEARCH
    } else {
        &icons::LINK
    };
    empty_panel(
        glyph,
        title,
        detail,
        None,
        height,
        s.ui.prefs.lowercase_ui,
        theme,
    )
    .key("peek-empty")
}

pub(crate) fn scope_badge(glyph: &'static rune::Icon, name: &str, theme: &Colors) -> El {
    let muted = color(theme.muted);
    row()
        .key("peek-scope")
        .center_y()
        .shrink()
        .min_w(0.0)
        .gap(metrics::SPACE_2)
        .child(icon(glyph, metrics::ICON_SIZE).color(muted).a11y_hidden())
        .child(
            text(name.to_owned())
                .font(small())
                .color(muted)
                .elide_head()
                .shrink()
                .min_w(0.0),
        )
}

fn scope(s: &State, theme: &Colors) -> El {
    let (glyph, name) = if let Some(path) = &s.peek.target {
        (
            &icons::LINK,
            ui::display_name(path, s.ui.prefs.hide_md_extensions),
        )
    } else {
        (
            &icons::FOLDER,
            s.workspace.as_ref().map_or("", |ws| ws.name.as_str()),
        )
    };
    scope_badge(glyph, name, theme)
}

pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    if let Some((message, _)) = &s.peek.notice {
        overlays.push(notice(s, cx, message, theme, k));
    }
    let peek = &s.peek;
    if !peek.is_open() {
        return;
    }
    peek.dark.set(cx.system_dark());
    let lower = s.ui.prefs.lowercase_ui;
    let muted = color(theme.muted);
    let searching = peek.searching();
    let title = if searching {
        "Search workspace"
    } else {
        "Filter backlinks"
    };
    let placeholder = if searching {
        "Search workspace…"
    } else {
        "Filter backlinks…"
    };
    let field = query_field(&peek.query, title, ui::case(lower, placeholder), theme)
        .key(QUERY)
        .on_edit(|s: &mut State| &mut s.peek.query)
        .on_input_change(filter)
        .on_input_key(on_key)
        .on_submit(|s: &mut State, tx: &mut Tx| open(s, false, tx));
    let (matching, all) = (peek.matches.len(), peek.lines.len());
    let count = (all > 0).then(|| {
        let count = if matching == all {
            all.to_string()
        } else {
            format!("{matching} of {all}")
        };
        text(count)
            .key("peek-count")
            .role("status")
            .font(small())
            .color(muted)
    });
    let search = search_bar(
        field,
        count,
        if searching {
            "Close search"
        } else {
            "Close backlinks"
        },
        close,
        theme,
        k,
    );

    let height = panel_height(cx.window_size().1);
    let width = (cx.window_size().0 - 32.0).min(WIDTH);
    let body = if let Some(line) = peek.chosen() {
        let lines = col()
            .key(LINES)
            .w((width * LIST_SHARE).round())
            .h_full()
            .scroll(ScrollSpec::default())
            .role("listbox")
            .label(if searching {
                "Search results"
            } else {
                "Backlinks"
            })
            .child(list(s, theme));
        let page = col()
            .key(PAGE)
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .border_sides([0.0, 0.0, 0.0, 1.0], color(theme.border))
            .scroll(ScrollSpec::default())
            .preserve_focus_on_press(true)
            .on_press(|s: &mut State, tx: &mut Tx| {
                let right = tx.mods().cmd;
                open(s, right, tx);
            })
            .child(
                col()
                    .w_full()
                    .px(metrics::SPACE_5)
                    .py(metrics::SPACE_4)
                    .children(
                        peek.excerpt
                            .as_ref()
                            .map(|excerpt| page(s, line, excerpt, theme)),
                    )
                    .children(peek.excerpt.is_none().then(|| {
                        text(
                            if peek
                                .search
                                .as_ref()
                                .is_some_and(|search| search.unavailable.contains(&line.source))
                            {
                                "Preview unavailable."
                            } else {
                                "Loading preview…"
                            },
                        )
                        .font(UI)
                        .color(muted)
                    })),
            );
        row().w_full().h(height).min_h(0.0).child(lines).child(page)
    } else {
        empty(s, height, theme)
    };
    let hint = |keys: &[&str], label: &str| hint(s, keys, label, theme, k);
    let footer = if peek.chosen().is_some() {
        hint_bar(theme)
            .child(hint(&["↑", "↓"], "Navigate"))
            .child(hint(&["↵"], "Open"))
            .children(s.can_split().then(|| hint(&["⌘", "↵"], "Open right")))
    } else {
        hint_bar(theme).child(scope(s, theme))
    };
    let footer = footer
        .child(spacer())
        .children(peek.incomplete.then(|| {
            text(ui::case(lower, "Some notes couldn’t be read"))
                .key("peek-incomplete")
                .font(small())
                .color(muted)
        }))
        .child(hint(&["esc"], "Close"));
    dialog(
        if searching {
            "Search workspace"
        } else {
            "Backlinks"
        },
        WIDTH,
        [search, body, footer],
        close,
        cx,
        theme,
        k,
        overlays,
    );
}

/// Why nothing opened, for a moment, at the bottom of the page.
fn notice(s: &State, cx: &Cx<State>, message: &str, theme: &Colors, k: &Kit) -> El {
    let k = &ui::toast_kit(k, theme);
    let message = ui::case(s.ui.prefs.lowercase_ui, message);
    let surface = k.elevate(
        row()
            .center_y()
            .gap(metrics::SPACE_2)
            .px(metrics::SPACE_3)
            .py(metrics::SPACE_2)
            .radius(metrics::RADIUS_POPOVER)
            .fill(k.c.layer_01)
            .child(
                icon(&icons::LINK, metrics::ICON_SIZE)
                    .color(k.c.icon_muted)
                    .a11y_hidden(),
            )
            .child(text(message.clone()).font(UI).color(k.c.text_base)),
        &k.elevation.floating,
    );
    let toast = Toast::new("peek-notice")
        .content(surface)
        .label(message)
        .build()
        .transition(Transition::move_edge(rune::Edge::Bottom))
        .motion(rune::Spring::new(0.28, 0.0));
    crate::remote::under_page(s, cx, toast, k)
}

/// The peek over a small workspace with the sidebar closed.
pub fn scene(s: &mut State) {
    s.workspace_scene(false);
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        return;
    };
    let image = r##"<svg xmlns="http://www.w3.org/2000/svg" width="280" height="80"><rect width="280" height="80" rx="8" fill="#8caaee"/></svg>"##;
    let _ = std::fs::write(root.join("sample.svg"), image);
    for (path, text) in [
        (
            "Carding everything.md",
            "# Biology\n\n- manatees\n- octopuses\n\n### Vitamins\n\n- Vitamin A\n- Vitamin C\n\n# Chemistry\n\n- methane\n- Haber-Bosch\n\n## Elements\n\n- hydrogen\n- mercury, from the [[Reading list]]\n- lithium, also [on the list](/Reading%20list.md)\n- sodium, where $e^{i\\pi} + 1 = 0$\n- **magnesium**, see [[Reading list|my reading]]\n\n| Symbol | Name |\n| :--- | :--- |\n| Hg | Mercury |\n| Li | Lithium |\n\n$$\n\\int_{-\\infty}^{\\infty} e^{-x^2}\\,dx = \\sqrt{\\pi}\n$$\n\n![Sample card](sample.svg)\n\n## Groups\n\n- aldehydes\n- ketones\n\n> [!tip] Remember\n> Ten cards a day is plenty.\n\n## Physical chemistry\n\n- critical point\n- triple point\n- phase diagrams\n",
        ),
        (
            "Journal/2026-12-19.md",
            "# Friday\n\nSlow morning. Walked to the library before it opened and sat on the steps with the paper until someone let me in, which is when I remembered that [[Reading list]] still had *A Pattern Language* near the top, unread since spring.\n\n- [ ] Renew the card\n- [x] Return the atlas\n",
        ),
    ] {
        let _ = std::fs::write(root.join(path), text);
    }
    s.rescan();
    let _ = s.open_file(&root.join("Reading list.md"));
    s.sidebar = false;
    s.peek = Peek {
        target: s.active_relative(),
        ..Peek::default()
    };
}

/// Use the same worker, match selection and scrolling as a typed search.
pub fn search_scene(s: &mut State, query: &str) {
    scene(s);
    let Some(ws) = &s.workspace else { return };
    s.peek = Peek::workspace(ws.root.clone(), query, 0.0);
}

pub fn empty_backlinks_scene(s: &mut State) {
    s.workspace_scene(false);
    s.sidebar = false;
    s.peek = Peek {
        target: s.active_relative(),
        ..Peek::default()
    };
}
