//! Quick open and the command palette: one centered overlay with a query field and ranked rows.
//!
//! The Electron reference is `src/renderer/src/{PaletteFrame,FileFinder,CommandPalette}.tsx` and the
//! `.command-*` rules in `styles.css`. Ranking is `hibi_semantics::fuzzy`, a port of Hibi's matcher.

use std::collections::HashMap;
use std::ops::Range;

use hibi_semantics::fuzzy::{Match, Target, fuzzy_match, rank_targets, utf16_to_byte_ranges};
use hibi_theme::{Colors, metrics, type_scale};
use hibi_workspace::daily::{Date, Layout, label, quick_open_days};
use rune::{
    Cx, El, Icon, Key, KeyEvent, ScrollSpec, Span, TextEdit, TextStyle, Tx, col, el, icon, rich,
    row, spacer, text, text_input,
};
use rune_kit::{IconButton, IconButtonVariant, Keybind, Kit, headless};

use crate::session::{Origin, State, Tab};
use crate::workspace::relative;
use crate::{SANS, UI, color, commands, icons, ui};

const QUERY: &str = "palette-query";
const RESULTS: &str = "palette-results";
const MAX_FILE_RESULTS: usize = 60;
const WIDTH: f32 = 560.0;
const LIST_HEIGHT: f32 = 368.0;
const ROW_HEIGHT: f32 = 38.0;
/// Two-line quick-open row (`py(7) * 2 + lh(20) + lh(16)`).
const TWO_LINE_HEIGHT: f32 = 50.0;
/// `.command-search` padding in Electron: 12px 14px.
const SEARCH_PAD: (f32, f32) = (12.0, 14.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    QuickOpen,
    Commands,
    /// Which recipe an action runs in this workspace.
    Recipe(crate::justfile::Action),
}

/// One quick-open candidate.
#[derive(Clone, Debug)]
pub struct Item {
    /// Slash-separated; the last component is the file name.
    pub path: String,
    /// Whether the file is open in a tab, which ranks it higher and tags the row.
    pub open: bool,
    /// How recently the file was used, 0 being the latest.
    pub recent: Option<u32>,
    pub source: Source,
}

/// What choosing a quick-open row opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A file in the workspace, by its slash-separated path from the workspace root.
    File(String),
    /// A session note outside the workspace: a draft, a sample or a file opened with ⌘O.
    Note(usize),
}

/// The files quick open searches: every note in the workspace, then session notes outside it.
pub fn quick_open_items(s: &State) -> Vec<Item> {
    let root = s.workspace.as_ref().map(|ws| ws.root.as_path());
    let in_workspace = |i: usize| match (&s.notes[i].origin, root) {
        (Origin::File(path), Some(root)) => path.starts_with(root),
        _ => false,
    };
    // The first tab of each workspace file.
    let mut tab_of: HashMap<String, Tab> = HashMap::new();
    for &tab in &s.tabs {
        if let Some((path, root)) = s.tab_path(tab).zip(root)
            && let Some(rel) = relative(root, &path)
        {
            tab_of.entry(rel).or_insert(tab);
        }
    }
    let ranks = s.used_ranks();
    // The tab on screen isn't somewhere to go, so the one before it comes first.
    let recent = |tab: Tab| {
        ranks
            .get(&tab)
            .filter(|_| s.active != Some(tab))
            .map(|&rank| rank as u32)
    };
    let files = s.listed_files().into_iter().map(|rel| {
        let tab = tab_of.get(&rel).copied();
        Item {
            open: tab.is_some(),
            recent: tab.and_then(recent),
            source: Source::File(rel.clone()),
            path: rel,
        }
    });
    let notes = (0..s.notes.len())
        .filter(|&i| !in_workspace(i))
        .map(|i| Item {
            path: s.notes[i].title.clone(),
            open: s.tabs.contains(&Tab::Note(i)),
            recent: s
                .tabs
                .contains(&Tab::Note(i))
                .then(|| recent(Tab::Note(i)))
                .flatten(),
            source: Source::Note(i),
        });
    files.chain(notes).collect()
}

