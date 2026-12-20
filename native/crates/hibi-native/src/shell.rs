//! The window around the note: title bar, new-tab page, status bar and quit prompt.

use hibi_theme::{Colors, metrics, motion, type_scale};
use rune::{Cx, El, Icon, ScrollSpec, TextStyle, Tx, col, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, Dialog, Kit, glyphs,
    shell::{TabItem, TabItemStatus, TabOrientation, TabOverflow, TabStrip, TabWords},
};

use crate::{
    SANS, State, TITLEBAR_HEIGHT, UI, color, commands, icons,
    menus::{self, Target},
    session::Tab,
    sidebar, status,
    ui::{self, tool},
    workspace::folder_name,
};

pub fn confirm_quit(k: &Kit, overlays: &mut Vec<El>) {
    let actions = row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new("Cancel")
                .on_press(State::cancel_exit)
                .build(k)
                .key("cancel-quit"),
        )
        .child(
            Button::new("Discard and quit")
                .variant(ButtonVariant::Danger)
                .on_press(|_: &mut State, tx: &mut Tx| tx.quit())
                .build(k)
                .key("discard-quit"),
        );
    Dialog::alert("confirm-quit", "Discard unsaved edits?")
        .description(
            "Quitting will discard edits that aren’t saved, including edits in closed tabs.",
        )
        .open(true)
        .width(400.0)
        .fit()
        .close_button(false)
        .on_close_tx(State::cancel_exit)
        .child(actions)
        .build(k, overlays);
}

/// The title bar: the sidebar's views and toggle beside the traffic lights, then the tabs, the
/// note's views, Quick open and Settings, as in `Titlebar.tsx`.
pub fn header(s: &State, cx: &mut Cx<State>, theme: &Colors, k: &Kit) -> El {
    let chrome = cx.chrome_insets();
    let leading = (chrome.leading + metrics::SPACE_2).max(80.0);
    let width = if s.sidebar || s.ui.open {
        metrics::SIDEBAR_WIDTH
    } else {
        leading + 36.0
    };
    let mut controls = row()
        .key("file-controls")
        .animated_width(width, ui::ease_out(motion::PANE_MS))
        .h_full()
        // Keep the first button's fill clear of the traffic lights.
        .pl(leading + metrics::SPACE_1)
        .pr(metrics::SPACE_2)
        .center_y()
        .clip_x();
    if !s.ui.open {
        let toggle = commands::with_shortcut(
            s,
            if s.sidebar {
                "Hide sidebar"
            } else {
                "Show sidebar"
            },
            "toggle-sidebar",
        );
        controls = controls
            .children(s.sidebar.then(|| sidebar::controls(s, k)))
            .child(spacer())
            .child(
                tool("files-toggle", &toggle, &icons::PANEL_LEFT, s.sidebar, k)
                    .on_press(commands::toggle_sidebar),
            );
    }
    let bar = row()
        .key("toolbar")
        .w_full()
        .h(TITLEBAR_HEIGHT)
        .pr(chrome.trailing.max(metrics::TITLEBAR_EDGE_INSET))
        .gap(metrics::SPACE_3)
        .center_y()
        .window_drag()
        .fill(color(theme.surface))
        .child(controls);
    if s.ui.open {
        return bar.child(
            text("Settings")
                .key("settings-title")
                .font(UI)
                .color(color(theme.muted)),
        );
    }
    let quick = commands::with_shortcut(s, "Quick open", "quick-open");
    let settings = commands::with_shortcut(s, "Settings", "settings");
    bar.child(tabs(s, cx, k))
        .children(s.active_note().is_some().then(|| views(s, k)))
        .child(
            row()
                .key("app-controls")
                .gap(2.0)
                .center_y()
                .child(
                    tool(
                        "quick-open",
                        &quick,
                        &icons::FILE_SEARCH,
                        s.palette.is_open(),
                        k,
                    )
                    .on_press(crate::palette::quick_open),
                )
                .child(
                    tool("open-settings", &settings, &icons::SETTINGS, false, k)
                        .on_press(crate::settings::toggle),
                ),
        )
}

