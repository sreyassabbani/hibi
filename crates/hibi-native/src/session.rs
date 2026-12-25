//! A tab is a view onto a session note. Closing a view never discards its buffer or undo stack.

use std::cell::{Cell, OnceCell};
use std::path::{Path, PathBuf};

use hibi_lezer_md::{Parser, Span as Node};
use hibi_workspace::Recents;
use rune::{TextEdit, Tx, Waker};
use rune_kit::shell::TabDragState;

use crate::menus::Menus;
use crate::palette::Palette;
use crate::prefs::Prefs;
use crate::settings::Ui;
use crate::sidebar::{Backlinks, Search, View};
use crate::workspace::Workspace;

pub const DEMO: &str = "# Field notes\n\n## A quieter desk\n\nKeep ideas close to where you find them. Start a paragraph, mark something **important**, or leave yourself a *small reminder*.\n\n## Next steps\n\n- Read the [Hibi guide](https://docs.hibi.garden/)\n- Try an inline command such as `git status`\n- Add a sentence to [[Reading list]]\n\n> Writing is a way of paying attention.\n";
pub const READING: &str = "# Reading list\n\n- The Shape of Design\n- A Pattern Language\n- The Practice of Everyday Life\n";

pub enum Origin {
    File(PathBuf),
    Sample,
    Draft,
}

/// Why a file-backed note no longer matches its file, though its buffer is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// The file changed on disk while the buffer had unsaved edits.
    Changed,
    /// The file was moved or deleted.
    Missing,
}

pub struct Note {
    pub title: String,
    pub origin: Origin,
    /// The text last read from or written to the file (or the initial text of a draft).
    pub original: crate::snapshot::Snapshot,
    pub edit: crate::buffer::Buffer,
    /// How far the formatted and source columns were last scrolled down it.
    pub scroll: [f32; 2],
    /// Set when the caret was sent somewhere while the note was off screen.
    pub to_caret: bool,
    /// Separate single-line buffer for the editable page title above the note.
    pub title_edit: TextEdit,
    /// Every undo step of `edit`, with the branches its own history drops.
    pub tree: crate::undo_tree::Tree,
    pub vim: crate::vim::Buffer,
    pub helix: crate::helix::Buffer,
    pub nodes: OnceCell<Vec<Node>>,
    /// The Rune model and revision `nodes` were read from.
    pub(crate) parsed_at: Cell<(u64, u64)>,
    /// Edits that reparsed only their paragraphs.
    #[cfg(test)]
    pub local_parses: usize,
    pub(crate) block_tree: OnceCell<crate::blocks::BlockTree>,
    /// What clicking a node does.
    pub hits: OnceCell<Vec<crate::preview::Hit>>,
    /// Read from `nodes` when the outline first needs them.
    pub headings: OnceCell<Vec<crate::note_index::Heading>>,
    /// Active lines frozen during a pointer press/drag so revealing syntax can't shift text
    /// under the cursor and trigger accidental selections.
    pub frozen_reveal: Option<std::ops::Range<usize>>,
    pub conflict: Option<Conflict>,
    /// Clock time of the latest edit not yet saved. Autosave waits a delay after it.
    pub edited_at: Option<f64>,
    /// A save failed. Autosave waits for the next edit instead of retrying and repeating the error.
    pub save_failed: bool,
}

impl Note {
    fn new(title: String, origin: Origin, source: String) -> Self {
        let edit = TextEdit::new(&source);
        let original: crate::snapshot::Snapshot = source.into();
        let mut tree = crate::undo_tree::Tree::default();
        tree.text = original.clone();
        tree.seen(&edit);
        let title_edit = TextEdit::new(crate::ui::display_name(&title, true));
        Self {
            title,
            origin,
            tree,
            original,
            edit: edit.into(),
            scroll: [0.0; 2],
            to_caret: false,
            title_edit,
            vim: Default::default(),
            helix: Default::default(),
            nodes: OnceCell::new(),
            parsed_at: Cell::default(),
            #[cfg(test)]
            local_parses: 0,
            block_tree: OnceCell::new(),
            hits: OnceCell::new(),
            headings: OnceCell::new(),
            frozen_reveal: None,
            conflict: None,
            edited_at: None,
            save_failed: false,
        }
    }

