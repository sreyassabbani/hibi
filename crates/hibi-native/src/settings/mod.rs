//! The Settings screen and the state behind it.
//!
//! Electron's Settings is a full-window screen with a category sidebar and a content column of
//! grouped rows (`SettingsScreen.tsx`). Native keeps that layout: a "Back to app" row, a search
//! field and the categories on the left, rows in a bordered card on the right. Add a category by
//! extending [`Section`], giving [`content`] an arm for it and listing its rows in
//! [`search::index`] so the search finds them.

mod about;
mod appearance;
mod committer;
mod copy;
mod dependencies;
mod from_config;
mod general;
mod hotkeys;
pub mod offer;
mod recovery;
pub mod scenes;
mod search;
pub(crate) mod sentence;
#[cfg(test)]
mod sentence_tests;
mod workspaces;

pub use workspaces::open as open_workspace;
#[cfg(test)]
pub use workspaces::pinned as folders_pinned;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use hibi_theme::{Appearance, Colors, Colorscheme, Mode, metrics, type_scale};
use rune::{
    AppHandle, ColorScheme, Cx, El, Icon, Key, KeyEvent, MenuItem, ScrollSpec, Shortcut, TextEdit,
    TextStyle, Tx, col, el, row, text,
};
use rune_kit::shell::{Sidebar, SidebarRow};
use rune_kit::{Kit, SelectState, ShortcutRecorderState, Switch};

use crate::commands::{self, Keymap};
use crate::prefs::Prefs;
use crate::session::State;
use crate::sidebar::resize;
use crate::status::Counter;
use crate::{SANS, UI, color, icons, ui};
use hibi_workspace::settings::{GENERAL, Place};

use appearance::appearance;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Workspace,
    Editor,
    Dependencies,
    Appearance,
    Hotkeys,
    About,
    Credits,
}

impl Section {
    /// The order of the sidebar and of search results.
    pub const ALL: [Self; 7] = [
        Self::Workspace,
        Self::Editor,
        Self::Appearance,
        Self::Hotkeys,
        Self::Dependencies,
        Self::About,
        Self::Credits,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Workspace => "General",
            Self::Editor => "Editor",
            Self::Dependencies => "Dependencies",
            Self::Appearance => "Appearance",
            Self::Hotkeys => "Hotkeys",
            Self::About => "About",
            Self::Credits => "Credits",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Workspace => "settings-workspace",
            Self::Editor => "settings-editor",
            Self::Dependencies => "settings-dependencies",
            Self::Appearance => "settings-appearance",
            Self::Hotkeys => "settings-hotkeys",
            Self::About => "settings-about",
            Self::Credits => "settings-credits",
        }
    }

    fn icon(self) -> &'static Icon {
        match self {
            Self::Workspace => &icons::SLIDERS,
            Self::Editor => &icons::FILE_TEXT,
            Self::Dependencies => &icons::PACKAGE,
            Self::Appearance => &icons::PANEL_TOP,
            Self::Hotkeys => &icons::KEYBOARD,
            Self::About => &icons::INFO,
            Self::Credits => &icons::SCROLL_TEXT,
        }
    }
}

/// The highlight the settings sidebar shares between its rows.
const SELECTION: &str = "settings-selection";

/// What the native menu last received: each item's title and key equivalent.
pub type MenuLog = Vec<(String, Option<Shortcut>)>;

fn menu_log(items: &[MenuItem<State>]) -> MenuLog {
    items
        .iter()
        .map(|item| {
            (
                item.title().to_owned(),
                item.key_equivalent_shortcut().cloned(),
            )
        })
        .collect()
}