/// Closes the tab of the selected quick-open row and leaves the palette up. Pinned tabs stay.
pub fn close_selected(s: &mut State, tx: &mut Tx) {
    let Some(at) = s.palette.selected else { return };
    let Some(Action::Open(item)) = s
        .palette
        .results
        .get(at)
        .map(|(i, _)| s.palette.entries[*i].action.clone())
    else {
        return;
    };
    let tab = s.tabs.iter().copied().find(|&tab| match &item.source {
        Source::Note(i) => tab == Tab::Note(*i),
        Source::File(rel) => s
            .workspace
            .as_ref()
            .is_some_and(|ws| s.tab_path(tab) == Some(ws.root.join(rel))),
    });
    let Some(tab) = tab.filter(|&tab| !s.is_pinned(tab)) else {
        return;
    };
    s.close_tabs(&[tab], tx);
    let query = s.palette.query.text.clone();
    show(s, Mode::QuickOpen);
    set_query(s, &query);
    s.palette.selected = s
        .palette
        .results
        .len()
        .checked_sub(1)
        .map(|last| at.min(last));
    tx.focus(QUERY, false);
}

/// Opens a chosen item in a tab, reusing a blank tab or an existing tab for the same file.
pub fn open_item(s: &mut State, item: &Item, tx: &mut Tx) {
    match &item.source {
        Source::File(rel) => s.open_workspace_file(rel, tx),
        Source::Note(i) => {
            s.open_note(*i);
            s.focus_active(tx);
        }
    }
}

#[derive(Clone)]
enum Action {
    Open(Item),
    /// A day's note, which may not exist yet.
    Day {
        date: Date,
        exists: bool,
        /// The phrase this row would complete, if the query hasn't named the date yet.
        completion: Option<String>,
    },
    /// An index into `commands::all()`.
    Run(usize),
    Recipe(crate::justfile::Action),
}

#[derive(Clone)]
struct Entry {
    /// What the matcher sees: a path for files, the label for commands.
    path: String,
    open: bool,
    recent: Option<u32>,
    action: Action,
}

pub struct Palette {
    mode: Option<Mode>,
    pub query: TextEdit,
    entries: Vec<Entry>,
    /// One for each entry but the days, which the query makes up.
    targets: Vec<Target>,
    results: Vec<(usize, Match)>,
    /// Today and where its workspace keeps daily notes, if it has them.
    days: Option<(Date, Layout)>,
    selected: Option<usize>,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            mode: None,
            query: TextEdit::new(""),
            entries: Vec::new(),
            targets: Vec::new(),
            results: Vec::new(),
            days: None,
            selected: None,
        }
    }
}

impl Palette {
    pub fn is_open(&self) -> bool {
        self.mode.is_some()
    }

    #[cfg(test)]
    pub fn mode(&self) -> Option<Mode> {
        self.mode
    }

    /// The ranked rows, best first: each row's path and its matched UTF-16 spans.
    #[cfg(test)]
    pub fn rows(&self) -> impl Iterator<Item = (&str, &Match)> {
        self.results
            .iter()
            .map(|(i, m)| (self.entries[*i].path.as_str(), m))
    }

    fn start(&mut self, mode: Mode, entries: Vec<Entry>) {
        self.mode = Some(mode);
        self.query = TextEdit::new("");
        self.targets = entries
            .iter()
            .map(|e| Target::new(&e.path).open_tab(e.open))
            .collect();
        self.entries = entries;
        self.refilter();
    }

    fn refilter(&mut self) {
        let query = self.query.text.as_str();
        self.results = match self.mode {
            // Commands keep their menu order until there is a query to rank by.
            Some(Mode::Commands | Mode::Recipe(_)) if query.trim().is_empty() => {
                (0..self.entries.len())
                    .filter_map(|i| Some((i, fuzzy_match("", &self.targets[i])?)))
                    .collect()
            }
            Some(Mode::Commands | Mode::Recipe(_)) => {
                rank_targets(query, &self.targets, usize::MAX)
            }
            _ => rank_targets(query, &self.targets, MAX_FILE_RESULTS),
        };
        // With nothing typed, open tabs lead in the order they were last used.
        if self.mode == Some(Mode::QuickOpen) && query.trim().is_empty() {
            let entries = &self.entries;
            self.results
                .sort_by_key(|(i, _)| entries[*i].recent.unwrap_or(u32::MAX));
        }
        self.find_days();
        // Enter can open a file or a resolved date immediately. A completion must be chosen.
        self.selected = self
            .results
            .first()
            .filter(|(i, _)| {
                !matches!(
                    self.entries[*i].action,
                    Action::Day {
                        completion: Some(_),
                        ..
                    }
                )
            })
            .map(|_| 0);
    }

