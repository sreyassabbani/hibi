//! The window around the note: title bar, new-tab page, status bar and quit prompt.

use hibi_theme::{Colors, metrics, motion, type_scale};
use rune::{Color, Cx, El, Icon, ScrollSpec, TextStyle, Tx, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, Dialog, Kit,
    shell::{TabDensity, TabItem, TabItemStatus, TabOrientation, TabOverflow, TabStrip, TabWords},
};

use crate::{
    SANS, State, TITLEBAR_HEIGHT, UI, color, commands, icons,
    menus::{self, Target},
    panes::Side,
    session::Tab,
    sidebar, status,
    tab_groups::{self, Slot},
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
            crate::ui::danger_button(k, "Discard and quit")
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.recovery.discard_written();
                    s.flush_writes();
                    tx.quit();
                })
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
pub fn header(
    s: &State,
    cx: &mut Cx<State>,
    theme: &Colors,
    k: &Kit,
    overlays: &mut Vec<El>,
) -> El {
    let chrome = cx.chrome_insets();
    let leading = (chrome.leading + metrics::SPACE_2).max(80.0);
    let edge = chrome.trailing.max(metrics::TITLEBAR_EDGE_INSET);
    // Settings and the editor replace each other. Their title bars must not
    // share a live width, even when a sidebar slide was still in flight.
    let bar = row()
        .w_full()
        .h(TITLEBAR_HEIGHT)
        .gap(metrics::SPACE_3)
        .center_y()
        .window_drag()
        .fill(color(theme.background));
    if s.ui.open {
        return bar
            .key("settings-toolbar")
            .pr(edge)
            .child(
                row()
                    .key("file-controls")
                    .w(sidebar::resize::width(s, cx, sidebar::resize::Side::Left))
                    .h_full()
                    .fill(color(theme.sidebar)),
            )
            .child(crate::settings::title(s, theme));
    }
    let width = if s.sidebar {
        sidebar::resize::width(s, cx, sidebar::resize::Side::Left)
    } else {
        leading + 36.0
    };
    let toggle = commands::with_shortcut(
        s,
        if s.sidebar {
            "Hide sidebar"
        } else {
            "Show sidebar"
        },
        "toggle-sidebar",
    );
    let motion = if s.sidebar_resize.is_active(sidebar::resize::Side::Left) {
        rune::Anim::INSTANT
    } else {
        ui::ease_out(motion::PANE_MS).into()
    };
    let controls = row()
        .key("file-controls")
        .animated_width(width, motion)
        .h_full()
        .children(
            s.sidebar
                .then(|| sidebar::resize::top_line(s, theme, sidebar::resize::Side::Left))
                .flatten(),
        )
        .fill(color(if s.sidebar {
            theme.sidebar
        } else {
            theme.background
        }))
        .pl(leading + metrics::SPACE_1)
        .pr(metrics::SPACE_2)
        .center_y()
        .clip_x()
        .children(s.sidebar.then(|| sidebar::controls(s, k)))
        .child(spacer())
        .child(
            tool("files-toggle", &toggle, &icons::PANEL_LEFT, s.sidebar, k)
                .on_press(commands::toggle_sidebar),
        );
    let bar = bar.key("toolbar").child(controls);
    let quick = commands::with_shortcut(s, "Quick open", "quick-open");
    let settings = commands::with_shortcut(s, "Settings", "settings");
    let right = commands::with_shortcut(s, "Toggle right sidebar", "toggle-right-sidebar");
    // Over an open right sidebar, its toggle sits at the sidebar's colour, which runs to the top.
    let right_open = s.right_sidebar && !s.zen;
    let right_width = if right_open {
        sidebar::resize::width(s, cx, sidebar::resize::Side::Right)
    } else {
        0.0
    };
    let right_toggle = tool(
        "right-sidebar-toggle",
        &right,
        &icons::PANEL_RIGHT,
        s.right_sidebar,
        k,
    )
    .on_press(sidebar::toggle_right);
    let right_slot = row().key("right-controls");
    let right_slot = if s.sidebar_resize.is_active(sidebar::resize::Side::Right) {
        right_slot.w(right_width)
    } else {
        right_slot.animated_width(right_width, ui::ease_out(motion::PANE_MS))
    };
    let right_slot = right_slot
        .h_full()
        .clip_x()
        .justify_end()
        .center_y()
        .fill(color(theme.sidebar));
    let (inline_toggle, right_slot) = if right_open {
        let line = sidebar::resize::top_line(s, theme, sidebar::resize::Side::Right);
        (
            None,
            Some(right_slot.pr(edge).children(line).child(right_toggle)),
        )
    } else {
        (Some(right_toggle), None)
    };
    bar.pr(if right_open { 0.0 } else { edge })
        .child(tabs(s, cx, k, overlays))
        .children(
            s.active_note()
                .is_some()
                .then(|| crate::panes::view_buttons(s, k)),
        )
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
                )
                .children(inline_toggle),
        )
        .children(right_slot)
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
            tool("exit-zen", "Exit zen mode", &icons::CLOSE, false, k).on_press(State::toggle_zen),
        )
}

