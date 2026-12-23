//! The workspace search sidebar. Searches run off the UI thread over the current file list and
//! snapshots of unsaved text. A cancelled job finishes before a replacement starts.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Cursor, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
    mpsc::{self, Receiver, TryRecvError},
};

use hibi_lezer_md::Parser;
use hibi_theme::{Colors, metrics, type_scale};
use rune::{
    El, Family, Key, KeyEvent, Mods, ScrollSpec, TextEdit, TextHighlight, TextStyle, Tx, col, icon,
    row, text,
};
use rune_kit::{Kit, TextInput, glyphs, shell::SidebarRow};
use unicode_normalization::UnicodeNormalization;

use super::{SELECTION, View, message};
use crate::session::{Origin, State};
use crate::{UI, color, icons, ui};

const QUERY: &str = "workspace-search-query";
const RESULTS: &str = "workspace-search-results";
const DEBOUNCE: f64 = 0.06;
const SEARCH_WAKE: rune::WakeKey = rune::WakeKey::new(0x4849_4254);
const LINE_NUMBER: TextStyle =
    TextStyle::new(type_scale::XS, 400.0).family(Family::Named(type_scale::FONT_MONO));
const MAX_HITS: usize = 500;
const MAX_LINE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Default)]
pub struct Search {
    edit: TextEdit,
    other_query: TextEdit,
    tags: bool,
    due: Option<f64>,
    job: Option<Job>,
    results: Results,
    collapsed: HashSet<String>,
    selected: Option<(String, usize)>,
}

struct Job {
    cancelled: Arc<AtomicBool>,
    result: Receiver<Results>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Job {
    fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }
}

#[derive(Default)]
struct Results {
    files: Vec<FileHits>,
    tags: BTreeMap<String, usize>,
    count: usize,
    incomplete: bool,
}

struct FileHits {
    path: String,
    lines: Vec<Hit>,
}

struct Hit {
    line: usize,
    snippet: String,
    mark: Range<usize>,
}

impl Search {
    /// Searches again, because the query or a note changed. The old results stay until the new
    /// ones arrive, so the list doesn't blink with every autosave.
    pub fn invalidate(&mut self) {
        if let Some(job) = &self.job {
            job.cancel();
        }
        self.selected = None;
        // Nothing runs until the view shows: `poll` waits for that.
        self.due = (self.tags || !self.edit.text.trim().is_empty()).then_some(0.0);
    }

    pub fn workspace_changed(&mut self) {
        self.collapsed.clear();
        self.results = Results::default();
        self.invalidate();
    }

    pub fn edited(&mut self, now: f64) {
        self.invalidate();
        if self.due.is_some() {
            self.due = Some(now + DEBOUNCE);
        }
    }

    fn searching(&self) -> bool {
        self.due.is_some() || self.job.is_some()
    }
}

fn changed(s: &mut State, tx: &mut Tx) {
    let search = &mut s.search;
    search.edited(tx.clock());
    if s.workspace.is_some() && (search.tags || !search.edit.text.trim().is_empty()) {
        tx.scroll_to_instant(RESULTS, 0.0, 0.0);
    } else {
        search.results = Results::default();
        search.due = None;
    }
}

/// The view was just shown, by its button or ⌘⇧F: search afresh and take the keyboard.
pub(super) fn shown(s: &mut State, tags: bool, tx: &mut Tx) {
    if s.search.tags != tags {
        std::mem::swap(&mut s.search.edit, &mut s.search.other_query);
        s.search.tags = tags;
        s.search.workspace_changed();
    }
    s.search.invalidate();
    let end = s.search.edit.text.len();
    s.search.edit.set_selection(0, end);
    tx.focus_when_shown(QUERY, false);
}

pub(super) fn select_tag(s: &mut State, tag: &str, tx: &mut Tx) {
    s.search.edit.replace_text(tag);
    s.search.results = Results::default();
    changed(s, tx);
}