    /// Puts a resolved day first. While the phrase is unfinished, exact file prefixes come first.
    fn find_days(&mut self) {
        /// More than this would bury the files.
        const MOST: usize = 3;
        self.entries.truncate(self.targets.len());
        let query = self.query.text.trim();
        let Some((today, layout)) = &self.days else {
            return;
        };
        if self.mode != Some(Mode::QuickOpen)
            || query.len() < 3
            || query.bytes().all(|b| b.is_ascii_digit())
        {
            return;
        }
        let mut named = quick_open_days(query, *today);
        let resolved = named
            .iter()
            .position(|(name, _)| name.eq_ignore_ascii_case(query));
        let at = if let Some(i) = resolved {
            named.swap(0, i);
            named.truncate(1);
            0
        } else {
            let query = query.to_lowercase();
            self.results
                .iter()
                .take_while(|(i, _)| {
                    let name = split_path(&self.entries[*i].path).1;
                    ui::display_name(name, true)
                        .to_lowercase()
                        .starts_with(&query)
                })
                .count()
        };
        for (offset, (name, date)) in named.into_iter().take(MOST).enumerate() {
            let path = layout.path(date);
            let exists = self.entries.iter().any(|entry| entry.path == path);
            self.results
                .insert(at + offset, (self.entries.len(), Match::default()));
            self.entries.push(Entry {
                path: label(date),
                open: false,
                recent: None,
                action: Action::Day {
                    date,
                    exists,
                    completion: resolved.is_none().then_some(name),
                },
            });
        }
    }

    fn step(&mut self, delta: isize) {
        let Some(last) = self.results.len().checked_sub(1) else {
            return;
        };
        let next = self.selected.map_or(if delta < 0 { last } else { 0 }, |i| {
            (i as isize + delta).rem_euclid(last as isize + 1) as usize
        });
        self.selected = Some(next);
    }
}

pub fn open(s: &mut State, mode: Mode, tx: &mut Tx) {
    if s.confirm_quit {
        return;
    }
    if s.palette.mode == Some(mode) {
        close(s, tx);
        return;
    }
    show(s, mode);
    tx.focus(QUERY, false);
}

/// Fills and shows the palette without moving focus, for `open` and for scenes.
pub fn show(s: &mut State, mode: Mode) {
    let entries = match mode {
        Mode::QuickOpen => quick_open_items(s)
            .into_iter()
            .map(|item| Entry {
                path: item.path.clone(),
                open: item.open,
                recent: item.recent,
                action: Action::Open(item),
            })
            .collect(),
        Mode::Commands => commands::all()
            .iter()
            .enumerate()
            .filter(|(_, c)| c.id != "palette")
            .filter(|(_, c)| c.enabled(crate::daily::enabled(s), crate::history::selected(s)))
            .filter(|(_, c)| c.id != crate::commands::RESTART || s.update.waiting())
            .map(|(i, c)| Entry {
                path: c.name.to_owned(),
                open: false,
                recent: None,
                action: Action::Run(i),
            })
            .collect(),
        Mode::Recipe(action) => {
            let root = s.workspace.as_ref().map(|ws| ws.root.clone());
            let mut recipes = root
                .map(|r| crate::justfile::recipes(&r))
                .unwrap_or_default();
            // The likely ones first. Choosing is still up to the person.
            if action == crate::justfile::Action::Export {
                recipes.sort_by_key(|r| !r.contains("pdf"));
            }
            recipes
                .into_iter()
                .map(|path| Entry {
                    path,
                    open: false,
                    recent: None,
                    action: Action::Recipe(action),
                })
                .collect()
        }
    };
    s.palette.days = crate::daily::enabled(s).then(|| (s.daily.today(), crate::daily::layout(s)));
    s.palette.start(mode, entries);
}

/// Types `query` into the open palette, as a scene or a test would.
pub fn set_query(s: &mut State, query: &str) {
    s.palette.query = TextEdit::new(query);
    s.palette.refilter();
}

pub fn date_scene(s: &mut State, query: &str) {
    crate::daily::scene(s);
    show(s, Mode::QuickOpen);
    set_query(s, query);
}

pub fn quick_open(s: &mut State, tx: &mut Tx) {
    open(s, Mode::QuickOpen, tx);
}

pub fn command_palette(s: &mut State, tx: &mut Tx) {
    open(s, Mode::Commands, tx);
}