/// What is left of the title bar in zen mode: somewhere to drag the window and a way out.
pub fn zen_bar(theme: &Colors, k: &Kit) -> El {
    row()
        .key("zen-bar")
        .w_full()
        .h(TITLEBAR_HEIGHT)
        .px(metrics::TITLEBAR_EDGE_INSET)
        .center_y()
        .justify_end()
        .window_drag()
        .fill(color(theme.background))
        .child(
            tool("exit-zen", "Exit zen mode", &glyphs::CLOSE, false, k).on_press(State::toggle_zen),
        )
}

fn views(s: &State, k: &Kit) -> El {
    let normal = commands::with_shortcut(s, "Normal view", "normal");
    let source = commands::with_shortcut(s, "Source view", "markdown");
    row()
        .key("views")
        .gap(2.0)
        .center_y()
        .child(
            tool("preview-toggle", &normal, &icons::FILE_TEXT, !s.source, k)
                .on_press(|s: &mut State, tx: &mut Tx| s.show_source(false, tx)),
        )
        .child(
            tool("source-toggle", &source, &icons::CODE, s.source, k)
                .on_press(|s: &mut State, tx: &mut Tx| s.show_source(true, tx)),
        )
}

fn tabs(s: &State, cx: &Cx<State>, k: &Kit) -> El {
    let active = s.active.map(Tab::key);
    let other_names: Vec<String> = s.others.iter().map(|path| folder_name(path)).collect();
    let items = s.tabs.iter().map(|&tab| {
        let (title, changed) = match tab {
            Tab::Note(i) => (s.notes[i].title.as_str(), s.notes[i].changed()),
            Tab::Blank(_) => ("New tab", false),
            Tab::Other(i) => (other_names[i].as_str(), false),
        };
        TabItem::new(tab.key(), title)
            .icon(&icons::FILE_TEXT)
            .status(changed.then_some(TabItemStatus::Unread))
            .close_label(format!("Close {title}"))
            .decorate(move |el, _| {
                el.on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
                    menus::open(s, Target::Tab(tab), at);
                })
            })
    });
    let plus = tool(
        "new-tab",
        &commands::with_shortcut(s, "New tab", "new-tab"),
        &glyphs::PLUS,
        false,
        k,
    )
    .on_press(State::new_tab);
    TabStrip::new("tabs", TabOrientation::Horizontal)
        .tabs(items)
        .active(active.as_deref())
        .label("Documents")
        .words(TabWords {
            unread: "Unsaved changes",
            ..Default::default()
        })
        .row_height(metrics::CONTROL_HEIGHT)
        .tab_radius(metrics::RADIUS_CONTROL)
        .gap(metrics::SPACE_1)
        .overflow(TabOverflow::Scroll { fade_width: 12.0 })
        .tab_min_width(72.0)
        .tab_max_width(200.0)
        .viewport_width(cx.layout_size("tabs").map(|size| size[0]))
        .drag_state(&s.drag, |s: &mut State| &mut s.drag)
        .on_reorder(State::reorder)
        .on_select(State::select_tab)
        .on_close(State::close_tab)
        .trailing_action(plus)
        .build(k)
}