fn clear(s: &mut State, tx: &mut Tx) {
    s.search.edit.replace_text("");
    changed(s, tx);
    tx.focus(QUERY, false);
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let visible = s.showing(View::Search) || s.showing(View::Tags);
    let search = &mut s.search;
    if let Some(job) = &search.job {
        if !visible {
            job.cancel();
            search.due = Some(0.0);
        }
        let result = match job.result.try_recv() {
            Ok(results) => results,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Results {
                incomplete: true,
                ..Results::default()
            },
        };
        let cancelled = job.cancelled.load(Relaxed);
        search.job = None;
        if !cancelled {
            search.results = result;
            return true;
        }
    }
    if !visible {
        return false;
    }
    if let Some(due) = search.due {
        if due > now {
            tx.wake_at_key(SEARCH_WAKE, due);
            return false;
        }
        search.due = None;
        let needle = search.edit.text.trim();
        if let Some(ws) = &s.workspace
            && (search.tags || !needle.is_empty())
        {
            let query = if search.tags {
                Query::Tag(tag_key(needle))
            } else {
                Query::Text(fold(needle))
            };
            let root = ws.root.clone();
            let files = s.workspace_files();
            let drafts = drafts(s, &root);
            let wake = s.waker.clone();
            let (send, result) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let stop = Arc::clone(&cancelled);
            std::thread::spawn(move || {
                let results = find(&root, files, drafts, &query, &stop);
                if send.send(results).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            });
            s.search.job = Some(Job { cancelled, result });
        }
        return true;
    }
    false
}