/// Closes the palette and puts focus back where the person was typing.
pub fn close(s: &mut State, tx: &mut Tx) {
    s.palette.mode = None;
    s.focus_active(tx);
}

fn accept(s: &mut State, index: usize, right: bool, tx: &mut Tx) {
    let Some((name, action)) = s
        .palette
        .results
        .get(index)
        .map(|(i, _)| &s.palette.entries[*i])
        .map(|entry| (entry.path.clone(), entry.action.clone()))
    else {
        return;
    };
    close(s, tx);
    match action {
        Action::Open(item) if right => s.open_right(|s, tx| open_item(s, &item, tx), tx),
        Action::Open(item) => open_item(s, &item, tx),
        Action::Day { date, .. } if right => {
            s.open_right(|s, tx| crate::daily::open_day(s, date, tx), tx);
        }
        Action::Day { date, .. } => crate::daily::open_day(s, date, tx),
        Action::Run(i) => commands::all()[i].run_named(s, tx),
        Action::Recipe(action) => {
            let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
                return;
            };
            use crate::justfile::Action as Just;
            let saved = crate::settings::change(s, |prefs| {
                prefs.edit_workspace(&root, |w| match action {
                    Just::Build => w.build_recipe = Some(name.clone()),
                    Just::Export => w.export_recipe = Some(name.clone()),
                    Just::Clean => w.clean_recipe = Some(name.clone()),
                })
            });
            if saved {
                crate::justfile::run_recipe(s, root, name);
            } else {
                s.error = s.ui.error.take();
            }
        }
    }
}

fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Down => s.palette.step(1),
        Key::Up => s.palette.step(-1),
        Key::Home => s.palette.selected = (!s.palette.results.is_empty()).then_some(0),
        Key::End => s.palette.selected = s.palette.results.len().checked_sub(1),
        Key::Enter if event.mods.cmd => {
            if let Some(index) = s.palette.selected {
                accept(s, index, true, tx);
            }
            return true;
        }
        Key::Escape => {
            close(s, tx);
            return true;
        }
        _ => return false,
    }
    if let Some(index) = s.palette.selected {
        tx.scroll_into_view_in(RESULTS, row_key(index));
    }
    true
}

fn row_key(index: usize) -> String {
    format!("palette-row-{index}")
}

/// The matched ranges to mark in a row, as byte ranges of the file name and of the directory.
pub fn highlights(path: &str, m: &Match) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (dir, name) = split_path(path);
    let dir_units = dir.encode_utf16().count();
    let in_dir: Vec<_> = m
        .spans
        .iter()
        .filter(|&&(start, _)| start < dir_units)
        .map(|&(start, end)| (start, end.min(dir_units)))
        .collect();
    (
        utf16_to_byte_ranges(name, &m.name_spans),
        utf16_to_byte_ranges(dir, &in_dir),
    )
}

/// Electron shows the directory only when the path has a slash after its first character.
fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(slash) if slash > 0 => (&path[..slash], &path[slash + 1..]),
        Some(slash) => ("", &path[slash + 1..]),
        None => ("", path),
    }
}

pub fn marked(
    label: &str,
    marks: &[Range<usize>],
    style: TextStyle,
    ink: rune::Color,
    accent: rune::Color,
) -> El {
    let spans = marks
        .iter()
        .map(|r| {
            let mut span = Span::new(r.start, r.end).weight(600.0);
            span.color = Some(accent);
            span
        })
        .collect::<Vec<_>>();
    if spans.is_empty() {
        text(label.to_owned()).font(style).color(ink).truncate()
    } else {
        rich(label.to_owned(), spans)
            .font(style)
            .color(ink)
            .truncate()
    }
}

fn keycaps(keys: &[&str], k: &Kit) -> El {
    Keybind::new(keys).build(k)
}

/// The palette's icon for each command category (`categoryIcons` in `CommandPalette.tsx`).
fn category_icon(category: &str) -> &'static Icon {
    match category {
        "file" => &icons::FILE_TEXT,
        "edit" => &icons::SEARCH,
        "preferences" => &icons::SLIDERS,
        "appearance" => &icons::SUN,
        _ => &icons::LAYOUT,
    }
}