/// Everything the settings feature keeps in [`State`].
pub struct Ui {
    pub prefs: Prefs,
    /// `HIBI_THEME` (or a capture scene) pins one scheme and ignores the saved choice.
    pub forced: Option<&'static str>,
    pub open: bool,
    pub section: Section,
    pub light_select: SelectState,
    pub dark_select: SelectState,
    /// The word of a setting's sentence whose menu is open.
    pub word: Option<sentence::Opened>,
    /// The word that search, or the way back beside it, points to.
    pub marked: Option<String>,
    /// The word of the search result that was picked.
    pub picked_word: Option<&'static str>,
    pub license: bool,
    /// Whether the sidebar last listed every file.
    listed_all: bool,
    /// The open entry on the Credits page.
    pub credit: Option<&'static str>,
    pub view_select: SelectState,
    pub indent_select: SelectState,
    pub tab_limit_select: SelectState,
    /// The folder whose page is showing in place of General.
    pub selected_workspace: Option<std::path::PathBuf>,
    /// What that folder's files say.
    evidence: Option<workspaces::Evidence>,
    pub add_select: SelectState,
    /// Decides whether the folders can stay at the foot of the sidebar.
    pub window_height: std::cell::Cell<f32>,
    pub offer: offer::Offer,
    pub workspace_keys_select: SelectState,
    /// The workspace page last shown: the list, or one workspace.
    shown_workspaces: Option<Option<std::path::PathBuf>>,
    /// Why the last change could not be saved.
    pub error: Option<String>,
    /// The shortcut each command answers to now. Rebuilt from preferences on every change.
    pub keymap: Keymap,
    /// One recorder per command (by command index), made when its row first draws.
    pub recorders: HashMap<usize, ShortcutRecorderState>,
    pub hotkey_filter: TextEdit,
    /// A rebinding the Hotkeys page refused outside a recorder, such as a reset onto a taken key.
    pub hotkey_error: Option<String>,
    pub confirm_hotkey_reset: bool,
    /// The list of settings that differ from the config file is showing.
    pub differences_open: bool,
    /// The pointer is on the line that opens that list.
    differences_hovered: bool,
    /// The copy button that was just pressed.
    copied: copy::Copied,
    /// The committer as it is being typed.
    pub committer: TextEdit,
    pub committer_error: Option<&'static str>,
    /// The dialog that names the committer is open.
    pub naming_committer: bool,
    /// The settings search box and the result the person picked from it.
    pub search: TextEdit,
    pub picked: Option<(Section, String)>,
    /// Lets the settings reach the native menu, which only the running app can replace.
    pub menu_slot: Rc<RefCell<Option<AppHandle<State>>>>,
    menu_sent: (u64, bool, bool, bool, bool),
    pub menu_log: MenuLog,
    /// The window appearance last handed to the platform, so it is only set when it changes.
    synced: Option<ColorScheme>,
    pub counter: RefCell<Counter>,
    pub word_count_open: bool,
}

impl Ui {
    /// Takes new preferences, with the shortcuts they give.
    pub(crate) fn adopt(&mut self, prefs: Prefs) {
        let rekey = self.prefs.hotkeys != prefs.hotkeys
            || self.prefs.config().hotkeys != prefs.config().hotkeys;
        if self.prefs.committer != prefs.committer {
            self.committer = TextEdit::new(prefs.committer.as_deref().unwrap_or_default());
            self.committer_error = None;
        }
        self.prefs = prefs;
        if rekey {
            self.rekey();
            let keymap = &self.keymap;
            self.recorders
                .retain(|&i, r| r.is_recording() || r.shortcut() == keymap.shortcut(i));
        }
    }

    pub fn new(prefs: Prefs) -> Self {
        let keymap = Keymap::layered(&prefs.hotkeys, &prefs.config().hotkeys);
        let listed_all = prefs.all_files;
        let log = menu_log(&commands::menu(&keymap, false, false));
        Self {
            menu_sent: (keymap.epoch, false, false, false, false),
            menu_log: log,
            keymap,
            committer: TextEdit::new(prefs.committer.as_deref().unwrap_or_default()),
            prefs,
            forced: None,
            open: false,
            section: Section::Appearance,
            light_select: SelectState::new(),
            dark_select: SelectState::new(),
            word: None,
            marked: None,
            picked_word: None,
            license: false,
            listed_all,
            credit: None,
            view_select: SelectState::new(),
            indent_select: SelectState::new(),
            tab_limit_select: SelectState::new(),
            selected_workspace: None,
            evidence: None,
            add_select: SelectState::new(),
            window_height: Default::default(),
            offer: Default::default(),
            workspace_keys_select: SelectState::new(),
            shown_workspaces: None,
            error: None,
            recorders: HashMap::new(),
            hotkey_filter: TextEdit::new(""),
            hotkey_error: None,
            confirm_hotkey_reset: false,
            differences_open: false,
            differences_hovered: false,
            copied: Default::default(),
            committer_error: None,
            naming_committer: false,
            search: TextEdit::new(""),
            picked: None,
            menu_slot: Rc::default(),
            synced: None,
            counter: RefCell::new(Counter::default()),
            word_count_open: false,
        }
    }