fn tabs(s: &State, cx: &Cx<State>, k: &Kit, overlays: &mut Vec<El>) -> El {
    let active = s.active.map(Tab::key);
    let hide_ext = s.ui.prefs.hide_md_extensions;
    let hide_icons = s.ui.prefs.hide_md_icons;
    let slots = s.strip_items();
    let theme = &s.ui.scheme(cx.system_dark()).colors;
    let (idle, idle_hover) = ui::idle_tab(theme);
    let dragging = s.drag.dragging().and_then(|at| slots.get(at).copied());
    let items: Vec<_> = slots
        .iter()
        .map(|&slot| {
            let tab = match slot {
                Slot::Tab(tab) => tab,
                Slot::Group(id) => return tab_groups::item(s, cx, id, theme),
            };
            let (raw_title, changed) = &s.tab_title(tab);
            let i = s.tabs.iter().position(|&t| t == tab).unwrap_or_default();
            // A pair comes apart while one of its tabs is dragged.
            let half = s.split_half(i).filter(|&(side, _)| {
                let other = if side == Side::Left { i + 1 } else { i - 1 };
                let half = [tab, s.tabs[other]].map(Slot::Tab);
                dragging.is_none_or(|dragged| !half.contains(&dragged))
            });
            let is_note = matches!(tab, Tab::Note(_));
            let title = ui::display_name(raw_title, is_note && hide_ext).to_owned();
            let self_split = s
                .split_of(tab)
                .is_some_and(|(sp, _)| sp.tabs[0] == sp.tabs[1]);
            let (joins_left, joins_right) = tab_groups::tab_joins(s, &slots, tab);
            let line = tab_groups::line(s, &slots, tab, tab_groups::JOIN_GAP, theme);
            let in_group = s.lined_group(&slots, tab).is_some();
            let mut item = TabItem::new(tab.key(), title.clone())
                .status(changed.then_some(TabItemStatus::Unread))
                .close_label(format!("Close {title}"));
            let pinned = s.is_pinned(tab);
            let bare = !pinned && !self_split && is_note && hide_icons && ui::is_md(raw_title);
            if pinned {
                // Icons alone would make every pinned note look the same.
                item = item.pinned(true).avatar(initial(&title, k));
            } else if self_split {
                item = item.icon(&icons::COLUMNS);
            } else if bare {
                // Rune draws a placeholder without one. `flush_left` takes its space back.
                item = item.avatar(el().size(0.0, 0.0));
            } else {
                item = item.icon(icons::for_file(raw_title));
            }
            let picked = s.is_tab_picked(tab);
            if ui_width(&title) < SHORT_TITLE {
                item = item.width(MIN_TAB);
            }
            item.decorate(move |el, density| {
                let el = if bare && density != TabDensity::IconOnly {
                    flush_left(el)
                } else {
                    el
                };
                let mut el = el.fill(idle).hover(if picked || s.active == Some(tab) {
                    Color::TRANSPARENT
                } else {
                    idle_hover
                });
                tab_content(&mut el, picked, color(theme.ink));
                let group_round = if in_group {
                    tab_groups::group_corners(joins_left, joins_right)
                } else {
                    [metrics::RADIUS_CONTROL; 4]
                };
                let split_round =
                    half.map_or([metrics::RADIUS_CONTROL; 4], |(side, _)| corners(side));
                let round = [
                    group_round[0].min(split_round[0]),
                    group_round[1].min(split_round[1]),
                    group_round[2].min(split_round[2]),
                    group_round[3].min(split_round[3]),
                ];
                let tight_left = joins_left || matches!(half, Some((Side::Right, _)));
                let el = join_with(el, round, tight_left);
                let el = crate::tab_motion::tab(s, tab, el, theme, round);
                let el = if in_group {
                    tab_groups::inset_tab(el, idle, idle_hover, round)
                } else {
                    el
                };
                let el = el.children(line);
                el.on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
                    // Outside the selection, the menu is that tab's alone, and the selection stays.
                    let target = if s.is_tab_picked(tab) {
                        Target::Tabs(s.picked_tabs())
                    } else {
                        Target::Tab(tab)
                    };
                    menus::open(s, target, at);
                })
            })
        })
        .collect();
    let plus = tool(
        "new-tab",
        &commands::with_shortcut(s, "New tab", "new-tab"),
        &icons::PLUS,
        false,
        k,
    )
    .on_press(State::new_tab);
    let plus = crate::tab_motion::follower(plus);
    let fade = 12.0;
    let max_tab_width = cx
        .layout_with("tabs", move |[_, _, width, _]| {
            (width - metrics::CONTROL_HEIGHT - metrics::SPACE_1 - 2.0 * fade).clamp(44.0, 200.0)
        })
        .unwrap_or(200.0);
    let strip = TabStrip::new("tabs", TabOrientation::Horizontal)
        .tabs(items)
        .active(active.as_deref())
        .label("Documents")
        .fill(color(theme.background))
        .words(TabWords {
            unread: "Unsaved changes",
            ..Default::default()
        })
        .row_height(metrics::CONTROL_HEIGHT)
        .tab_radius(metrics::RADIUS_CONTROL)
        .gap(metrics::SPACE_1)
        .overflow(TabOverflow::Scroll { fade_width: fade })
        .overflow_chevrons(false)
        // A group's header is an item too, and shorter than a tab.
        .tab_min_width(0.0)
        .tab_max_width(max_tab_width)
        .viewport_width(cx.layout_size("tabs").map(|size| size[0]))
        .drag_state(&s.drag, |s: &mut State| &mut s.drag)
        .groups(tab_groups::groups(s, cx, &slots, theme))
        .on_reorder(move |s: &mut State, change, tx| s.reorder(&slots, change, tx))
        .on_group_reorder(State::reorder_group)
        .on_group_press(tab_groups::select)
        .on_hover(tab_groups::hover)
        .on_select(tab_groups::select)
        .on_close(State::close_tab)
        .trailing_action(plus);
    // The layer carries a tab dragged off the strip.
    // A strip that comes back, as after Settings, shows its tabs whole instead of replaying
    // the way each one arrived.
    crate::split_drag::strip(strip)
        .build_layered(k, overlays)
        .mount_whole()
}