fn sentence_case(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

fn row_height(dir: &str) -> f32 {
    if dir.is_empty() {
        ROW_HEIGHT
    } else {
        TWO_LINE_HEIGHT
    }
}

fn result_row(s: &State, position: usize, theme: &Colors, k: &Kit) -> El {
    let palette = &s.palette;
    let (index, m) = &palette.results[position];
    let entry = &palette.entries[*index];
    let (dir, name) = split_path(&entry.path);
    let (name_marks, dir_marks) = highlights(&entry.path, m);
    let (ink, muted, accent) = (color(theme.ink), color(theme.muted), color(theme.accent));
    let small = TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(16.0);
    let selected = Some(position) == palette.selected;
    let lower = s.ui.prefs.lowercase_ui;
    let is_command = matches!(&entry.action, Action::Run(_));
    let shown_name = if is_command {
        ui::case(lower, name)
    } else {
        name.to_owned()
    };
    let glyph = match &entry.action {
        Action::Open(_) | Action::Day { .. } => icons::for_file(name),
        Action::Run(i) => category_icon(commands::all()[*i].category),
        Action::Recipe(_) => &icons::CODE,
    };

    let mut copy = col().grow(1.0).min_w(0.0).child(
        marked(&shown_name, &name_marks, UI.lh(20.0), ink, accent)
            .key(format!("palette-name-{position}")),
    );
    if !dir.is_empty() {
        copy = copy.child(
            marked(dir, &dir_marks, small, muted, accent).key(format!("palette-dir-{position}")),
        );
    }
    let accessible_name = match &entry.action {
        Action::Day {
            completion, exists, ..
        } => {
            let mut name = shown_name.clone();
            if let Some(phrase) = completion {
                name.push_str(", ");
                name.push_str(phrase);
            }
            if !exists {
                name.push_str(", create note");
            }
            name
        }
        _ => shown_name.clone(),
    };
    let mut line = row()
        .key(row_key(position))
        .role("option")
        .label(if dir.is_empty() {
            accessible_name
        } else {
            entry.path.clone()
        })
        .a11y_selected(selected)
        .w_full()
        .h(row_height(dir))
        .px(10.0)
        .py(7.0)
        .gap(10.0)
        .center_y()
        .radius(metrics::RADIUS_CONTROL)
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let right = tx.mods().cmd;
            accept(s, position, right, tx);
        })
        .on_pointer_move_local(move |s: &mut State, _, tx: &mut Tx| {
            if s.palette.selected == Some(position) {
                tx.live_only();
            } else {
                s.palette.selected = Some(position);
            }
        })
        .child(icon(glyph, metrics::ICON_SIZE).color(muted).a11y_hidden())
        .child(copy);
    match &entry.action {
        Action::Open(item) if item.open => {
            line = line.child(text(ui::case(lower, "Open")).font(small).color(muted));
        }
        Action::Run(i) => {
            let command = &commands::all()[i.to_owned()];
            line = line.child(
                text(ui::case(lower, sentence_case(command.category)))
                    .font(small)
                    .color(muted),
            );
            // The shortcut in effect, which the person may have changed in Settings.
            let caps = s.ui.keymap.keycaps(*i);
            if !caps.is_empty() {
                let caps: Vec<&str> = caps.iter().map(String::as_str).collect();
                line = line.child(keycaps(&caps, k));
            }
        }
        Action::Open(_) | Action::Recipe(_) => {}
        Action::Day {
            completion, exists, ..
        } => {
            if let Some(phrase) = completion {
                line = line.child(
                    text(ui::case(lower, phrase))
                        .font(small)
                        .color(muted)
                        .truncate(),
                );
            }
            if !exists {
                line = line.child(
                    icon(&icons::FILE_PLUS, metrics::ICON_SIZE)
                        .key(format!("palette-create-{position}"))
                        .color(muted)
                        .help("Create note")
                        .a11y_hidden(),
                );
            }
        }
    }
    line
}

fn search_row(s: &State, theme: &Colors, k: &Kit) -> El {
    let (label, placeholder, close_label) = match s.palette.mode {
        Some(Mode::Commands) => (
            "Search commands",
            "Search commands…",
            "Close command palette",
        ),
        Some(Mode::Recipe(_)) => ("Search recipes", "", "Close"),
        _ => ("Search files", "Open file…", "Close quick open"),
    };
    let lower = s.ui.prefs.lowercase_ui;
    let placeholder = match s.palette.mode {
        Some(Mode::Recipe(action)) => {
            use crate::justfile::Action as Just;
            let name = s.workspace.as_ref().map_or("", |ws| &ws.name);
            match action {
                Just::Build => format!("Which recipe builds {name}?"),
                Just::Export => format!("Which recipe exports {name}?"),
                Just::Clean => format!("Which recipe cleans {name}?"),
            }
        }
        _ => placeholder.to_owned(),
    };
    let field = query_field(&s.palette.query, label, ui::case(lower, placeholder), theme)
        .key(QUERY)
        .on_edit(|s: &mut State| &mut s.palette.query)
        .on_input_change(|s: &mut State, _| s.palette.refilter())
        .on_input_key(on_key)
        .on_submit(|s: &mut State, tx: &mut Tx| {
            if let Some(index) = s.palette.selected {
                accept(s, index, false, tx);
            }
        });
    search_bar(field, None, close_label, close, theme, k)
}