    /// Resets the inline title buffer to match the current filename stem.
    pub fn sync_title_edit(&mut self) {
        let stem = crate::ui::display_name(&self.title, true);
        if self.title_edit.text != stem {
            self.title_edit.replace_text(stem);
            self.title_edit.set_caret(stem.len());
        }
    }

    /// Background tabs pay for Markdown only when a reader needs it.
    pub fn nodes(&self) -> &[Node] {
        self.nodes.get_or_init(|| self.parse(&Parser::default()))
    }

    #[cfg(test)]
    pub fn clear_preview(&mut self) {
        self.discard_layout();
        self.nodes = OnceCell::from(Vec::new());
    }

    pub fn park(&mut self, remaining: &mut usize) {
        self.discard_layout();
        if !matches!(self.origin, Origin::File(_)) || self.conflict.is_some() || self.changed() {
            return;
        }
        // Undo can return to the saved bytes in a different allocation.
        if self.original.shared(&self.tree.text) || *self.original == *self.tree.text {
            self.original.page_out(remaining);
            if !self.original.shared(&self.tree.text) {
                self.tree.text = self.original.clone();
            }
        }
        self.edit.park(&self.original);
    }

    fn discard_layout(&mut self) {
        self.nodes.take();
        self.headings.take();
        self.block_tree.take();
        self.hits.take();
    }

    pub fn reparse(&mut self, parser: &Parser) {
        let was_visible = self.nodes.get().is_some();
        self.discard_layout();
        self.frozen_reveal = None;
        if was_visible {
            self.nodes = OnceCell::from(self.parse(parser));
        }
    }

    fn parse(&self, parser: &Parser) -> Vec<Node> {
        self.parsed_at
            .set((self.edit.model_id(), self.edit.content_revision()));
        if !self.is_formatted() {
            return Vec::new();
        }
        parser.parse(&self.edit.text).unwrap_or_else(|err| {
            eprintln!("Hibi preview: {err}");
            Vec::new()
        })
    }

    pub fn tree_index(&self) -> &crate::blocks::BlockTree {
        self.block_tree
            .get_or_init(|| crate::blocks::BlockTree::new(self.nodes()))
    }

    pub fn blocks(&self) -> crate::blocks::Blocks<'_> {
        self.tree_index().blocks(&self.edit.text, self.nodes())
    }

    /// The compiler for a document that is typeset as pages.
    pub fn engine(&self) -> Option<crate::preview::typeset::Engine> {
        crate::preview::typeset::Engine::for_title(&self.title)
    }

    /// Whether the formatted view applies. Other text files show as they are.
    pub fn is_formatted(&self) -> bool {
        match &self.origin {
            Origin::File(path) => {
                hibi_workspace::is_document_name(&path.to_string_lossy()) && self.engine().is_none()
            }
            Origin::Sample | Origin::Draft => true,
        }
    }

    pub fn changed(&self) -> bool {
        self.edit.changed(&self.original)
    }

    pub fn active_lines(&self) -> std::ops::Range<usize> {
        let source = &self.edit.text;
        let start = self.edit.anchor.min(self.edit.focus);
        let end = self.edit.anchor.max(self.edit.focus);
        let from = source[..start].rfind('\n').map_or(0, |i| i + 1);
        let to = source[end..].find('\n').map_or(source.len(), |i| end + i);
        from..to
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Note(usize),
    Blank(usize),
    /// A file that isn't text, by index in [`State::others`].
    Other(usize),
}

impl Tab {
    pub fn key(self) -> String {
        match self {
            Self::Note(i) => format!("note-{i}"),
            Self::Blank(i) => format!("blank-{i}"),
            Self::Other(i) => format!("other-{i}"),
        }
    }
}

/// Files this large open in another app: the editor would be slow.
const MAX_TEXT: u64 = 8 * 1024 * 1024;

/// The file's text, or `None` if it isn't text Hibi can edit.
fn read_text(path: &Path) -> std::io::Result<Option<String>> {
    if path.metadata()?.len() > MAX_TEXT {
        return Ok(None);
    }
    let text = String::from_utf8(std::fs::read(path)?).ok();
    Ok(text.filter(|text| !text.contains('\0')))
}

