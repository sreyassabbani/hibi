//! The left sidebar and the views it switches between, as in Electron's `AddonSidebar.tsx`:
//! the workspace's files, known workspaces, the open note's headings, its backlinks and search.

pub(crate) mod backlinks;
mod outline;
pub mod resize;
pub mod search;

use hibi_theme::{Colors, metrics, motion, type_scale};
use rune::{
    Cx, El, Icon, PointerPress, ScrollSpec, TextStyle, Tx, col, el, icon, row, spacer, text,
};
use rune_kit::{
    Kit,
    shell::{Sidebar, SidebarRow},
};

use crate::{
    SANS, State, UI, color, commands, icons,
    menus::{self, Target},
    session::Origin,
    ui::{self, tool},
    workspace,
};

pub use backlinks::Backlinks;
pub use resize::{Resize, Side};
pub use search::Search;

/// The highlight the sidebar's rows share. See [`ui::selected`].
pub const SELECTION: &str = "sidebar-selection";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Workspace,
    Workspaces,
    Outline,
    Backlinks,
    Search,
    Tags,
    Backups,
}

impl View {
    /// The title bar's buttons, in order. Backups shows only for a workspace that has them on.
    pub const ALL: [Self; 6] = [
        Self::Workspace,
        Self::Workspaces,
        Self::Outline,
        Self::Backlinks,
        Self::Search,
        Self::Backups,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace",
            Self::Workspaces => "Workspaces",
            Self::Outline => "On this page",
            Self::Backlinks => "Backlinks",
            Self::Search => "Search",
            Self::Tags => "Tags",
            Self::Backups => "Backups",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Workspace => "view-workspace",
            Self::Workspaces => "view-workspaces",
            Self::Outline => "view-outline",
            Self::Backlinks => "view-backlinks",
            Self::Search => "view-search",
            Self::Tags => "view-tags",
            Self::Backups => "view-backups",
        }
    }

    pub const RIGHT: [Self; 4] = [Self::Outline, Self::Backlinks, Self::Search, Self::Tags];

    fn shares_panel_with(self, other: Self) -> bool {
        self == other
            || matches!(
                (self, other),
                (Self::Search, Self::Tags) | (Self::Tags, Self::Search)
            )
    }

    fn icon(self) -> &'static Icon {
        match self {
            Self::Workspace => &icons::FOLDER_OPEN,
            Self::Workspaces => &icons::FOLDERS,
            Self::Outline => &icons::LIST_TREE,
            Self::Backlinks => &icons::LINK,
            Self::Search => &icons::SEARCH,
            Self::Tags => &icons::TAG,
            Self::Backups => &icons::CLOUD_BACKUP,
        }
    }
}

impl State {
    /// Whether `view` is on screen now, so its background work is worth doing.
    pub fn showing(&self, view: View) -> bool {
        !self.ui.open
            && !self.zen
            && ((self.sidebar && self.view == view)
                || (self.right_sidebar && self.right_view == Some(view)))
    }
}

/// Shows `view` in the sidebar, opening the sidebar and leaving Settings if needed.
pub fn show(s: &mut State, view: View, tx: &mut Tx) {
    s.ui.open = false;
    s.zen = false;
    s.sidebar = true;
    if s.right_view
        .is_some_and(|other| view.shares_panel_with(other))
    {
        s.right_view = None;
    }
    if view == View::Backups && s.view != View::Backups {
        s.backups.previous = s.view;
        s.backups.changed();
    }
    s.backups.popover = false;
    s.view = view;
    if matches!(view, View::Search | View::Tags) {
        search::shown(s, view == View::Tags, tx);
    }
}

pub fn show_workspace(s: &mut State, tx: &mut Tx) {
    show(s, View::Workspace, tx);
    tx.focus("files", false);
}

