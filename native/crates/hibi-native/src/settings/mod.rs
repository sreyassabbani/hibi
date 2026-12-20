//! The Settings screen and the state behind it.
//!
//! Electron's Settings is a full-window screen with a category sidebar and a content column of
//! grouped rows (`SettingsScreen.tsx`). Native keeps that layout: a "Back to app" row, a search
//! field and the categories on the left, rows in a bordered card on the right. Add a category by
//! extending [`Section`], giving [`content`] an arm for it and listing its rows in
//! [`search::index`] so the search finds them.

mod appearance;
mod general;
mod hotkeys;
mod search;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use hibi_theme::{Appearance, Colors, Colorscheme, Mode, metrics, type_scale};
use rune::{
    AppHandle, ColorScheme, El, Icon, MenuItem, ScrollSpec, Shortcut, TextEdit, TextStyle, Tx, col,
    el, row, text,
};
use rune_kit::shell::{Sidebar, SidebarRow};
use rune_kit::{Kit, SelectState, ShortcutRecorderState, glyphs};

use crate::commands::{self, Keymap};
use crate::prefs::Prefs;
use crate::session::State;
use crate::status::Counter;
use crate::workspace::Autosave;
use crate::{SANS, color};

use appearance::appearance;

pub use hotkeys::apply as bind;

static BACK: Icon = Icon {
    name: "hibi-arrow-left",
    view: 24.0,
    body: r#"<path d="m12 19-7-7 7-7M19 12H5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static PALETTE: Icon = Icon {
    name: "hibi-palette",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="13.5" cy="6.5" r=".5"/><circle cx="17.5" cy="10.5" r=".5"/><circle cx="8.5" cy="7.5" r=".5"/><circle cx="6.5" cy="12.5" r=".5"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"/></g>"#,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Workspace,
    Editor,
    Appearance,
    Hotkeys,
}

impl Section {
    /// Electron's order: workspace first, then editing, then the interface.
    pub const ALL: [Self; 4] = [
        Self::Workspace,
        Self::Editor,
        Self::Appearance,
        Self::Hotkeys,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace settings",
            Self::Editor => "Editor",
            Self::Appearance => "Appearance",
            Self::Hotkeys => "Hotkeys",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Workspace => "settings-workspace",
            Self::Editor => "settings-editor",
            Self::Appearance => "settings-appearance",
            Self::Hotkeys => "settings-hotkeys",
        }
    }

    fn icon(self) -> &'static Icon {
        match self {
            Self::Workspace => &glyphs::FOLDER,
            Self::Editor => &glyphs::FILE_TEXT,
            Self::Appearance => &PALETTE,
            Self::Hotkeys => &glyphs::KEYBOARD,
        }
    }
}

/// What the native menu last received: each item's title and key equivalent.
pub type MenuLog = Vec<(String, Option<Shortcut>)>;

fn menu_log(items: &[MenuItem<State>]) -> MenuLog {
    items
        .iter()
        .map(|item| (item.title().to_owned(), item.key_equivalent_shortcut().cloned()))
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
    pub delay_select: SelectState,
    pub license: bool,
    /// The shortcut each command answers to now. Rebuilt from preferences on every change.
    pub keymap: Keymap,
    /// One recorder per command (by command index), made when its row first draws.
    pub recorders: HashMap<usize, ShortcutRecorderState>,
    pub hotkey_filter: TextEdit,
    /// A rebinding the Hotkeys page refused outside a recorder, such as a reset onto a taken key.
    pub hotkey_error: Option<String>,
    /// The settings search box and the result the person picked from it.
    pub search: TextEdit,
    pub picked: Option<(Section, String)>,
    /// Lets the settings reach the native menu, which only the running app can replace.
    pub menu_slot: Rc<RefCell<Option<AppHandle<State>>>>,
    menu_sent: (u64, bool),
    pub menu_log: MenuLog,
    /// The window appearance last handed to the platform, so it is only set when it changes.
    synced: Option<ColorScheme>,
    pub counter: RefCell<Counter>,
}

impl Ui {
    pub fn load(path: Option<PathBuf>) -> Self {
        Self::new(Prefs::load(path))
    }

    pub fn new(prefs: Prefs) -> Self {
        let keymap = Keymap::new(&prefs.hotkeys);
        let log = menu_log(&commands::menu(&keymap, false));
        Self {
            menu_sent: (keymap.epoch, false),
            menu_log: log,
            keymap,
            prefs,
            forced: None,
            open: false,
            section: Section::Appearance,
            light_select: SelectState::new(),
            dark_select: SelectState::new(),
            delay_select: SelectState::new(),
            license: false,
            recorders: HashMap::new(),
            hotkey_filter: TextEdit::new(""),
            hotkey_error: None,
            search: TextEdit::new(""),
            picked: None,
            menu_slot: Rc::default(),
            synced: None,
            counter: RefCell::new(Counter::default()),
        }
    }

    /// Whether a shortcut recorder is waiting for a chord. The window's own shortcuts and the
    /// menu's key equivalents stand aside meanwhile, or recording ⌘T would open a tab.
    pub fn recording(&self) -> bool {
        self.open && self.recorders.values().any(ShortcutRecorderState::is_recording)
    }