pub struct State {
    pub parser: Parser,
    pub images: crate::preview::Images,
    pub typeset: crate::preview::typeset::Typesetter,
    pub just: crate::justfile::Runner,
    pub viewports: crate::preview::Viewports,
    // Append only. Sidebar order and editor identities are independent of tab order.
    pub notes: Vec<Note>,
    /// Files opened that aren't text: shown if they are pictures, or handed to another app.
    pub others: Vec<PathBuf>,
    pub tabs: Vec<Tab>,
    pub active: Option<Tab>,
    pub drag: TabDragState,
    pub motion: crate::tab_motion::Motion,
    /// The tabs shown before this one, oldest first, and the one shown now.
    visited: Vec<Tab>,
    /// Where [`Self::travel`] is in `visited`.
    here: usize,
    next_blank: usize,
    pub sidebar: bool,
    pub right_sidebar: bool,
    pub right_view: Option<View>,
    pub sidebar_resize: crate::sidebar::Resize,
    /// What the sidebar shows.
    pub view: View,
    pub panes: crate::panes::Panes,
    pub suggest: crate::suggest::Menu,
    pub daily: crate::daily::Daily,
    pub block_drag: crate::block_drag::Ui,
    /// Only the note shows: no sidebar, tabs or status bar.
    pub zen: bool,
    pub ui: Ui,
    pub error: Option<String>,
    /// The next change of tab leaves `error` showing.
    pub keep_error: bool,
    pub confirm_quit: bool,
    pub workspace: Option<Workspace>,
    /// Where recent workspaces are kept. Unset in tests unless they inject a temporary folder.
    pub recents: Option<Recents>,
    pub recent: Vec<PathBuf>,
    pub waker: Option<Waker>,
    pub palette: Palette,
    pub find: crate::editor_find::EditorFind,
    pub search: Search,
    pub export: crate::export::Export,
    pub history: crate::history::History,
    pub recovery: crate::recovery::Journal,
    pub properties: Option<crate::frontmatter_panel::Panel>,
    /// Registers, prompts and macros of the modal keybindings.
    pub modes: crate::modes::Shared,
    pub backlinks: Backlinks,
    pub peek: crate::peek::Peek,
    pub menus: Menus,
    pub explorer: crate::explorer::Explorer,
    pub open_tabs: crate::open_tabs::OpenTabs,
    pub remote: crate::remote::Remote,
    /// Selections of several tabs or notes, and the tabs closed lately.
    pub multi: crate::tabs::Tabs,
    pub groups: crate::tab_groups::Groups,
    /// How a file goes to the trash. Tests replace it to leave the real Trash alone.
    pub trash: fn(&Path) -> std::io::Result<()>,
}

impl State {
    pub fn load(path: Option<&Path>) -> Result<Self, Box<dyn std::error::Error>> {
        let mut s = Self {
            parser: Parser::new()?,
            images: crate::preview::Images::default(),
            typeset: Default::default(),
            just: Default::default(),
            viewports: Default::default(),
            notes: Vec::new(),
            others: Vec::new(),
            tabs: Vec::new(),
            active: None,
            next_blank: 0,
            drag: TabDragState::new(),
            motion: Default::default(),
            visited: Vec::new(),
            here: 0,
            sidebar: true,
            right_sidebar: false,
            right_view: None,
            sidebar_resize: crate::sidebar::Resize::default(),
            view: View::default(),
            panes: Default::default(),
            block_drag: Default::default(),
            suggest: Default::default(),
            daily: Default::default(),
            zen: false,
            ui: Ui::new(Prefs::default()),
            error: None,
            keep_error: false,
            confirm_quit: false,
            workspace: None,
            recents: None,
            recent: Vec::new(),
            waker: None,
            palette: Palette::default(),
            find: crate::editor_find::EditorFind::default(),
            search: Search::default(),
            export: Default::default(),
            history: Default::default(),
            recovery: Default::default(),
            properties: None,
            modes: Default::default(),
            backlinks: Backlinks::default(),
            peek: Default::default(),
            menus: Menus::default(),
            explorer: Default::default(),
            multi: Default::default(),
            groups: Default::default(),
            open_tabs: Default::default(),
            remote: Default::default(),
            trash: hibi_workspace::ops::trash,
        };
        if let Some(path) = path {
            s.open_file(path)?;
        }
        Ok(s)
    }