pub fn show_search(s: &mut State, tx: &mut Tx) {
    if s.peek.searching()
        || (!s.sidebar || s.zen) && !s.showing(View::Search) && s.workspace.is_some()
    {
        crate::peek::show_search(s, tx);
        return;
    }
    if s.modal() {
        return;
    }
    if s.showing(View::Search) && s.right_view == Some(View::Search) {
        search::shown(s, false, tx);
        return;
    }
    show(s, View::Search, tx);
}

pub fn show_tags(s: &mut State, tx: &mut Tx) {
    show(s, View::Tags, tx);
}

pub fn show_tag(s: &mut State, tag: &str, tx: &mut Tx) {
    show_tags(s, tx);
    search::select_tag(s, tag, tx);
}

pub fn toggle_backlinks(s: &mut State, tx: &mut Tx) {
    if s.showing(View::Backlinks) && s.right_view == Some(View::Backlinks) {
        s.right_view = None;
        return;
    }
    let view = if s.showing(View::Backlinks) {
        View::Workspace
    } else {
        View::Backlinks
    };
    show(s, view, tx);
}

pub fn toggle_right(s: &mut State, tx: &mut Tx) {
    s.zen = false;
    s.ui.open = false;
    s.right_sidebar = !s.right_sidebar;
    if !s.right_sidebar {
        s.focus_active(tx);
    }
}

pub fn show_right(s: &mut State, view: Option<View>, tx: &mut Tx) {
    s.right_view = view;
    if let Some(view) = view {
        if s.view.shares_panel_with(view) {
            s.view = View::Workspace;
        }
        if matches!(view, View::Search | View::Tags) {
            search::shown(s, view == View::Tags, tx);
        }
    }
}

pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let searched = search::poll(s, now, tx);
    let opened = crate::explorer::poll(s, now, tx);
    let indexed = backlinks::poll(s, now, tx);
    crate::peek::poll(s, now, tx) || indexed || searched || opened
}

/// The view buttons over the sidebar, in the title bar.
pub fn controls(s: &State, k: &Kit) -> El {
    row()
        .key("sidebar-views")
        .role("group")
        .label("Sidebar views")
        .gap(1.0)
        .center_y()
        .children(shown_views(s).map(|view| {
            let label = match view {
                View::Workspace => commands::with_shortcut(s, view.label(), "show-files"),
                View::Search | View::Backlinks => {
                    let id = if view == View::Search {
                        "workspace-search"
                    } else {
                        "show-backlinks"
                    };
                    commands::with_shortcut(s, view.label(), id)
                }
                View::Backups => commands::with_shortcut(s, view.label(), "history"),
                _ => view.label().to_owned(),
            };
            let button = tool(view.key(), &label, view.icon(), s.view == view, k)
                .on_press(move |s: &mut State, tx: &mut Tx| show(s, view, tx));
            match crate::backups::panel::attention(s).filter(|_| view == View::Backups) {
                Some(level) => button.child(attention_dot(level, s, k)),
                None => button,
            }
        }))
}

fn shown_views(s: &State) -> impl Iterator<Item = View> {
    let backups = crate::backups::enabled(s);
    View::ALL
        .into_iter()
        .filter(move |&view| view != View::Backups || backups)
}

/// Trouble in a view that is closed.
fn attention_dot(level: crate::backups::Level, s: &State, k: &Kit) -> El {
    let theme = &s.ui.scheme(true).colors;
    let ink = match level {
        crate::backups::Level::Danger => color(theme.status_danger),
        _ => color(theme.status_warning),
    };
    let _ = k;
    el().key("backup-attention")
        .absolute(17.0, 4.0)
        .size(6.0, 6.0)
        .radius(3.0)
        .fill(ink)
        .label("Backups need attention")
}