/// The field at the top of a palette, for the caller to key and wire up.
pub fn query_field(query: &TextEdit, label: &str, placeholder: String, theme: &Colors) -> El {
    text_input(
        query,
        TextStyle::new(type_scale::HEADING, 400.0)
            .family(SANS)
            .lh(26.0),
    )
    .label(label)
    .single_line()
    .grow(1.0)
    .color(color(theme.ink))
    .caret_color(color(theme.caret))
    .selection_color(color(theme.selection))
    .placeholder(placeholder, color(theme.muted))
}

/// The top row of a palette: its field, what the field found, and the way out.
pub fn search_bar(
    field: El,
    found: Option<El>,
    close_label: &'static str,
    close: fn(&mut State, &mut Tx),
    theme: &Colors,
    k: &Kit,
) -> El {
    let muted = color(theme.muted);
    row()
        .key("palette-search")
        .w_full()
        .px(SEARCH_PAD.1)
        .py(SEARCH_PAD.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], color(theme.border))
        .child(
            icon(&icons::SEARCH, metrics::ICON_SIZE)
                .color(muted)
                .a11y_hidden(),
        )
        .child(field)
        .children(found)
        .child(
            IconButton::new(k.glyph.close)
                .variant(IconButtonVariant::GhostMuted)
                .label(close_label)
                .build(k)
                .key("palette-close")
                .help("Close (Escape)")
                .preserve_focus_on_press(true)
                .on_press(close),
        )
}

/// What a key does, for the bar at the bottom of a palette.
pub fn hint(s: &State, keys: &[&str], label: &str, theme: &Colors, k: &Kit) -> El {
    let small = TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(16.0);
    row()
        .gap(metrics::SPACE_1)
        .center_y()
        .child(
            row()
                .gap(3.0)
                .children(keys.iter().map(|key| keycaps(&[*key], k))),
        )
        .child(
            text(ui::case(s.ui.prefs.lowercase_ui, label))
                .font(small)
                .color(color(theme.muted)),
        )
}

/// The bar at the bottom of a palette, to fill with [`hint`]s.
pub fn hint_bar(theme: &Colors) -> El {
    row()
        .key("palette-footer")
        .w_full()
        .px(SEARCH_PAD.1)
        .py(8.0)
        .gap(metrics::SPACE_4)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], color(theme.border))
}

fn footer(s: &State, theme: &Colors, k: &Kit) -> El {
    let hint = |keys: &[&str], label: &str| hint(s, keys, label, theme, k);
    hint_bar(theme)
        .child(hint(&["↑", "↓"], "Navigate"))
        .child(hint(
            &["↵"],
            if s.palette.mode == Some(Mode::Commands) {
                "Run"
            } else if matches!(s.palette.mode, Some(Mode::Recipe(_))) {
                "Run, and use from now on"
            } else {
                "Open"
            },
        ))
        .children(
            (s.palette.mode == Some(Mode::QuickOpen) && s.can_split())
                .then(|| hint(&["⌘", "↵"], "Open right")),
        )
        .child(spacer())
        .child(hint(&["esc"], "Close"))
}