    pub fn active_note(&self) -> Option<usize> {
        match self.active {
            Some(Tab::Note(i)) => Some(i),
            _ => None,
        }
    }

    pub fn editing_keys(&self) -> crate::prefs::Keybindings {
        self.workspace
            .as_ref()
            .and_then(|ws| self.ui.prefs.canonical_workspace_prefs(&ws.root))
            .and_then(|prefs| prefs.keys)
            .unwrap_or(self.ui.prefs.editor.keys)
    }

    pub fn workspace_for_file(&self, path: &Path) -> Option<&Path> {
        self.workspace
            .as_ref()
            .map(|ws| &ws.root)
            .filter(|root| path.starts_with(root))
            .or_else(|| {
                self.recent
                    .iter()
                    .filter(|root| path.starts_with(root))
                    .max_by_key(|root| root.as_os_str().len())
            })
            .map(PathBuf::as_path)
    }

    pub fn typst_display_math(&self, index: usize) -> bool {
        let workspace = match &self.notes[index].origin {
            Origin::File(path) => self.workspace_for_file(path),
            Origin::Sample | Origin::Draft => self.workspace.as_ref().map(|ws| ws.root.as_path()),
        };
        workspace
            .and_then(|root| self.ui.prefs.canonical_workspace_prefs(root))
            .is_some_and(|prefs| prefs.typst_display_math)
    }

    /// Whether a dialog or the palette owns the keyboard and pointer.
    pub fn modal(&self) -> bool {
        self.confirm_quit
            || self.ui.confirm_hotkey_reset
            || self.palette.is_open()
            || self.peek.is_open()
            || self.menus.is_open()
            || self.history.open()
            || self.recovery.offering()
            || self.properties.is_some()
            || self.export.dialog.is_some()
            || self.modes.command_open()
            || self.ui.word_count_open
    }

    pub fn toggle_zen(&mut self, tx: &mut Tx) {
        self.zen = !self.zen;
        self.ui.word_count_open = false;
        self.focus_active(tx);
    }

    /// A tab's title, and whether it has changes that aren't saved.
    pub fn tab_title(&self, tab: Tab) -> (String, bool) {
        match tab {
            Tab::Note(i) => (self.notes[i].title.clone(), self.notes[i].changed()),
            Tab::Blank(_) => ("New tab".into(), false),
            Tab::Other(i) => {
                let path = &self.others[i];
                let name = path.file_name().unwrap_or(path.as_os_str());
                (name.to_string_lossy().into_owned(), false)
            }
        }
    }

    /// Waits for app data still being written, as before quitting.
    pub fn flush_writes(&mut self) {
        self.remember_tabs(true);
        self.open_tabs.writer.flush();
        self.history.writer.flush();
        self.recovery.writer.flush();
    }

    pub fn defer_exit(&mut self) -> bool {
        self.confirm_quit = self.notes.iter().any(Note::changed);
        self.confirm_quit
    }

    pub fn cancel_exit(&mut self, tx: &mut Tx) {
        self.confirm_quit = false;
        tx.cancel_quit();
    }

    pub fn samples(&mut self) {
        if !self.notes.is_empty() {
            return;
        }
        for (name, source) in [("Field notes.md", DEMO), ("Reading list.md", READING)] {
            self.add(name.into(), Origin::Sample, source.into());
        }
        self.active = Some(Tab::Note(0));
    }

    pub fn add(&mut self, title: String, origin: Origin, source: String) {
        let id = self.notes.len();
        self.notes.push(Note::new(title, origin, source));
        self.open_note(id);
    }

    pub fn use_history(&mut self, directory: PathBuf) {
        self.history.folder = Some(directory);
        if self.ui.prefs.editor.keep_undo {
            for note in &mut self.notes {
                if let Origin::File(path) = &note.origin {
                    self.history.load_undo(path, &mut note.edit, &mut note.tree);
                }
            }
        }
        self.history.prune_missing();
    }