    /// Whether a shortcut recorder is waiting for a chord. The window's own shortcuts and the
    /// menu's key equivalents stand aside meanwhile, or recording ⌘T would open a tab.
    pub fn recording(&self) -> bool {
        self.open
            && self
                .recorders
                .values()
                .any(ShortcutRecorderState::is_recording)
    }

    /// Rebuilds the keymap after the saved shortcuts changed.
    fn rekey(&mut self) {
        let epoch = self.keymap.epoch + 1;
        self.keymap = Keymap::layered(&self.prefs.hotkeys, &self.prefs.config().hotkeys);
        self.keymap.epoch = epoch;
    }

    /// The colorscheme the whole window paints with right now.
    pub fn scheme(&self, system_dark: bool) -> &'static Colorscheme {
        self.forced
            .and_then(hibi_theme::colorscheme)
            .unwrap_or_else(|| self.prefs.scheme(system_dark))
    }

    /// What the window frame, traffic lights and system menus should follow. A pinned scheme or
    /// an explicit mode decides it; System leaves it to the operating system.
    fn window_scheme(&self) -> ColorScheme {
        match (
            self.forced.and_then(hibi_theme::colorscheme),
            self.prefs.mode,
        ) {
            (Some(scheme), _) => match scheme.appearance {
                Appearance::Light => ColorScheme::Light,
                Appearance::Dark => ColorScheme::Dark,
            },
            (None, Mode::System) => ColorScheme::System,
            (None, Mode::Light) => ColorScheme::Light,
            (None, Mode::Dark) => ColorScheme::Dark,
        }
    }

    fn sync(&mut self, daily_notes: bool, selection: bool, update: bool, tx: &mut Tx) {
        let want = self.window_scheme();
        if self.synced != Some(want) {
            tx.set_color_scheme(want);
            self.synced = Some(want);
        }
        // Keep the native menu's key equivalents in step with the keymap.
        let wanted = (
            self.keymap.epoch,
            self.recording(),
            daily_notes,
            selection,
            update,
        );
        if self.menu_sent != wanted {
            let items = commands::menu_with(&self.keymap, wanted.1, wanted.2, wanted.3, wanted.4);
            self.menu_log = menu_log(&items);
            self.menu_sent = wanted;
            if let Some(handle) = self.menu_slot.borrow().as_ref()
                && let Err(err) = handle.set_menu(items)
            {
                eprintln!("Hibi: Couldn’t update the menu. {err:?}");
            }
        }
    }
}

/// Keeps the window frame and the native menu in step with the settings. Runs on the first frame
/// and after every handler.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let quieted = copy::poll(s, now, tx);
    // However a page was reached, it shows what the folders' files say now.
    let shown = s.ui.open.then(|| {
        s.ui.selected_workspace
            .clone()
            .filter(|_| s.ui.section == Section::Workspace)
    });
    let arrived = shown != s.ui.shown_workspaces;
    if arrived {
        s.ui.shown_workspaces.clone_from(&shown);
        if let Some(selected) = &shown {
            s.workspace_settings_shown(selected.as_deref());
            if let Some(path) = selected {
                workspaces::look(s, path);
            }
        }
    }
    let daily_notes = crate::daily::enabled(s);
    let selection = crate::history::selected(s);
    let update = s.update.waiting();
    s.ui.sync(daily_notes, selection, update, tx);
    // The sidebar lists other files as soon as the choice changes.
    if std::mem::replace(&mut s.ui.listed_all, s.ui.prefs.all_files) != s.ui.prefs.all_files {
        return s.rescan() || arrived;
    }
    (arrived && shown.is_some()) || quieted
}

pub fn toggle(s: &mut State, tx: &mut Tx) {
    if s.ui.open {
        s.focus_active(tx);
    } else {
        s.find.hide();
        s.ui.open = true;
        s.ui.recorders.clear();
        s.ui.hotkey_error = None;
        s.ui.error = None;
        s.ui.differences_open = false;
        s.ui.word = None;
        s.ui.marked = None;
        s.ui.naming_committer = false;
        tx.blur();
    }
}

/// Moves to the search field with its text selected. Find (⌘F) does this while Settings is open.
pub fn find(s: &mut State, tx: &mut Tx) {
    // A menu left open would stay up without the keyboard.
    for menu in [
        &mut s.ui.light_select,
        &mut s.ui.dark_select,
        &mut s.ui.view_select,
        &mut s.ui.indent_select,
        &mut s.ui.tab_limit_select,
        &mut s.ui.workspace_keys_select,
        &mut s.ui.add_select,
    ] {
        menu.close();
    }
    s.ui.word = None;
    let end = s.ui.search.text.len();
    s.ui.search.set_selection(0, end);
    tx.focus(search::FIELD, false);
}