/// The page of a new tab, and of a window with no tabs (`BlankTabPage.tsx`). Known workspaces
/// follow in a list of their own.
pub fn welcome(s: &State, theme: &Colors, k: &Kit) -> El {
    let action = |key: &str, title: &str, command: &str, glyph: &'static Icon| {
        row()
            .key(key)
            .role("button")
            .label(title)
            .focusable(true)
            .w_full()
            .h(36.0)
            .px(metrics::SPACE_3)
            .gap(metrics::SPACE_2)
            .center_y()
            .radius(metrics::RADIUS_CONTROL)
            .hover(k.c.hover)
            .press_fill(k.c.pressed)
            .child(icon(glyph, metrics::ICON_SIZE).color(color(theme.muted)))
            .child(
                text(title)
                    .font(UI)
                    .color(color(theme.ink))
                    .truncate()
                    .min_w(0.0)
                    .shrink(),
            )
            .child(spacer())
            .children(commands::keybind(s, command, k))
    };
    let mut actions = col()
        .key("welcome-actions")
        .w(300.0)
        .gap(metrics::SPACE_1)
        .child(
            action(
                "welcome-quick",
                "Open a page",
                "quick-open",
                &icons::FILE_SEARCH,
            )
            .on_press(crate::palette::quick_open),
        )
        .child(
            action("welcome-new", "Create a new page", "new", &icons::FILE_PLUS)
                .on_press(State::new_note),
        )
        .child(
            action(
                "welcome-workspace",
                "Open workspace…",
                "open-workspace",
                &icons::FOLDER_OPEN,
            )
            .on_press(commands::open_workspace),
        )
        .child(
            action("welcome-open", "Open notes…", "open", &icons::FILE_TEXT)
                .on_press(commands::open),
        );
    if s.notes.is_empty() && s.active.is_none() && s.workspace.is_none() {
        actions = actions.child(
            action("samples", "Try sample notes", "", &icons::FILE_TEXT).on_press(
                |s: &mut State, tx: &mut Tx| {
                    s.samples();
                    s.focus_active(tx);
                },
            ),
        );
    }
    let mut body = col()
        .key("welcome")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .center()
        .fill(color(theme.background))
        .child(actions);
    if !s.recent.is_empty() {
        let mut recent = col()
            .key("recent-workspaces")
            .w(300.0)
            .mt(metrics::SPACE_6)
            .shrink()
            .min_h(0.0)
            .max_h(200.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                text("Recent workspaces")
                    .font(TextStyle::new(type_scale::SM, 400.0).family(SANS))
                    .color(color(theme.muted))
                    .pl(metrics::SPACE_3)
                    .mb(metrics::SPACE_2),
            );
        for (i, path) in s.recent.iter().enumerate() {
            let (open, target) = (path.clone(), path.clone());
            recent = recent.child(
                action(
                    &format!("recent-{i}"),
                    &folder_name(path),
                    "",
                    &icons::FOLDER,
                )
                .help(path.display().to_string())
                .on_press(move |s: &mut State, tx: &mut Tx| s.switch_workspace(&open, tx))
                .on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
                    menus::open(s, Target::Workspace(target.clone()), at);
                }),
            );
        }
        body = body.child(recent);
    }
    body
}

/// The bar under the page: the word-count addon's item, or why something just failed. A failure
/// shows even when the bar is turned off. Unsaved changes are the dot on the note's tab.
pub fn footer(s: &State, theme: &Colors) -> Option<El> {
    let counted = s.active_note().filter(|_| s.ui.prefs.status_bar && !s.zen);
    if counted.is_none() && s.error.is_none() {
        return None;
    }
    let small = TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(15.4);
    let count = counted.map(|i| {
        let counts = s.ui.counter.borrow_mut().count(i, &s.notes[i].edit.text);
        row()
            .key("word-count")
            .role("status")
            .help(status::TOOLTIP)
            .min_h(22.0)
            .px(metrics::SPACE_2)
            .py(2.0)
            .center_y()
            .radius(metrics::RADIUS_CONTROL)
            .border(1.0, color(theme.border))
            .fill(color(theme.surface))
            .child(
                text(status::label(counts))
                    .key("word-count-label")
                    .font(small)
                    .color(color(theme.muted)),
            )
    });
    let error = s.error.as_ref().map(|error| {
        text(error.clone())
            .key("status-detail")
            .role("alert")
            .font(small)
            .color(color(theme.status_danger))
            .truncate()
            .shrink()
            .min_w(0.0)
    });
    Some(
        row()
            .key("statusbar")
            .w_full()
            .h(metrics::STATUS_BAR_HEIGHT)
            .px(metrics::SPACE_2)
            .gap(metrics::SPACE_2)
            .center_y()
            .fill(color(theme.background))
            .children(count)
            .child(spacer())
            .children(error),
    )
}