    pub fn open_file(&mut self, path: &Path) -> std::io::Result<()> {
        let path = path.canonicalize()?;
        if let Some(i) = self
            .notes
            .iter()
            .position(|note| matches!(&note.origin, Origin::File(p) if p == &path))
        {
            self.open_note(i);
        } else {
            let source = match read_text(&path)? {
                Some(source) => source,
                None => {
                    self.open_other(path);
                    return Ok(());
                }
            };
            let title = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            self.add(title, Origin::File(path), source);
            let note = self.notes.last_mut().unwrap();
            if self.ui.prefs.editor.keep_undo
                && let Origin::File(path) = &note.origin
            {
                self.history.load_undo(path, &mut note.edit, &mut note.tree);
            }
        }
        Ok(())
    }

    pub fn new_note(&mut self, tx: &mut Tx) {
        let mut title = "untitled.md".to_owned();
        let mut n = 1;
        while self.notes.iter().any(|note| note.title == title) {
            n += 1;
            title = format!("untitled {n}.md");
        }
        self.add(title, Origin::Draft, String::new());
        self.focus_active(tx);
    }

    pub fn new_tab(&mut self, tx: &mut Tx) {
        let tab = Tab::Blank(self.next_blank);
        self.next_blank += 1;
        self.tabs.push(tab);
        self.active = Some(tab);
        self.focus_active(tx);
    }

    /// Opens a tab for a file that isn't text.
    fn open_other(&mut self, path: PathBuf) {
        let i = self.others.iter().position(|other| *other == path);
        let i = i.unwrap_or_else(|| {
            self.others.push(path);
            self.others.len() - 1
        });
        self.open_tab(Tab::Other(i));
    }

    pub fn open_note(&mut self, i: usize) {
        self.open_tab(Tab::Note(i));
    }

    pub fn open_tab(&mut self, tab: Tab) {
        // Open into the current blank, or jump to an existing tab without duplicating it.
        if let Some(blank @ Tab::Blank(_)) = self.active {
            let index = self.tabs.iter().position(|t| *t == blank).unwrap();
            self.tabs.remove(index);
            if !self.tabs.contains(&tab) {
                self.tabs.insert(index, tab);
                self.follow_group(tab, blank);
            }
        } else if !self.tabs.contains(&tab) {
            self.tabs.push(tab);
        }
        self.active = Some(tab);
        self.touch_tab(tab);
    }

    /// Reads preferences from `path` instead of the default location.
    #[cfg(test)]
    pub fn with_prefs(mut self, path: Option<PathBuf>) -> Self {
        self.use_prefs(Prefs::load(path));
        self
    }

    pub fn use_prefs(&mut self, prefs: Prefs) {
        self.set_views(prefs.editor.view);
        self.ui = Ui::new(prefs);
        self.read_known_workspace_prefs();
    }

    /// Opens the note a `[[wikilink]]` in the active note names. The workspace comes first, by
    /// the rules in [`crate::links`]. Then a session note outside it with that title. A missing
    /// or ambiguous note opens nothing.
    pub fn open_link(&mut self, target: &str, tx: &mut Tx) {
        let target = target.split('|').next().unwrap_or("").trim();
        let from = self.active_relative().unwrap_or_default();
        let found = self
            .document_paths()
            .and_then(|paths| paths.wiki(&from, target))
            .filter(|rel| *rel != from)
            .map(str::to_owned);
        if let Some(rel) = found {
            self.open_workspace_file(&rel, tx);
            return;
        }
        let name = |title: &str| {
            let title = title.to_lowercase();
            title.strip_suffix(".md").unwrap_or(&title).to_owned()
        };
        // Session notes have no folders, so only the link's last component can match.
        let link = name(target.split('#').next().unwrap_or("").trim());
        let leaf = link.rsplit('/').next().unwrap_or("");
        if let Some(i) = self.notes.iter().position(|n| name(&n.title) == leaf) {
            self.open_note(i);
            self.focus_active(tx);
        }
    }

    /// Runs `open` without leaving the current tab or adding to the Back history.
    pub fn quietly(&mut self, tx: &mut Tx, open: impl FnOnce(&mut Self, &mut Tx)) {
        let (active, visited, here) = (self.active, self.visited.clone(), self.here);
        open(self, tx);
        (self.active, self.visited, self.here) = (active, visited, here);
        self.focus_active(tx);
    }

