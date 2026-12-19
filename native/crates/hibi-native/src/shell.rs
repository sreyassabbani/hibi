//! Hibi's shell metrics and palette apply to Rune Kit's controls in one place.

use hibi_theme::{Appearance, Colors, Colorscheme, metrics, motion, type_scale};
use rune::{Color, Curve, Cx, Easing, El, Icon, TextStyle, Tx, col, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, Dialog, Kit, glyphs,
    shell::{
        Sidebar, SidebarRow, TabItem, TabItemStatus, TabOrientation, TabOverflow, TabStrip,
        TabWords,
    },
};

use crate::{
    SANS, State, TITLEBAR_HEIGHT, UI, color, commands,
    session::{Origin, Tab},
    status, workspace,
};

static PANEL: Icon = Icon {
    name: "hibi-sidebar",
    view: 16.0,
    body: r#"<rect x="1.5" y="2" width="13" height="12" rx="2" fill="none" stroke="currentColor"/><path d="M6 2v12" stroke="currentColor"/>"#,
};
static SOURCE: Icon = Icon {
    name: "hibi-source",
    view: 16.0,
    body: r#"<path d="M5 4 1 8l4 4m6-8 4 4-4 4" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub fn kit(scheme: &Colorscheme) -> Kit {
    let theme = &scheme.colors;
    let mut k = Kit::neutral(scheme.appearance == Appearance::Dark);
    k.ty.ui = UI;
    k.ty.ui_compact = UI;
    k.ty.ui_medium = UI;
    k.c.bg_deep = color(theme.surface);
    k.c.layer_01 = color(theme.surface);
    k.c.scrim = color(theme.overlay);
    k.c.border_base = color(theme.border);
    k.c.bg_accent = color(theme.accent);
    k.c.border_focus = color(theme.accent);
    k.c.text_base = color(theme.ink);
    k.c.icon_base = color(theme.ink);
    k.c.text_muted = color(theme.muted);
    k.c.text_faint = color(theme.muted);
    k.c.icon_muted = color(theme.muted);
    k.c.pressed = color(theme.active);
    // Frappé shares its active and hover token. Reserve the solid fill for selection.
    k.c.hover = if theme.hover == theme.active {
        color(theme.active).alpha(0.5)
    } else if theme.hover == theme.surface {
        color(theme.active).alpha(0.4)
    } else {
        color(theme.hover)
    };
    k
}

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

fn pane_motion() -> Curve {
    let motion::CubicBezier(a, b, c, d) = motion::EASE_OUT_TOKEN;
    Curve::tween(motion::PANE_MS / 1000.0, Easing::cubic(a, b, c, d))
}

fn tool(key: &str, label: &str, glyph: &'static Icon, selected: bool, k: &Kit) -> El {
    let button = row()
        .key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .size(26.0, 26.0)
        .center()
        .radius(metrics::RADIUS_CONTROL)
        .child(
            icon(glyph, metrics::ICON_SIZE)
                .color(k.c.icon_base)
                .a11y_hidden(),
        );
    if selected {
        button.fill(k.c.pressed).a11y_selected(true)
    } else {
        button.hover(k.c.hover).press_fill(k.c.pressed)
    }
}

pub fn header(s: &State, cx: &mut Cx<State>, theme: &Colors, k: &Kit) -> El {
    let chrome = cx.chrome_insets();
    let leading = (chrome.leading + metrics::SPACE_2).max(80.0);
    let width = if s.sidebar {
        metrics::SIDEBAR_WIDTH.max(leading + 68.0)
    } else {
        leading + 36.0
    };
    let controls = row()
        .key("file-controls")
        .animated_width(width, pane_motion())
        .h_full()
        .pl(leading)
        .pr(metrics::SPACE_2)
        .center_y()
        .justify_end()
        .child(
            tool(
                "files-toggle",
                if s.sidebar {
                    "Hide sidebar (⌘/)"
                } else {
                    "Show sidebar (⌘/)"
                },
                &PANEL,
                s.sidebar,
                k,
            )
            .on_press(commands::toggle_sidebar),
        );

    let active = s.active.map(Tab::key);
    let items = s.tabs.iter().map(|&tab| {
        let (title, changed) = match tab {
            Tab::Note(i) => (s.notes[i].title.as_str(), s.notes[i].changed()),
            Tab::Blank(_) => ("New tab", false),
        };
        TabItem::new(tab.key(), title)
            .icon(&glyphs::FILE_TEXT)
            .status(changed.then_some(TabItemStatus::Unread))
            .close_label(format!("Close {title}"))
    });
    let plus = tool("new-tab", "New tab (⌘T)", &glyphs::PLUS, false, k).on_press(State::new_tab);
    let tabs = TabStrip::new("tabs", TabOrientation::Horizontal)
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
        .build(k);

    let mut bar = row()
        .key("toolbar")
        .w_full()
        .h(TITLEBAR_HEIGHT)
        .pr(chrome.trailing.max(metrics::TITLEBAR_EDGE_INSET))
        .gap(metrics::SPACE_3)
        .center_y()
        .window_drag()
        .fill(color(theme.surface))
        .child(controls)
        .child(tabs);
    if s.active_note().is_some() {
        let views = row()
            .key("views")
            .gap(2.0)
            .center_y()
            .child(
                tool(
                    "preview-toggle",
                    "Normal view",
                    &glyphs::FILE_TEXT,
                    !s.source,
                    k,
                )
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.source = false;
                    crate::editor_find::view_changed(s, tx);
                }),
            )
            .child(
                tool("source-toggle", "Source view", &SOURCE, s.source, k).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        s.source = true;
                        crate::editor_find::view_changed(s, tx);
                    },
                ),
            );
        bar = bar.child(views);
    }
    bar
}