/// `/` moves to the search field too, unless it is being typed into another one.
pub fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let slash =
        matches!(&event.key, Key::Text(text) if text == "/") && !event.mods.cmd && !event.mods.ctrl;
    if !slash || !s.ui.open || s.modal() || tx.text_focused() {
        return false;
    }
    find(s, tx);
    true
}

/// Changes preferences and saves them. If saving fails, the previous choice stays in effect and
/// the page says why, so what Settings shows always matches the file.
pub use committer::{ask as ask_committer, dialog as committer_dialog};
pub(crate) use from_config::{beside_word, word_help};
pub use recovery::confirm as confirm_recovery;
pub(crate) use search::points_at;
pub(crate) use workspaces::mark as workspace_mark;

pub(crate) fn change(s: &mut State, edit: impl FnOnce(&mut Prefs)) -> bool {
    let mut prefs = s.ui.prefs.clone();
    edit(&mut prefs);
    match prefs.save() {
        Ok(()) => {
            s.ui.adopt(prefs);
            s.ui.error = None;
            true
        }
        Err(err) => {
            s.ui.error = Some(format!(
                "Couldn’t save this change. Your previous settings are still in use. {err}"
            ));
            false
        }
    }
}

/// Brings what is already on screen in step with settings that changed other than by their own
/// control: the config file was edited, or a change over it was undone.
pub(crate) fn took_effect(s: &mut State, before: &Prefs, tx: &mut Tx) {
    let now = s.ui.prefs.clone();
    if before.editor.view != now.editor.view {
        s.set_views(now.editor.view);
    }
    if (before.mode, &before.light, &before.dark) != (now.mode, &now.light, &now.dark) {
        tx.instant();
    }
    if before.recovery != now.recovery {
        // Removing waiting copies is still asked about first.
        if s.recovery
            .going_with(now.recovery, s.history.now())
            .is_empty()
        {
            let at = s.history.now();
            s.recovery.apply(now.recovery, at);
            s.recovery.changed(tx);
        } else {
            s.recovery.confirm = Some(now.recovery);
        }
    }
    if (&before.typst, &before.tectonic, &before.pandoc) != (&now.typst, &now.tectonic, &now.pandoc)
    {
        s.typeset.look_again();
    }
    crate::backups::settings_changed(s, before);
}

pub fn screen(
    s: &State,
    cx: &Cx<State>,
    scheme: &Colorscheme,
    k: &Kit,
    overlays: &mut Vec<El>,
) -> El {
    let theme = &scheme.colors;
    // As wide as the notes' sidebar, so the edge stays put between the two screens.
    let width = resize::width(s, cx, resize::Side::Left);
    row()
        .key("settings")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(color(theme.background))
        .child(sidebar(s, theme, k, width))
        .child(content(s, scheme, k, overlays))
}

fn sidebar(s: &State, theme: &Colors, k: &Kit, width: f32) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    let back = SidebarRow::new(ui::case_names(lower, "Back to app"))
        .icon(&icons::ARROW_LEFT)
        .height(metrics::SIDEBAR_ROW_HEIGHT)
        .on_select(toggle)
        .build(k)
        .key("settings-back")
        .radius(0.0)
        .pl(metrics::SPACE_4)
        .pr(metrics::SPACE_3);
    let searching = search::active(s);
    let mut list = Sidebar::new()
        .label(ui::case_names(
            lower,
            if searching {
                "Settings search results"
            } else {
                "Settings categories"
            },
        ))
        .inset(0.0)
        .header_padding(metrics::SPACE_2, metrics::SPACE_2)
        .header(
            col().w_full().gap(metrics::SPACE_2).child(back).child(
                row()
                    .w_full()
                    .px(metrics::SPACE_2)
                    .child(search::field(s, k)),
            ),
        );
    if searching {
        for el in search::results(s, theme, k) {
            list = list.child(el);
        }
    } else {
        for section in Section::ALL {
            if section != Section::Credits {
                list = list.child(nav_row(section, is_current(s, section), lower, k));
            }
        }
        if workspaces::pinned(s) {
            let rows = workspaces::sidebar_rows(s, theme, k);
            list = list.footer(col().w_full().pb(metrics::SPACE_4).children(rows));
        } else {
            for el in workspaces::sidebar_rows(s, theme, k) {
                list = list.child(el);
            }
        }
    }
    row()
        .key("settings-sidebar")
        .h_full()
        .w(width)
        .fill(color(theme.sidebar))
        .child(list.build(k).w(width))
}