    /// Adds the shown tab to the Back history, dropping what was ahead of it, as a browser does.
    fn visit(&mut self) {
        let Some(tab) = self.active else { return };
        self.touch_tab(tab);
        if self.visited.get(self.here) == Some(&tab) {
            return;
        }
        self.visited.truncate(self.here + 1);
        self.visited.push(tab);
        self.here = self.visited.len() - 1;
    }

    /// Goes back (-1) or forward (1) through the tabs shown. Closed tabs are skipped.
    pub fn travel(&mut self, step: isize, tx: &mut Tx) {
        let mut at = self.here;
        while let Some(next) = at.checked_add_signed(step) {
            let Some(&tab) = self.visited.get(next) else {
                return;
            };
            at = next;
            if self.tabs.contains(&tab) && self.active != Some(tab) {
                self.here = at;
                self.active = Some(tab);
                self.focus_active(tx);
                return;
            }
        }
    }

    pub fn focus_active(&mut self, tx: &mut Tx) {
        self.open_tabs.as_left = false;
        self.clear_picked();
        self.settle_split();
        self.trim_tabs();
        let mut remaining = crate::snapshot::BUDGET;
        for (i, note) in self.notes.iter_mut().enumerate() {
            let tab = Tab::Note(i);
            if self.active != Some(tab)
                && !self
                    .panes
                    .split
                    .is_some_and(|pair| pair.tabs.contains(&tab))
            {
                note.park(&mut remaining);
            }
        }
        if !std::mem::take(&mut self.keep_error) {
            self.error = None;
        }
        self.side_changed(tx);
        let focus_find = crate::editor_find::reset_on_tab_change(self, self.active_note(), tx);
        if self.active_note().is_none() {
            tx.blur();
        } else if !focus_find {
            tx.focus(self.editor(), false);
        }
    }

    /// Follows the active tab with the history, the tab strip and the sidebar.
    pub fn side_changed(&mut self, tx: &mut Tx) {
        self.visit();
        // Going anywhere in the notes leaves Settings.
        self.ui.open = false;
        self.sync_scroll(tx);
        if let Some(tab) = self.active {
            tx.scroll_into_view_in("tabs", format!("t-{}", tab.key()));
        }
        self.reveal_active(tx);
        if let Some(i) = self.active_note() {
            tx.scroll_into_view_in("files", format!("file-{i}"));
        }
    }

    pub fn cycle(&mut self, delta: isize, tx: &mut Tx) {
        // Tabs folded away in a group are passed over.
        let tabs = self.visible_tabs();
        if let Some(i) = tabs.iter().position(|t| Some(*t) == self.active) {
            let next = (i as isize + delta).rem_euclid(tabs.len() as isize);
            self.active = Some(tabs[next as usize]);
            tx.animated();
            self.focus_active(tx);
        }
    }

    pub fn close_tab(&mut self, key: &str, tx: &mut Tx) {
        if let Some(&tab) = self.tabs.iter().find(|t| t.key() == key) {
            self.close_tabs(&[tab], tx);
        }
    }

    /// Closes every tab whose position `keep` refuses, then shows `tab` if the active one closed.
    pub fn keep_tabs(&mut self, tab: Tab, keep: impl Fn(usize) -> bool, tx: &mut Tx) {
        let refused: Vec<Tab> = (self.tabs.iter().enumerate())
            .filter(|(position, tab)| !keep(*position) && !self.is_pinned(**tab))
            .map(|(_, &tab)| tab)
            .collect();
        if self.active.is_none_or(|active| refused.contains(&active)) {
            self.active = Some(tab);
        }
        self.close_tabs(&refused, tx);
    }

    /// Closes the selected tabs, or else the one on screen. The keyboard never closes a pinned
    /// tab: on one, it moves to the first tab that isn't.
    pub fn close_active(&mut self, tx: &mut Tx) {
        let picked = self.picked_tabs();
        if !picked.is_empty() {
            self.close_tabs(&self.unpinned(&picked), tx);
        } else if let Some(tab) = self.active {
            if !self.is_pinned(tab) {
                self.close_tabs(&[tab], tx);
            } else if let Some(&next) = self.unpinned(&self.tabs).first() {
                self.active = Some(next);
                self.focus_active(tx);
            }
        }
    }
}