pub fn sidebar(s: &State, cx: &Cx<State>, theme: &Colors, k: &Kit) -> El {
    let width = resize::width(s, cx, Side::Left);
    // Switching to a workspace without backups leaves its view.
    let view = match s.view {
        View::Backups if !crate::backups::enabled(s) => View::Workspace,
        view => view,
    };
    let (title, buttons, body) = match view {
        View::Workspace => files(s, theme, k),
        View::Workspaces => (
            "Workspaces".into(),
            vec![
                tool(
                    "open-workspace",
                    "Open a folder",
                    &icons::FOLDER_OPEN,
                    false,
                    k,
                )
                .on_press(commands::open_workspace),
            ],
            scroll(workspaces(s, theme, k)),
        ),
        View::Outline => (
            "On this page".into(),
            Vec::new(),
            scroll(outline::view(s, theme, k)),
        ),
        View::Backlinks => (
            "Backlinks".into(),
            Vec::new(),
            scroll(backlinks::view(s, k)),
        ),
        View::Search | View::Tags => (
            view.label().into(),
            (view == View::Search)
                .then(|| {
                    tool(View::Tags.key(), "Tags", View::Tags.icon(), false, k).on_press(show_tags)
                })
                .into_iter()
                .collect(),
            search::view(s, theme, k),
        ),
        View::Backups => (
            view.label().into(),
            crate::backups::panel::header(s, theme),
            crate::backups::panel::view(s, theme, k),
        ),
    };
    // The moving clip reveals a full-size pane. Never fade a new subtree over the window clear colour.
    let lower = s.ui.prefs.lowercase_ui;
    let mut pane = Sidebar::new()
        .label(ui::case(lower, view.label()))
        .inset(0.0)
        .header_padding(metrics::SPACE_2, metrics::SPACE_1)
        .header(heading(&ui::case(lower, title), buttons, k))
        .body(body);
    // A waiting update is a row at the foot, under whatever view is up.
    if let Some(update) = crate::update::row(s, k) {
        pane = pane.footer(update);
    }
    let mut pane = pane
        .build(k)
        .key("files")
        .w(width)
        .fill(color(theme.sidebar));
    if !s.sidebar {
        pane = pane.inert().a11y_hidden();
    }
    let target = if s.sidebar { width } else { 0.0 };
    let slot = row()
        .key("sidebar-slot")
        .h_full()
        .min_w(0.0)
        .justify_end()
        .clip_x()
        .fill(color(theme.sidebar))
        .child(pane);
    let slot = if s.sidebar_resize.is_active(Side::Left) && s.sidebar {
        slot.w(target)
    } else {
        slot.animated_width(target, ui::ease_out(motion::PANE_MS))
    };
    if s.sidebar {
        slot.child(resize::handle(s, cx, theme, Side::Left, width))
    } else {
        slot
    }
}

pub fn right(s: &State, cx: &Cx<State>, theme: &Colors, k: &Kit) -> El {
    let width = resize::width(s, cx, Side::Right);
    let body = match s.right_view {
        Some(View::Outline) => scroll(outline::view(s, theme, k)).key("right-sidebar-scroll"),
        Some(View::Backlinks) => scroll(backlinks::view(s, k)).key("right-sidebar-scroll"),
        Some(View::Search | View::Tags) => search::view(s, theme, k),
        _ => col(),
    };
    let title = s.right_view.map_or("Right sidebar", View::label);
    let anchor = cx
        .layout("right-sidebar-views")
        .map(|[x, y, _, h]| PointerPress { x, y: y + h });
    let views = tool(
        "right-sidebar-views",
        "Right sidebar views",
        &icons::ELLIPSIS,
        false,
        k,
    )
    .on_press(move |s: &mut State, tx: &mut Tx| {
        if let Some(at) = anchor.or_else(|| tx.press_point().map(|point| point.window())) {
            menus::open(s, Target::RightSidebar, at);
        }
    });
    let mut pane = Sidebar::new()
        .label(title)
        .inset(0.0)
        .header_padding(metrics::SPACE_2, metrics::SPACE_1)
        .header(heading(title, vec![views], k))
        .body(body)
        .build(k)
        .key("right-sidebar")
        .w(width)
        .fill(color(theme.sidebar));
    if !s.right_sidebar {
        pane = pane.inert().a11y_hidden();
    }
    let target = if s.right_sidebar { width } else { 0.0 };
    let slot = row()
        .key("right-sidebar-slot")
        .h_full()
        .min_w(0.0)
        .clip_x()
        .fill(color(theme.sidebar))
        .child(pane);
    let slot = if s.sidebar_resize.is_active(Side::Right) && s.right_sidebar {
        slot.w(target)
    } else {
        slot.animated_width(target, ui::ease_out(motion::PANE_MS))
    };
    if s.right_sidebar {
        slot.child(resize::handle(s, cx, theme, Side::Right, width))
    } else {
        slot
    }
}