fn heading(title: &str, buttons: impl IntoIterator<Item = El>, k: &Kit) -> El {
    row()
        .w_full()
        .h(metrics::SIDEBAR_SECTION_HEIGHT)
        .px(metrics::SPACE_2)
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

fn workspace_list(s: &State, name: &str, theme: &Colors, k: &Kit) -> Sidebar {
    let heading = heading(
        name,
        [
            tool("new-note", "New note (⌘N)", &glyphs::PLUS, false, k).on_press(State::new_note),
            tool(
                "open-workspace",
                "Open workspace (⌘⇧O)",
                &glyphs::FOLDER_OPEN,
                false,
                k,
            )
            .on_press(commands::open_workspace),
        ],
        k,
    );
    let list = Sidebar::new()
        .label("Workspace files")
        .inset(metrics::SPACE_2)
        .header_padding(metrics::SPACE_2, metrics::SPACE_1)
        .header(heading);
    if s.workspace_files().is_empty() && s.workspace.as_ref().is_some_and(|ws| ws.tree.is_empty()) {
        list.body(
            col()
                .key("workspace-empty")
                .items_center()
                .pt(metrics::SPACE_5)
                .child(
                    text("No files to show in this folder.")
                        .font(UI)
                        .color(k.c.text_muted),
                ),
        )
    } else {
        list.body(workspace::tree(s, theme, k))
    }
}

fn session_list(s: &State, k: &Kit) -> Sidebar {
    let samples = !s.notes.is_empty() && s.notes.iter().all(|n| matches!(n.origin, Origin::Sample));
    let heading = heading(
        if samples {
            "Sample notes"
        } else {
            "Session notes"
        },
        [
            tool("open-file", "Open notes (⌘O)", &glyphs::FILE_TEXT, false, k)
                .on_press(commands::open),
            tool(
                "open-workspace",
                "Open workspace (⌘⇧O)",
                &glyphs::FOLDER_OPEN,
                false,
                k,
            )
            .on_press(commands::open_workspace),
            tool("new-note", "New note (⌘N)", &glyphs::PLUS, false, k).on_press(State::new_note),
        ],
        k,
    );
    let mut list = Sidebar::new()
        .label("Session notes")
        // Native only: rows sit inset with rounded selection, unlike Electron's edge-to-edge rows.
        .inset(metrics::SPACE_2)
        .header_padding(metrics::SPACE_2, metrics::SPACE_1)
        .header(heading);
    for (i, note) in s.notes.iter().enumerate() {
        let selected = s.active_note() == Some(i);
        let mut item = SidebarRow::new(&note.title)
            .icon(&glyphs::FILE_TEXT)
            .height(metrics::SIDEBAR_ROW_HEIGHT)
            .selected(selected)
            .on_select(move |s: &mut State, tx| {
                s.open_note(i);
                s.focus_active(tx);
            });
        if note.changed() {
            item = item.trailing(
                text("•")
                    .font(UI)
                    .color(k.c.bg_accent)
                    .label("Unsaved changes"),
            );
        } else if !samples && matches!(note.origin, Origin::Sample) {
            item = item.detail("Sample");
        }
        let mut row = item
            .build(k)
            .key(format!("file-{i}"))
            .radius(metrics::RADIUS_CONTROL)
            .pl(metrics::SPACE_2)
            .pr(metrics::SPACE_1);
        if let Origin::File(path) = &note.origin {
            row = row.help(path.display().to_string());
        }
        if selected {
            row = row.hover(Color::TRANSPARENT).press(Color::TRANSPARENT);
        }
        list = list.child(row);
    }
    list
}

pub fn sidebar(s: &State, theme: &Colors, k: &Kit) -> El {
    let list = match &s.workspace {
        Some(ws) => workspace_list(s, &ws.name, theme, k),
        None => session_list(s, k),
    };
    // The moving clip reveals a full-size pane. Never fade a new subtree over the window clear colour.
    let mut pane = list
        .build(k)
        .key("files")
        .w(metrics::SIDEBAR_WIDTH)
        .fill(color(theme.sidebar));
    if !s.sidebar {
        pane = pane.inert().a11y_hidden();
    }
    row()
        .key("sidebar-slot")
        .h_full()
        .min_w(0.0)
        .animated_width(
            if s.sidebar {
                metrics::SIDEBAR_WIDTH
            } else {
                0.0
            },
            pane_motion(),
        )
        .justify_end()
        .clip_x()
        .fill(color(theme.sidebar))
        .child(pane)
}

pub fn welcome(s: &State, theme: &Colors) -> El {
    let action = |key: &str, title: &str, shortcut: &str, glyph: &'static Icon| {
        row()
            .key(key)
            .role("button")
            .label(title)
            .focusable(true)
            .w(248.0)
            .h(36.0)
            .px(metrics::SPACE_3)
            .gap(metrics::SPACE_2)
            .center_y()
            .radius(metrics::RADIUS_CONTROL)
            .hover_fill(color(theme.active))
            .child(icon(glyph, metrics::ICON_SIZE).color(color(theme.muted)))
            .child(text(title).font(UI).color(color(theme.ink)))
            .child(spacer())
            .child(text(shortcut).font(UI).color(color(theme.muted)))
    };
    let mut body = col()
        .key("welcome")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .center()
        .fill(color(theme.background))
        .child(
            text(if s.active.is_some() {
                "New tab"
            } else {
                "Hibi"
            })
            .font(TextStyle::new(24.0, 600.0).family(SANS))
            .color(color(theme.ink))
            .mb(metrics::SPACE_4),
        )
        .child(
            action(
                "welcome-workspace",
                "Open workspace…",
                "⌘⇧O",
                &glyphs::FOLDER_OPEN,
            )
            .on_press(commands::open_workspace),
        )
        .child(
            action("welcome-open", "Open notes…", "⌘O", &glyphs::FILE_TEXT)
                .on_press(commands::open),
        )
        .child(action("welcome-new", "New note", "⌘N", &glyphs::PLUS).on_press(State::new_note));
    if !s.recent.is_empty() {
        body = body.child(
            text("Recent workspaces")
                .font(UI)
                .color(color(theme.muted))
                .mt(metrics::SPACE_4)
                .mb(metrics::SPACE_1),
        );
        for (i, path) in s.recent.iter().enumerate() {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let path = path.clone();
            body = body.child(
                action(&format!("recent-{i}"), &name, "", &glyphs::FOLDER)
                    .help(path.display().to_string())
                    .on_press(
                        move |s: &mut State, tx: &mut Tx| match s.open_workspace(&path) {
                            Ok(()) => s.focus_active(tx),
                            Err(e) => {
                                s.error = Some(format!("Couldn’t open {}. {e}", path.display()))
                            }
                        },
                    ),
            );
        }
    }
    if s.notes.is_empty() {
        body = body.child(
            action("samples", "Try sample notes", "", &glyphs::FILE_TEXT).on_press(
                |s: &mut State, tx: &mut Tx| {
                    s.samples();
                    s.focus_active(tx);
                },
            ),
        );
    }
    body
}