    /// Rebuilds the keymap after the saved shortcuts changed.
    fn rekey(&mut self) {
        let epoch = self.keymap.epoch + 1;
        self.keymap = Keymap::new(&self.prefs.hotkeys);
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

    fn sync(&mut self, tx: &mut Tx) {
        let want = self.window_scheme();
        if self.synced != Some(want) {
            tx.set_color_scheme(want);
            self.synced = Some(want);
        }
        // Keep the native menu's key equivalents in step with the keymap.
        let wanted = (self.keymap.epoch, self.recording());
        if self.menu_sent != wanted {
            let items = commands::menu(&self.keymap, wanted.1);
            self.menu_log = menu_log(&items);
            self.menu_sent = wanted;
            if let Some(handle) = self.menu_slot.borrow().as_ref() {
                if let Err(err) = handle.set_menu(items) {
                    eprintln!("Hibi: Couldn’t update the menu. {err:?}");
                }
            }
        }
    }
}

/// The autosave settings in preferences, as the workspace module runs them.
pub fn autosave(prefs: &Prefs) -> Autosave {
    Autosave {
        enabled: prefs.autosave,
        delay: f64::from(prefs.autosave_delay) / 1000.0,
    }
}

/// Keeps the window frame and the native menu in step with the settings. Runs on the first frame
/// and after every handler.
pub fn poll(s: &mut State, _: f64, tx: &mut Tx) -> bool {
    s.ui.sync(tx);
    false
}

pub fn toggle(s: &mut State, tx: &mut Tx) {
    if s.ui.open {
        s.focus_active(tx);
    } else {
        s.ui.open = true;
        s.ui.recorders.clear();
        s.ui.hotkey_error = None;
        tx.blur();
    }
}

fn save(s: &mut State) {
    if let Err(err) = s.ui.prefs.save() {
        s.error = Some(format!("Couldn’t save preferences. {err}"));
    }
}

pub fn screen(s: &State, scheme: &Colorscheme, k: &Kit, overlays: &mut Vec<El>) -> El {
    let theme = &scheme.colors;
    row()
        .key("settings")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(color(theme.background))
        .child(sidebar(s, theme, k))
        .child(content(s, scheme, k, overlays))
}

fn sidebar(s: &State, theme: &Colors, k: &Kit) -> El {
    let back = SidebarRow::new("Back to app")
        .icon(&BACK)
        .height(metrics::SIDEBAR_ROW_HEIGHT)
        .on_select(toggle)
        .build(k)
        .key("settings-back")
        .radius(metrics::RADIUS_CONTROL)
        .pl(metrics::SPACE_2)
        .pr(metrics::SPACE_1);
    let searching = search::active(s);
    let mut list = Sidebar::new()
        .label(if searching {
            "Settings search results"
        } else {
            "Settings categories"
        })
        .inset(metrics::SPACE_2)
        .header_padding(metrics::SPACE_2, metrics::SPACE_2)
        .header(
            col()
                .w_full()
                .gap(metrics::SPACE_2)
                .child(back)
                .child(search::field(s, k)),
        );
    if searching {
        for el in search::results(s, theme, k) {
            list = list.child(el);
        }
    } else {
        for section in Section::ALL {
            list = list.child(nav_row(section, s.ui.section == section, k));
        }
    }
    row()
        .key("settings-sidebar")
        .h_full()
        .w(metrics::SIDEBAR_WIDTH)
        .fill(color(theme.sidebar))
        .child(list.build(k).w(metrics::SIDEBAR_WIDTH))
}

fn nav_row(section: Section, selected: bool, k: &Kit) -> El {
    let mut row = SidebarRow::new(section.label())
        .icon(section.icon())
        .height(metrics::SIDEBAR_ROW_HEIGHT)
        .selected(selected)
        .on_select(move |s: &mut State, _: &mut Tx| s.ui.section = section)
        .build(k)
        .key(section.key())
        .radius(metrics::RADIUS_CONTROL)
        .pl(metrics::SPACE_2)
        .pr(metrics::SPACE_1);
    if selected {
        row = row
            .hover(rune::Color::TRANSPARENT)
            .press(rune::Color::TRANSPARENT);
    }
    row
}

fn content(s: &State, scheme: &Colorscheme, k: &Kit, overlays: &mut Vec<El>) -> El {
    let theme = &scheme.colors;
    let page = col().key("settings-page").w_full().child(
        text(s.ui.section.label())
            .font(TextStyle::new(type_scale::HEADING, 500.0).family(SANS))
            .color(color(theme.ink))
            .mb(metrics::SPACE_4),
    );
    let page = match s.ui.section {
        Section::Workspace => page.child(general::workspace(s, theme, k)),
        Section::Editor => page.child(general::editor(s, theme, k, overlays)),
        Section::Appearance => page.child(appearance(s, scheme, k, overlays)),
        Section::Hotkeys => page.child(hotkeys::page(s, theme, k)),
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
        .radius(metrics::RADIUS_CONTROL);
    for (i, row) in rows.into_iter().enumerate() {
        if i > 0 {
            card = card.child(divider(theme, format!("{key}-divider-{i}")));
        }
        card = card.child(row);
    }
    card
}

/// A row of the grouped card: label and description on the left, the control on the right.
fn setting(theme: &Colors, key: &str, label: &str, description: String, control: El) -> El {
    let mut copy = col().grow(1.0).min_w(0.0).gap(3.0).child(
        text(label)
            .font(TextStyle::new(type_scale::UI, 500.0).family(SANS).lh(18.0))
            .color(color(theme.ink)),
    );
    if !description.is_empty() {
        copy = copy.child(
            text(description)
                .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8))
                .color(color(theme.muted))
                .wrap(),
        );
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