/// The narrowest a tab gets, and the title that would leave one narrower: the rest of a tab, with
/// its icon and close button, takes over 52 points.
const MIN_TAB: f32 = 72.0;
const SHORT_TITLE: f32 = 20.0;

fn ui_width(title: &str) -> f32 {
    rune::text::measure(title, &[], UI, None).0
}

/// A pinned tab's mark: the first character of its title.
fn initial(title: &str, k: &Kit) -> El {
    let first = initials(title);
    el().size(16.0, 16.0).center().child(
        text(first)
            .font(TextStyle::new(hibi_theme::type_scale::UI, 600.0).family(SANS))
            .color(k.c.text_base),
    )
}

/// What stands for a pinned tab: its first letter, or enough of a number or a date to tell one
/// day's note from the next.
fn initials(title: &str) -> String {
    let stem = title.rsplit_once('.').map_or(title, |(stem, _)| stem);
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<&str> = stem.split(['-', '.', '_']).collect();
    match parts.as_slice() {
        [number] if digits(number) && number.len() <= 2 => (*number).to_owned(),
        [year, month, day] if year.len() == 4 && [year, month, day].iter().all(|p| digits(p)) => {
            (*day).to_owned()
        }
        _ => title.chars().take(1).flat_map(char::to_uppercase).collect(),
    }
}