/// Electron's status bar: pills that flow from the left on the editor background. The one item
/// native has so far is the word-count addon's, plus the note's location on the right.
pub fn footer(s: &State, theme: &Colors) -> El {
    let small = TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(15.4);
    let mut bar = row()
        .key("statusbar")
        .w_full()
        .h(metrics::STATUS_BAR_HEIGHT)
        .px(metrics::SPACE_2)
        .gap(metrics::SPACE_2)
        .center_y()
        .fill(color(theme.background));
    if let Some(i) = s.active_note() {
        let counts = s.ui.counter.borrow_mut().count(i, &s.notes[i].edit.text);
        bar = bar.child(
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
                ),
        );
    }
    let (label, ink) = if let Some(error) = &s.error {
        (error.clone(), color(theme.status_danger))
    } else {
        (
            s.active_note()
                .map(|i| s.notes[i].location())
                .unwrap_or_default(),
            color(theme.muted),
        )
    };
    bar.child(spacer())
        .child(
            text(label)
                .key("status-detail")
                .font(small)
                .color(ink)
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(
            text(save_state(s))
                .key("save-state")
                .font(small)
                .color(color(theme.muted)),
        )
}

fn save_state(s: &State) -> &'static str {
    match s.active_note().map(|i| &s.notes[i]) {
        Some(note) if matches!(note.origin, Origin::File(_)) => {
            if note.changed() {
                "Unsaved changes"
            } else {
                "Saved"
            }
        }
        Some(_) => "Not saved to a file. Press ⌘S to save.",
        None => "",
    }
}