fn drafts(s: &State, root: &Path) -> HashMap<PathBuf, String> {
    s.notes
        .iter()
        .filter_map(|note| match &note.origin {
            Origin::File(path) if path.starts_with(root) && note.changed() => {
                Some((path.clone(), note.edit.text.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Revalidate entries at use time in case a file or parent has since been replaced.
fn checked_file(root: &Path, path: &str) -> io::Result<PathBuf> {
    let expected = root.join(path);
    let actual = expected.canonicalize()?;
    if actual != expected || !actual.starts_with(root) || !actual.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "The workspace file is no longer available.",
        ));
    }
    Ok(actual)
}

fn fold_char(c: char) -> char {
    if c == 'ς' { 'σ' } else { c }
}

fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.chars()
        .flat_map(char::to_lowercase)
        .map(fold_char)
        .collect()
}

fn match_range(line: &str, needle: &str) -> Option<Range<usize>> {
    let start = fold(line).find(needle)?;
    let end = start + needle.len();
    if line.is_ascii() {
        return Some(start..end);
    }
    // A lowercase character can take a different number of bytes, or become two characters.
    let mut folded = 0;
    let mut raw_start = None;
    for (at, c) in line.char_indices() {
        folded += c
            .to_lowercase()
            .map(fold_char)
            .map(char::len_utf8)
            .sum::<usize>();
        if folded > start {
            raw_start.get_or_insert(at);
        }
        if folded >= end {
            return Some(raw_start?..at + c.len_utf8());
        }
    }
    None
}

fn snippet(line: &str, found: Range<usize>, number: usize) -> Hit {
    let start = line[..found.start]
        .char_indices()
        .rev()
        .nth(11)
        .map_or(0, |(i, _)| i);
    let end = line[start..]
        .char_indices()
        .nth(160)
        .map_or(line.len(), |(i, _)| start + i);
    let mut snippet = String::new();
    if start > 0 {
        snippet.push('…');
    }
    let prefix = snippet.len();
    snippet.push_str(&line[start..end]);
    if end < line.len() {
        snippet.push('…');
    }
    Hit {
        line: number,
        snippet,
        mark: (prefix + found.start - start)..(prefix + found.end.min(end) - start),
    }
}

enum Query {
    Text(String),
    Tag(String),
}

fn tag_key(tag: &str) -> String {
    fold(&tag.trim_start_matches('#').nfc().collect::<String>())
}

fn find(
    root: &Path,
    files: Vec<String>,
    mut drafts: HashMap<PathBuf, String>,
    query: &Query,
    cancelled: &AtomicBool,
) -> Results {
    let mut results = Results::default();
    let parser = if matches!(query, Query::Tag(_)) {
        match Parser::new() {
            Ok(parser) => Some(parser),
            Err(_) => {
                return Results {
                    incomplete: true,
                    ..results
                };
            }
        }
    } else {
        None
    };
    for path in files {
        if cancelled.load(Relaxed) {
            break;
        }
        if matches!(query, Query::Tag(_))
            && !Path::new(&path)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
        {
            continue;
        }
        let limit = MAX_HITS - results.count;
        let matches = checked_file(root, &path).and_then(|full| {
            let draft = drafts.remove(&full);
            if let (Query::Tag(tag), Some(parser)) = (query, &parser) {
                let text = match draft {
                    Some(draft) => draft,
                    None => {
                        let mut text = String::new();
                        File::open(full)?
                            .take(MAX_LINE_BYTES + 1)
                            .read_to_string(&mut text)?;
                        text
                    }
                };
                if text.len() as u64 > MAX_LINE_BYTES {
                    return Err(io::Error::other(
                        "The note is too large to search for tags.",
                    ));
                }
                return tag_lines(parser, &text, tag, limit, &mut results.tags);
            }
            let Query::Text(needle) = query else {
                unreachable!("tag searches have a parser")
            };
            match draft {
                Some(draft) => find_lines(Cursor::new(draft), needle, limit, cancelled),
                None => find_lines(BufReader::new(File::open(full)?), needle, limit, cancelled),
            }
        });
        match matches {
            Ok((lines, more)) => {
                if !lines.is_empty() {
                    results.count += lines.len();
                    results.files.push(FileHits { path, lines });
                }
                if more {
                    results.incomplete = true;
                    if matches!(query, Query::Text(_)) {
                        break;
                    }
                }
            }
            Err(err) => {
                results.incomplete |= !matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                )
            }
        }
    }
    results
}

fn tag_lines(
    parser: &Parser,
    text: &str,
    tag: &str,
    limit: usize,
    inventory: &mut BTreeMap<String, usize>,
) -> io::Result<(Vec<Hit>, bool)> {
    let mut hits = Vec::new();
    if !text.contains('#') && !text.starts_with("---") && !text.starts_with("\u{feff}---") {
        return Ok((hits, false));
    }
    let nodes = parser.parse(text).map_err(io::Error::other)?;
    let end = crate::frontmatter::end(&nodes);
    let mut tags = Vec::new();
    if let Some(yaml) = crate::frontmatter_panel::yaml_range(text, end) {
        let raw = &text[yaml.clone()];
        let mut starts = vec![0];
        starts.extend(raw.match_indices('\n').map(|(at, _)| at + 1));
        for (tag, row) in parser.property_tags(raw).map_err(io::Error::other)? {
            if let Some(&start) = starts.get(row) {
                let end = starts.get(row + 1).map_or(raw.len(), |&next| next - 1);
                let line = raw[start..end].trim_end_matches('\r');
                let mark = line
                    .find(&tag)
                    .map_or(0..line.len(), |at| at..at + tag.len());
                tags.push((
                    tag_key(&tag),
                    (yaml.start + start + mark.start)..(yaml.start + start + mark.end),
                ));
            }
        }
    }
    tags.extend(
        nodes
            .into_iter()
            .filter(|node| node.kind == "Hashtag")
            .map(|node| (tag_key(&text[node.from..node.to]), node.from..node.to)),
    );
    tags.sort_by_key(|(_, range)| range.start);

    let mut starts = text.match_indices('\n').map(|(at, _)| at + 1).peekable();
    let (mut line, mut start) = (1, 0);
    let mut seen = HashSet::new();
    let mut more = false;
    for (key, range) in tags {
        if seen.insert(key.clone()) {
            if let Some(count) = inventory.get_mut(&key) {
                *count += 1;
            } else if inventory.len() < 10_000 {
                inventory.insert(key.clone(), 1);
            } else {
                more = true;
            }
        }
        if key != tag {
            continue;
        }
        while starts.peek().is_some_and(|&next| next <= range.start) {
            start = starts.next().unwrap();
            line += 1;
        }
        if hits.last().is_some_and(|hit: &Hit| hit.line == line) {
            continue;
        }
        if hits.len() == limit {
            more = true;
            continue;
        }
        let end = starts.peek().map_or(text.len(), |&next| next - 1);
        let raw = text[start..end].trim_end_matches('\r');
        hits.push(snippet(raw, range.start - start..range.end - start, line));
    }
    Ok((hits, more))
}

fn find_lines(
    mut source: impl BufRead,
    needle: &str,
    limit: usize,
    cancelled: &AtomicBool,
) -> io::Result<(Vec<Hit>, bool)> {
    let mut hits = Vec::new();
    let mut buffer = String::new();
    let mut number = 0;
    while !cancelled.load(Relaxed)
        && source
            .by_ref()
            .take(MAX_LINE_BYTES + 1)
            .read_line(&mut buffer)?
            > 0
    {
        if buffer.len() as u64 > MAX_LINE_BYTES {
            return Err(io::Error::other(
                "The file contains a line that is too large to search.",
            ));
        }
        number += 1;
        let line = buffer.strip_suffix('\n').map_or(buffer.as_str(), |line| {
            line.strip_suffix('\r').unwrap_or(line)
        });
        if let Some(found) = match_range(line, needle) {
            if hits.len() == limit {
                return Ok((hits, true));
            }
            hits.push(snippet(line, found, number));
        }
        buffer.clear();
    }
    Ok((hits, false))
}

fn activate(s: &mut State, path: &str, line: usize, tx: &mut Tx) {
    if !s
        .search
        .results
        .files
        .iter()
        .any(|file| file.path == path && file.lines.iter().any(|hit| hit.line == line))
    {
        return;
    }
    // ⌘-click lines the file up without leaving the one on screen.
    if tx.mods().cmd {
        open_behind(s, path, line);
        return;
    }
    s.jump(|s| s.open_workspace_file(path, tx));
    if s.error.is_some() {
        s.search.invalidate();
        return;
    }
    if let Some(i) = s.active_note() {
        caret_to(s, i, line);
    }
    s.search.selected = Some((path.into(), line));
    s.focus_active(tx);
    tx.focus_when_shown(s.editor(), false);
}

fn caret_to(s: &mut State, i: usize, line: usize) {
    let edit = &mut s.notes[i].edit;
    let offset = if line == 1 {
        0
    } else {
        edit.text
            .match_indices('\n')
            .take(line - 1)
            .last()
            .map_or(0, |(at, _)| at + 1)
    };
    edit.set_caret(offset);
}

/// Opens the hit's file behind the one on screen, to show the hit when its tab is chosen.
fn open_behind(s: &mut State, path: &str, line: usize) {
    s.search.selected = Some((path.into(), line));
    s.open_behind(path);
    let Some(file) = s.workspace.as_ref().map(|ws| ws.root.join(path)) else {
        return;
    };
    let found = s
        .notes
        .iter()
        .position(|note| matches!(&note.origin, crate::session::Origin::File(p) if *p == file));
    // The note on screen stays where it is.
    if let Some(i) = found.filter(|&i| s.active_note() != Some(i)) {
        caret_to(s, i, line);
        s.notes[i].to_caret = true;
    }
}

fn row_key(path: &str, line: usize) -> String {
    format!("workspace-hit:{path}:{line}")
}

fn on_key(s: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    let search = &mut s.search;
    if search.edit.is_composing() || key.mods != Mods::NONE {
        return false;
    }
    match key.key {
        Key::Escape => {
            if search.edit.text.is_empty() {
                super::show(s, View::Workspace, tx);
                s.focus_active(tx);
            } else {
                clear(s, tx);
            }
        }
        Key::Enter => {
            if let Some((path, line)) = search.selected.clone() {
                activate(s, &path, line, tx);
            } else if !search.edit.text.trim().is_empty() {
                search.invalidate();
            }
        }
        Key::Up | Key::Down => {
            let visible: Vec<_> = search
                .results
                .files
                .iter()
                .filter(|file| !search.collapsed.contains(&file.path))
                .flat_map(|file| file.lines.iter().map(|hit| (&file.path, hit.line)))
                .collect();
            if !visible.is_empty() {
                let len = visible.len();
                let selected = search
                    .selected
                    .as_ref()
                    .and_then(|(path, line)| visible.iter().position(|hit| hit == &(path, *line)));
                let next = match (key.key == Key::Down, selected) {
                    (true, Some(i)) => (i + 1) % len,
                    (false, Some(i)) => (i + len - 1) % len,
                    (true, None) => 0,
                    (false, None) => len - 1,
                };
                let (path, line) = visible[next];
                search.selected = Some((path.clone(), line));
                tx.scroll_into_view_in(RESULTS, row_key(path, line));
            }
        }
        _ => return false,
    }
    true
}

fn toggle_file(s: &mut State, path: &str) {
    let search = &mut s.search;
    if !search.collapsed.remove(path) {
        search.collapsed.insert(path.into());
        if search.selected.as_ref().is_some_and(|(p, _)| p == path) {
            search.selected = None;
        }
    }
}

fn file_rows(search: &Search, file: &FileHits, hide_md: bool, theme: &Colors, k: &Kit) -> El {
    let path = &file.path;
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let name = crate::ui::display_name(name, hide_md);
    let collapsed = search.collapsed.contains(path);
    let chevron = if collapsed {
        &glyphs::CHEVRON_RIGHT
    } else {
        &glyphs::CHEVRON_DOWN
    };
    let count = file.lines.len();
    let mut heading = SidebarRow::new(name)
        .avatar(icon(chevron, metrics::ICON_SIZE).color(k.c.icon_muted))
        .title_style(TextStyle {
            weight: 500.0,
            ..UI
        })
        .height(metrics::SIDEBAR_ROW_HEIGHT)
        .detail(count.to_string())
        .on_select({
            let path = path.clone();
            move |s: &mut State, _| toggle_file(s, &path)
        });
    if !dir.is_empty() {
        heading = heading
            .subtitle(dir)
            .height(metrics::SIDEBAR_SECTION_HEIGHT);
    }
    let mut group = col()
        .key(format!("workspace-search-group:{path}"))
        .w_full()
        .child(
            heading
                .build(k)
                .key(format!("workspace-search-file:{path}"))
                .radius(0.0)
                .pl(metrics::SPACE_2)
                .pr(metrics::SPACE_3)
                .expanded(!collapsed)
                .help(path.clone())
                .description(format!(
                    "{count} {}",
                    if count == 1 { "match" } else { "matches" }
                )),
        );
    if !collapsed {
        for hit in &file.lines {
            let line = hit.line;
            let selected = search
                .selected
                .as_ref()
                .is_some_and(|(p, l)| p == path && *l == line);
            let item = SidebarRow::new(&hit.snippet)
                .avatar(
                    text(line.to_string())
                        .font(LINE_NUMBER)
                        .color(k.c.text_muted),
                )
                .title_style(UI)
                .height(metrics::SIDEBAR_ROW_HEIGHT)
                .depth(1)
                .selected(selected)
                .on_select({
                    let path = path.clone();
                    move |s: &mut State, tx| activate(s, &path, line, tx)
                })
                .build(k)
                .on_middle_press({
                    let path = path.clone();
                    move |s: &mut State, _: &mut Tx| open_behind(s, &path, line)
                })
                .key(row_key(path, line))
                .radius(0.0)
                .description(format!("Line {line}"))
                .highlight_texts(|label| {
                    (label == hit.snippet).then(|| {
                        TextHighlight::new(hit.mark.clone(), color(theme.selection))
                            .color(color(theme.selection_ink))
                    })
                });
            group = group.child(if selected {
                ui::selected(item, SELECTION, color(theme.active), 0.0)
            } else {
                item
            });
        }
    }
    group
}

pub(super) fn view(s: &State, theme: &Colors, k: &Kit) -> El {
    let search = &s.search;
    let hide_md = s.ui.prefs.hide_md_extensions;
    let query = search.edit.text.trim();
    let has_workspace = s.workspace.is_some();
    let (label, placeholder, instruction) = if search.tags {
        ("Filter tags", "Filter tags…", "No tags in this workspace.")
    } else {
        (
            "Search workspace",
            "Search in workspace…",
            "Type to find text across all notes.",
        )
    };
    let mut input = TextInput::new(&search.edit)
        .label(label)
        .placeholder(placeholder)
        .width(None)
        .max_len(256 * 1024)
        .autocorrect(false)
        .select_all_on_focus(true)
        .on_edit(|s: &mut State| &mut s.search.edit)
        .on_change(changed)
        .on_key_preview(on_key);
    if !search.edit.text.is_empty() {
        input = input
            .clear_button()
            .clear_button_label("Clear search")
            .on_action(clear);
    }
    let mut result = col()
        .key(RESULTS)
        .label("Search results")
        .role("list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default());
    if !has_workspace {
        result = result.child(message(
            &icons::SEARCH,
            "No workspace open",
            "Open a workspace folder to search its notes.",
            k,
        ));
    } else if search.tags {
        let filter = tag_key(query);
        let tags = search
            .results
            .tags
            .iter()
            .filter(|(tag, _)| tag.contains(&filter));
        for (tag, count) in tags.take(MAX_HITS) {
            result = result.child(
                SidebarRow::new(format!("#{tag}"))
                    .detail(count.to_string())
                    .height(metrics::SIDEBAR_ROW_HEIGHT)
                    .on_select({
                        let tag = format!("#{tag}");
                        move |s: &mut State, tx| select_tag(s, &tag, tx)
                    })
                    .build(k)
                    .key(format!("workspace-tag:{tag}"))
                    .description(format!("Used in {count} files"))
                    .radius(0.0),
            );
        }
        if !search.searching() && !search.results.tags.keys().any(|tag| tag.contains(&filter)) {
            result = result.child(message(
                &icons::SEARCH,
                if query.is_empty() {
                    instruction
                } else {
                    "No tags match"
                },
                "Tags begin with # in a note.",
                k,
            ));
        }
        result = result.children(
            search
                .results
                .files
                .iter()
                .map(|file| file_rows(search, file, hide_md, theme, k)),
        );
    } else if query.is_empty() {
        result = result.child(message(&icons::SEARCH, label, instruction, k));
    } else if !search.searching() && search.results.files.is_empty() {
        result = result.child(message(
            &icons::SEARCH,
            "No matches found",
            "Try a different search term.",
            k,
        ));
    } else {
        result = result.children(
            search
                .results
                .files
                .iter()
                .map(|file| file_rows(search, file, hide_md, theme, k)),
        );
    }

    let mut view = col().w_full().grow(1.0).min_h(0.0).child(
        row()
            .w_full()
            .px(metrics::SPACE_3)
            .pb(metrics::SPACE_2)
            .child(input.build(k).key(QUERY)),
    );
    if has_workspace && (search.tags || !query.is_empty()) {
        let status = if search.searching() {
            "Searching…".into()
        } else if search.tags && query.is_empty() {
            let count = search.results.tags.len();
            format!("{count} {}", if count == 1 { "tag" } else { "tags" })
        } else if search.tags && search.results.count == 0 {
            let filter = tag_key(query);
            let count = search
                .results
                .tags
                .keys()
                .filter(|tag| tag.contains(&filter))
                .count();
            format!("{count} {}", if count == 1 { "tag" } else { "tags" })
        } else {
            let matches = search.results.count;
            let files = search.results.files.len();
            let m = if matches == 1 { "match" } else { "matches" };
            let f = if files == 1 { "file" } else { "files" };
            let suffix = if search.results.incomplete {
                " · Incomplete"
            } else {
                ""
            };
            format!("{matches} {m} in {files} {f}{suffix}")
        };
        view = view.child(
            super::note(status, k)
                .key("workspace-search-status")
                .role("status"),
        );
    }
    view.child(result)
}

pub fn scene(s: &mut State) {
    s.workspace_scene(false);
    let Some(ws) = &s.workspace else { return };
    s.view = View::Search;
    s.search.edit.replace_text("the");
    s.search.results = find(
        &ws.root,
        s.workspace_files(),
        HashMap::new(),
        &Query::Text("the".into()),
        &AtomicBool::new(false),
    );
}

pub fn tags_scene(s: &mut State) {
    s.workspace_scene(false);
    let Some(index) = s.active_note() else { return };
    let note = &mut s.notes[index];
    note.edit
        .replace_text("# Roadmap\n\nCollect #ideas/native for the next release.");
    note.reparse(&s.parser);
    let Some(ws) = &s.workspace else { return };
    s.view = View::Tags;
    s.search.tags = true;
    s.search.edit.replace_text("#ideas/native");
    s.search.results = find(
        &ws.root,
        s.workspace_files(),
        drafts(s, &ws.root),
        &Query::Tag("ideas/native".into()),
        &AtomicBool::new(false),
    );
}