/// Adapts Rune Kit `ed58a17`'s internal tab-strip slots (`status`, `ground*`, `close`, `label*`)
/// until TabStrip exposes per-tab slot and fill styling directly. The strip already clips long
/// titles clear of the close button on hover, so let the tab show through the slot instead of
/// painting a separate square copy of its fill that animates out of step.
fn tab_content(el: &mut El, picked: bool, ink: Color) {
    for child in &mut el.children {
        match child.key.as_deref() {
            Some("status") => {
                child.children.retain(|e| {
                    !e.key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("ground"))
                });
                *child = std::mem::replace(child, rune::el()).fill(Color::TRANSPARENT);
            }
            Some("close") => {
                for button in &mut child.children {
                    *button = std::mem::replace(button, rune::el())
                        .radius(metrics::SPACE_1)
                        .hover(ink.alpha(0.08))
                        .press(ink.alpha(0.14))
                        .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT);
                }
            }
            Some("label" | "label-rest") if picked => {
                *child = std::mem::replace(child, rune::el()).color(ink);
            }
            _ => tab_content(child, picked, ink),
        }
    }
}

/// The space between the two tabs of a split, and the radius of the corners that meet there.
const JOIN_GAP: f32 = 2.0;
const JOIN_RADIUS: f32 = 2.0;

/// The corners of one half of a split.
fn corners(side: Side) -> [f32; 4] {
    let (outer, inner) = (metrics::RADIUS_CONTROL, JOIN_RADIUS);
    match side {
        Side::Left => [outer, inner, inner, outer],
        Side::Right => [inner, outer, outer, inner],
    }
}

/// Draws a tab joined to a split partner or tab group neighbor: tighter gap on the left and
/// tighter inner corners so the unit reads together.
fn join_with(mut tab: El, corners: [f32; 4], tight_left: bool) -> El {
    if tight_left {
        tab = tab.ml(JOIN_GAP - metrics::SPACE_1);
    }
    for child in &mut tab.children {
        if child.key.as_deref() == Some("pill") {
            *child = std::mem::replace(child, el()).corners(corners);
        }
    }
    tab.corners(corners)
}

/// Takes the empty icon's space out of a tab, so its title starts at the left.
fn flush_left(mut tab: El) -> El {
    for pill in &mut tab.children {
        if pill.key.as_deref() == Some("pill") {
            pill.children
                .retain(|child| child.key.as_deref() != Some("avatar"));
            *pill = std::mem::replace(pill, el()).pl(metrics::SPACE_3);
        }
    }
    tab
}

/// The page of a new tab, and of a window with no tabs (`BlankTabPage.tsx`). Known workspaces
/// follow in a list of their own.
pub fn welcome(s: &State, theme: &Colors, k: &Kit) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    let action = |key: &str, title: &str, command: &str, glyph: &'static Icon| {
        let shown = ui::case(lower, title);
        row()
            .key(key)
            .role("button")
            .label(shown.clone())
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
                text(shown)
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
        );
    if crate::daily::enabled(s) {
        actions = actions.child(
            action(
                "welcome-daily",
                "Open today’s daily note",
                "open-today",
                &icons::CALENDAR,
            )
            .on_press(crate::daily::open_today),
        );
    }
    actions = actions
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
                text(ui::case(lower, "Recent workspaces"))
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

/// The note the word-count addon's item counts, if it shows.
fn counted(s: &State) -> Option<usize> {
    s.active_note().filter(|_| s.ui.prefs.status_bar && !s.zen)
}