/// Whether `section`'s row is the one for the page showing. Credits is reached from About, and a
/// folder's page has its own row.
fn is_current(s: &State, section: Section) -> bool {
    match section {
        Section::Workspace => s.ui.section == section && s.ui.selected_workspace.is_none(),
        Section::About => matches!(s.ui.section, Section::About | Section::Credits),
        _ => s.ui.section == section,
    }
}

/// Shows one of the app's pages.
fn show(s: &mut State, section: Section) {
    s.ui.section = section;
    s.ui.picked_word = None;
    if section == Section::Workspace {
        s.ui.selected_workspace = None;
    }
}

fn nav_row(section: Section, selected: bool, lower: bool, k: &Kit) -> El {
    let mut row = SidebarRow::new(ui::case_names(lower, section.label()))
        .icon(section.icon())
        .height(metrics::SIDEBAR_ROW_HEIGHT)
        .selected(selected)
        .on_select(move |s: &mut State, _: &mut Tx| show(s, section))
        .build(k)
        .key(section.key())
        .radius(0.0)
        .pl(metrics::SPACE_4)
        .pr(metrics::SPACE_3);
    if selected {
        row = ui::selected(row, SELECTION, k.c.pressed, 0.0);
    }
    row
}

/// What the title bar says over the page.
pub fn title(s: &State, theme: &Colors) -> El {
    text(ui::case_names(s.ui.prefs.lowercase_ui, "Settings"))
        .key("settings-title")
        .font(UI)
        .color(color(theme.muted))
}

fn content(s: &State, scheme: &Colorscheme, k: &Kit, overlays: &mut Vec<El>) -> El {
    let theme = &scheme.colors;
    let lower = s.ui.prefs.lowercase_ui;
    let folder =
        s.ui.selected_workspace
            .as_deref()
            .filter(|_| s.ui.section == Section::Workspace);
    // A folder's page has its own heading, and says itself when its file can't be read.
    let heading = folder
        .is_none()
        .then(|| subheading(theme, &ui::case_names(lower, s.ui.section.label())));
    let broken = folder
        .is_some_and(|path| workspaces::trouble(s, path) == Some(workspaces::Trouble::Broken));
    let page = col()
        .key("settings-page")
        .w_full()
        .children(heading)
        .children(s.ui.error.as_ref().filter(|_| !broken).map(|error| {
            text(error.clone())
                .key("settings-error")
                .role("alert")
                .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8))
                .color(color(theme.status_danger))
                .wrap()
                .mb(metrics::SPACE_4)
        }))
        // Under a folder's heading, which its page draws itself.
        .children(
            folder
                .is_none()
                .then(|| from_config::lines(s, theme))
                .flatten(),
        );
    from_config::dialog(s, theme, k, overlays);
    let page = match s.ui.section {
        Section::Workspace => page.child(match folder {
            Some(path) => workspaces::page(s, path, theme, k, overlays),
            None => workspaces::general(s, theme, k, overlays),
        }),
        Section::Editor => page.child(general::editor(s, theme, k, overlays)),
        Section::Dependencies => page.child(dependencies::page(s, theme, k)),
        Section::Appearance => page.child(appearance(s, scheme, k, overlays)),
        Section::Hotkeys => page.child(hotkeys::page(s, theme, k, overlays)),
        Section::About => page.child(about::about(theme, k, s.ui.prefs.lowercase_ui)),
        Section::Credits => page.child(about::credits(s, theme, k)),
    };
    col()
        .key("settings-content")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(color(theme.background))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .items_center()
        .child(
            col()
                .w_full()
                .max_w(800.0 + 2.0 * 28.0)
                .px(28.0)
                .pt(metrics::SPACE_5)
                .pb(36.0)
                .child(page),
        )
}

/// A section heading inside a page, like Electron's `h2`.
fn subheading(theme: &Colors, label: &str) -> El {
    text(label)
        .font(TextStyle::new(type_scale::HEADING, 500.0).family(SANS))
        .color(color(theme.ink))
        .mb(metrics::SPACE_4)
}