fn scroll(body: El) -> El {
    col()
        .key("sidebar-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
}

fn heading(title: &str, buttons: Vec<El>, k: &Kit) -> El {
    row()
        .w_full()
        .h(metrics::SIDEBAR_SECTION_HEIGHT)
        .pl(metrics::SPACE_4)
        .pr(metrics::SPACE_2)
        .center_y()
        .child(
            text(title)
                .font(TextStyle::new(type_scale::SM, 500.0).family(SANS))
                .color(k.c.text_muted)
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(spacer())
        .children(buttons)
}

/// A muted line inside a view.
fn note(label: impl Into<String>, k: &Kit) -> El {
    text(label.into())
        .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(18.0))
        .color(k.c.text_muted)
        .px(metrics::SPACE_4)
        .py(metrics::SPACE_1)
        .wrap()
}

/// What a view says when it has nothing to list (`PanelMessage`).
fn message(glyph: &'static Icon, title: &str, detail: &str, k: &Kit) -> El {
    col()
        .w_full()
        .items_center()
        .px(metrics::SPACE_4)
        .pt(metrics::SPACE_6)
        .gap(metrics::SPACE_2)
        .child(
            icon(glyph, 24.0)
                .color(k.c.icon_muted)
                .opacity(0.65)
                .a11y_hidden(),
        )
        .child(
            text(title)
                .font(TextStyle {
                    weight: 500.0,
                    ..UI
                })
                .color(k.c.text_base)
                .align(rune::Align::Center),
        )
        .children((!detail.is_empty()).then(|| {
            text(detail)
                .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(18.0))
                .color(k.c.text_muted)
                .align(rune::Align::Center)
                .wrap()
        }))
}

/// The open workspace's tree, or the loose notes opened this session.
fn files(s: &State, theme: &Colors, k: &Kit) -> (String, Vec<El>, El) {
    let open_workspace = tool(
        "open-workspace",
        &commands::with_shortcut(s, "Open folder", "open-workspace"),
        &icons::FOLDER_OPEN,
        false,
        k,
    )
    .on_press(commands::open_workspace);
    if let Some(ws) = &s.workspace {
        let buttons = vec![
            tool("new-file", "New file", &icons::FILE_PLUS, false, k)
                .on_press(|s: &mut State, tx: &mut Tx| s.create_entry("", false, tx)),
            tool("new-folder", "New folder", &icons::FOLDER_PLUS, false, k)
                .on_press(|s: &mut State, tx: &mut Tx| s.create_entry("", true, tx)),
            open_workspace,
        ];
        let body = if ws.tree.is_empty() {
            col()
                .key("workspace-empty")
                .w_full()
                .grow(1.0)
                .on_secondary_press(|s: &mut State, at, _: &mut Tx| {
                    menus::open(s, Target::Root, at)
                })
                .child(note("No files to show in this folder.", k))
        } else {
            workspace::tree(s, theme, k)
        };
        return (ws.name.clone(), buttons, body);
    }
    let samples = !s.notes.is_empty() && s.notes.iter().all(|n| matches!(n.origin, Origin::Sample));
    let title = if samples {
        "Sample notes"
    } else {
        "Session notes"
    };
    let buttons = vec![
        tool(
            "open-file",
            &commands::with_shortcut(s, "Open notes", "open"),
            &icons::FILE_TEXT,
            false,
            k,
        )
        .on_press(commands::open),
        tool(
            "new-note",
            &commands::with_shortcut(s, "New note", "new"),
            &icons::FILE_PLUS,
            false,
            k,
        )
        .on_press(State::new_note),
        open_workspace,
    ];
    (title.into(), buttons, scroll(session(s, samples, theme, k)))
}