/// Pushes the palette's scrim and panel into `overlays` while it is open.
pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    let Some(mode) = s.palette.mode else { return };
    let lower = s.ui.prefs.lowercase_ui;
    // Track the selected row's exact bounds inside `palette-list` so one persistent highlight
    // glides continuously like Electron's `.command-selection` instead of re-parenting per row.
    let mut y = metrics::MENU_PADDING;
    let mut marker: Option<(f32, f32)> = None;
    let mut list = col()
        .key("palette-list")
        .w_full()
        .padding(metrics::MENU_PADDING);
    for position in 0..s.palette.results.len() {
        let (index, _) = &s.palette.results[position];
        let (dir, _) = split_path(&s.palette.entries[*index].path);
        let h = row_height(dir);
        if Some(position) == s.palette.selected {
            marker = Some((y, h));
        }
        y += h;
        list = list.child(result_row(s, position, theme, k));
    }
    if let Some((top, height)) = marker {
        list = list.child(selection(top, height, theme));
    }
    let results = col()
        .key(RESULTS)
        .w_full()
        .max_h(LIST_HEIGHT)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .role("listbox")
        .label(if mode == Mode::Commands {
            "Commands"
        } else {
            "Files"
        })
        .child(list);

    let muted = color(theme.muted);
    let empty = s.palette.results.is_empty().then(|| {
        text(ui::case(
            lower,
            match mode {
                Mode::Commands => "No commands found.",
                Mode::Recipe(_) => "No recipes found.",
                Mode::QuickOpen if s.palette.entries.is_empty() => {
                    "Open a workspace to search files."
                }
                Mode::QuickOpen => "No files found.",
            },
        ))
        .font(UI)
        .color(muted)
        .key("palette-empty")
        .role("status")
        .px(16.0)
        .pt(8.0)
        .pb(16.0)
    });

    let parts = [Some(search_row(s, theme, k)), Some(results), empty];
    let parts = parts.into_iter().flatten().chain([footer(s, theme, k)]);
    let label = if mode == Mode::Commands {
        "Command palette"
    } else {
        "Quick open"
    };
    dialog(label, WIDTH, parts, close, cx, theme, k, overlays);
}

/// The highlight behind the selected row of a palette's list, `top` points down it.
pub fn selection(top: f32, height: f32, theme: &Colors) -> El {
    el().key("palette-selection")
        .pin(
            Some(metrics::MENU_PADDING),
            Some(top),
            Some(metrics::MENU_PADDING),
            None,
        )
        .h(height)
        .paint_order(-1)
        .radius(metrics::RADIUS_CONTROL)
        .fill(color(theme.active))
        .frame_motion(ui::glide())
        .a11y_hidden()
        .inert()
}

/// Puts a palette over the window, its `parts` stacked in a panel up to `width` wide.
#[allow(clippy::too_many_arguments)]
pub fn dialog(
    label: &'static str,
    width: f32,
    parts: impl IntoIterator<Item = El>,
    close: fn(&mut State, &mut Tx),
    cx: &Cx<State>,
    theme: &Colors,
    k: &Kit,
    overlays: &mut Vec<El>,
) {
    // Electron anchors the palette at max(48px, 12vh) from the top, so the field stays put as the
    // list grows and shrinks.
    let top = (cx.window_size().1 * 0.12).max(48.0);
    let panel = panel(width, parts, theme, k);
    place(label, top, panel, close, k, overlays);
}

/// [`dialog`] for a panel of a fixed `height`, centered in the window.
#[allow(clippy::too_many_arguments)]
pub fn tall_dialog(
    label: &'static str,
    width: f32,
    height: f32,
    parts: impl IntoIterator<Item = El>,
    close: fn(&mut State, &mut Tx),
    cx: &Cx<State>,
    theme: &Colors,
    k: &Kit,
    overlays: &mut Vec<El>,
) {
    let top = ((cx.window_size().1 - height) / 2.0).max(0.0).round();
    let panel = panel(width, parts, theme, k).h(height);
    place(label, top, panel, close, k, overlays);
}

fn panel(width: f32, parts: impl IntoIterator<Item = El>, theme: &Colors, k: &Kit) -> El {
    let panel = col()
        .w_full()
        .max_w(width)
        .shrink()
        .min_h(0.0)
        .radius(metrics::RADIUS_POPOVER)
        .clip_rounded(metrics::RADIUS_POPOVER)
        .fill(color(theme.background))
        .border(1.0, color(theme.border))
        .token_motion(k.motion.overlay)
        .children(parts);
    k.elevate(panel, &k.elevation.overlay)
}

fn place(
    label: &'static str,
    top: f32,
    panel: El,
    close: fn(&mut State, &mut Tx),
    k: &Kit,
    overlays: &mut Vec<El>,
) {
    headless::Dialog::new("palette")
        .open(true)
        .label(label)
        .scrim(el().fill(k.c.scrim).token_motion(k.motion.overlay))
        .layer_box(col().px(16.0).pt(top).items_center())
        .content(panel)
        .on_close_tx(close)
        .build(overlays);
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