/// A bordered card holding settings rows, with a rule between them.
fn group(theme: &Colors, key: &str, rows: Vec<El>) -> El {
    let mut card = col()
        .key(key)
        .w_full()
        .px(metrics::SPACE_4)
        .fill(color(theme.surface))
        .border(1.0, color(theme.border))
        .radius(metrics::RADIUS_POPOVER);
    for (i, row) in rows.into_iter().enumerate() {
        if i > 0 {
            card = card.child(divider(theme, format!("{key}-divider-{i}")));
        }
        card = card.child(row);
    }
    card
}

/// A row with a switch for one yes-or-no preference.
fn toggle_row(
    s: &State,
    theme: &Colors,
    k: &Kit,
    key: &'static str,
    label: &'static str,
    description: &str,
    field: fn(&mut Prefs) -> &mut bool,
) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    setting(
        theme,
        &format!("setting-{key}"),
        &ui::case_names(lower, label),
        ui::case_names(lower, description),
        flip(s, k, key, label, field),
    )
}

/// The switch of a [`toggle_row`], with the way back to the config file.
fn flip(
    s: &State,
    k: &Kit,
    key: &'static str,
    label: &'static str,
    field: fn(&mut Prefs) -> &mut bool,
) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    let mut flipped = s.ui.prefs.clone();
    let on = *field(&mut flipped);
    *field(&mut flipped) = !on;
    // The row of the table this switch flips, whatever it is called here.
    let place = (GENERAL.iter())
        .find(|row| row.write(&s.ui.prefs) != row.write(&flipped))
        .map(|row| Place::General(row.setting.key));
    let switch = Switch::new(on)
        .label(ui::case_names(lower, label))
        .hide_label()
        .on_toggle_tx(move |s: &mut State, _: &mut Tx| {
            change(s, |prefs| {
                let on = field(prefs);
                *on = !*on;
            });
        })
        .build(k)
        .key(key);
    match place {
        Some(place) => from_config::control(s, k, place, switch),
        None => switch,
    }
}

/// A row of the grouped card: label and description on the left, the control on the right.
pub(crate) fn setting(
    theme: &Colors,
    key: &str,
    label: &str,
    description: String,
    control: El,
) -> El {
    let detail = (!description.is_empty()).then(|| detail_text(theme, description));
    setting_with_detail(theme, key, label, detail, control)
}

pub(crate) fn detail_text(theme: &Colors, value: impl Into<String>) -> El {
    text(value.into())
        .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8))
        .color(color(theme.muted))
        .wrap()
}

/// Detail text with code in the middle of it, in a chip.
pub(crate) fn code_detail(theme: &Colors, before: &str, code: &str, after: &str) -> El {
    let line = detail_text(theme, format!("{before}{code}{after}")).wrap_anywhere();
    ui::code(line, before.len()..before.len() + code.len(), theme)
}

/// Detail text that gives a path, in quiet monospace.
fn path_detail(theme: &Colors, before: &str, path: &Path, after: &str) -> El {
    let path = display_path(path);
    let line = detail_text(theme, format!("{before}{path}{after}")).wrap_anywhere();
    ui::path(line, before.len()..before.len() + path.len(), theme)
}

pub(crate) fn display_path(path: &Path) -> String {
    if let Some(home) = std::env::home_dir()
        && let Ok(relative) = path.strip_prefix(home)
    {
        if relative.as_os_str().is_empty() {
            return "~".into();
        }
        return format!(
            "~{sep}{}",
            relative.display(),
            sep = std::path::MAIN_SEPARATOR
        );
    }
    path.display().to_string()
}

pub(crate) fn setting_with_detail(
    theme: &Colors,
    key: &str,
    label: &str,
    detail: Option<El>,
    control: El,
) -> El {
    let mut copy = col().grow(1.0).min_w(0.0).gap(3.0).child(
        text(label)
            .font(TextStyle::new(type_scale::UI, 500.0).family(SANS).lh(18.0))
            .color(color(theme.ink))
            .wrap(),
    );
    if let Some(detail) = detail {
        copy = copy.child(detail);
    }
    row()
        .key(key)
        .w_full()
        .min_h(68.0)
        .py(14.0)
        .gap(metrics::SPACE_5)
        .center_y()
        .child(copy)
        .child(control)
}

fn divider(theme: &Colors, key: String) -> El {
    el().key(key)
        .w_full()
        .h(1.0)
        .fill(color(theme.border))
        .a11y_hidden()
}