fn session(s: &State, samples: bool, theme: &Colors, k: &Kit) -> El {
    let mut list = col().w_full();
    let hide_ext = s.ui.prefs.hide_md_extensions;
    let hide_icons = s.ui.prefs.hide_md_icons;
    for (i, note) in s.notes.iter().enumerate() {
        let selected = s.active_note() == Some(i);
        let picked = s.is_note_picked(i);
        let group = s.picked_notes();
        let label = ui::display_name(&note.title, hide_ext);
        let mut item = SidebarRow::new(label)
            .height(metrics::SIDEBAR_ROW_HEIGHT)
            .selected(selected || picked)
            .on_select(move |s: &mut State, tx| s.select_note(i, tx));
        if !(hide_icons && ui::is_md(&note.title)) {
            item = item.icon(icons::for_file(&note.title));
        }
        if note.changed() {
            item = item.trailing(ui::unsaved_dot(k).key(format!("file-{i}-unsaved")));
        } else if !samples && matches!(note.origin, Origin::Sample) {
            item = item.detail("Sample");
        }
        let mut row = item
            .build(k)
            .key(format!("file-{i}"))
            .radius(0.0)
            .pl(metrics::SPACE_4)
            .pr(metrics::SPACE_3)
            .on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
                let target = if s.is_note_picked(i) {
                    Target::Notes(s.picked_notes())
                } else {
                    s.clear_picked();
                    Target::Note(i)
                };
                menus::open(s, target, at);
            });
        if let Origin::File(path) = &note.origin {
            row = row.help(path.display().to_string());
        }
        if !group.is_empty() {
            if picked {
                row = crate::explorer::mark(row, true, color(theme.active));
            }
        } else if selected {
            row = ui::selected(row, SELECTION, color(theme.active), 0.0);
        }
        list = list.child(row);
    }
    list
}

fn workspaces(s: &State, theme: &Colors, k: &Kit) -> El {
    if s.recent.is_empty() {
        return note("No workspaces yet. Open a folder to add it here.", k);
    }
    let mut list = col().w_full();
    for (i, path) in s.recent.iter().enumerate() {
        let selected = s.workspace.as_ref().is_some_and(|ws| ws.root == *path);
        let (open, target) = (path.clone(), path.clone());
        let mut row = SidebarRow::new(workspace::folder_name(path))
            .icon(&icons::FOLDER_OPEN)
            .height(metrics::SIDEBAR_ROW_HEIGHT)
            .selected(selected)
            .on_select(move |s: &mut State, tx: &mut Tx| s.switch_workspace(&open, tx))
            .build(k)
            .key(format!("workspace-{i}"))
            .help(path.display().to_string())
            .radius(0.0)
            .pl(metrics::SPACE_4)
            .pr(metrics::SPACE_3)
            .on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
                menus::open(s, Target::Workspace(target.clone()), at);
            });
        if selected {
            row = ui::selected(row, SELECTION, color(theme.active), 0.0);
        }
        list = list.child(row);
    }
    list
}

/// A capture of the Backlinks view over a small workspace.
pub fn backlinks_scene(s: &mut State) {
    s.workspace_scene(false);
    if let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) {
        let _ = s.open_file(&root.join("Reading list.md"));
        s.view = View::Backlinks;
    }
}

pub fn outline_scene(s: &mut State) {
    s.samples();
    s.view = View::Outline;
}

pub fn right_scene(s: &mut State) {
    s.workspace_scene(false);
    s.right_sidebar = true;
    s.right_view = Some(View::Outline);
}