/// How the last `just` recipe is doing.
fn just_status(s: &State) -> Option<String> {
    let finished = || {
        let (name, result) = s.just.last.as_ref()?;
        result.is_ok().then(|| format!("Finished just {name}."))
    };
    let running = s.just.running.as_ref();
    running
        .map(|name| format!("Running just {name}…"))
        .or_else(finished)
}

/// The update's words go in the bar while the sidebar, where they otherwise are, is hidden.
fn update_words(s: &State) -> Option<String> {
    crate::update::label(s).filter(|_| !s.sidebar && !s.zen)
}

/// Whether [`footer`] draws a bar.
pub fn has_footer(s: &State) -> bool {
    counted(s).is_some()
        || s.error.is_some()
        || just_status(s).is_some()
        || update_words(s).is_some()
}

/// Space reserved at the bottom of a scrolled note so its last line clears the floating footer.
pub fn bottom_inset(s: &State) -> f32 {
    if has_footer(s) {
        metrics::STATUS_BAR_HEIGHT
    } else {
        0.0
    }
}

/// The bar under the page: the word-count addon's item, or why something just failed. A failure
/// shows even when the bar is turned off. Unsaved changes are the dot on the note's tab. It has
/// no fill, so the line between two panes shows through; what it says is filled instead.
pub fn footer(s: &State, theme: &Colors) -> Option<El> {
    if !has_footer(s) {
        return None;
    }
    let (counted, just_status) = (counted(s), just_status(s));
    let small = TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(15.4);
    let count = counted.map(|i| {
        let counts = status::counts(s, i);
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
    let mode = counted
        .and_then(|i| crate::modes::status(s, i))
        .map(|(key, label)| {
            text(label)
                .key(key)
                .role("status")
                .font(small)
                .fill(color(theme.background))
                .color(color(theme.muted))
        });
    let error = s.error.as_ref().map(|error| {
        text(error.clone())
            .key("status-detail")
            .role("alert")
            .font(small)
            .fill(color(theme.background))
            .color(color(theme.status_danger))
            .truncate()
            .shrink()
            .min_w(0.0)
    });
    let update = update_words(s).map(|words| {
        let pressable = !s.update.restarting();
        let chip = row()
            .key("restart-to-update")
            .role("button")
            .label(words.clone())
            .min_h(22.0)
            .px(metrics::SPACE_2)
            .py(2.0)
            .gap(metrics::SPACE_1)
            .center_y()
            .radius(metrics::RADIUS_CONTROL)
            .border(1.0, color(theme.border))
            .fill(color(theme.surface))
            .child(icon(&icons::RESTART, 12.0).color(color(theme.muted)))
            .child(text(words).font(small).color(color(theme.muted)));
        if pressable {
            chip.focusable(true)
                .hover(color(theme.active))
                .on_press(crate::update::restart)
        } else {
            chip
        }
    });
    Some(
        row()
            .key("statusbar")
            .pin(Some(0.0), None, Some(0.0), Some(0.0))
            .w_full()
            .h(metrics::STATUS_BAR_HEIGHT)
            .min_h(metrics::STATUS_BAR_HEIGHT)
            .px(metrics::SPACE_2)
            .gap(metrics::SPACE_2)
            .center_y()
            .children(count)
            .children(mode)
            .child(spacer())
            .children(just_status.map(|label| {
                text(label)
                    .role("status")
                    .font(small)
                    .fill(color(theme.background))
                    .color(color(theme.muted))
            }))
            .children(error)
            .children(update),
    )
}

#[cfg(test)]
mod initials_tests {
    use super::initials;

    #[test]
    fn pinned_days_are_told_apart() {
        for (title, want) in [
            ("21.md", "21"),
            ("22.md", "22"),
            ("2026-12-07.md", "07"),
            ("2026.md", "2"),
            ("reading list.md", "R"),
            ("d.md", "D"),
        ] {
            assert_eq!(initials(title), want, "{title}");
        }
    }
}
