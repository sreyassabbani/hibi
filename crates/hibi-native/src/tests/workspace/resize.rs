//! Resizing the left and right sidebars through `Runtime`.

use super::*;
use crate::sidebar::{Side, resize};
use hibi_theme::metrics;

fn open_with_prefs(size: (f32, f32)) -> (Dir, Runtime<State>) {
    let dir = Dir::new();
    let prefs_path = dir.0.join("preferences.json");
    let mut rt = Runtime::new(State::load(None).unwrap(), view, size, Env::new(true, 1.0));
    rt.state.ui.prefs = crate::prefs::Prefs::load(Some(prefs_path));
    rt.state.samples();
    rt.state.right_sidebar = true;
    rt.state.right_view = Some(crate::sidebar::View::Outline);
    settle(&mut rt);
    (dir, rt)
}

fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no element {key}"))
        .rect
}

fn handle_center(rt: &Runtime<State>, side: Side) -> (f32, f32) {
    let [x, y, w, h] = rect(rt, side.key());
    (x + w / 2.0, y + h / 2.0)
}

fn drag_handle(rt: &mut Runtime<State>, side: Side, dx: f32) {
    let (x, y) = handle_center(rt, side);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_move(x + dx, y);
    rt.frame(DT);
    rt.pointer_up(x + dx, y);
    settle(rt);
}

#[test]
fn dragging_the_resizer_changes_and_resets_both_sidebars() {
    let (_dir, mut rt) = open_with_prefs((1280.0, 800.0));
    let left_start = rect(&rt, "sidebar-slot")[2];
    let right_start = rect(&rt, "right-sidebar-slot")[2];
    assert_eq!(left_start, metrics::SIDEBAR_WIDTH);
    assert_eq!(right_start, metrics::SIDEBAR_WIDTH);

    // Drag left sidebar wider by 80pt.
    drag_handle(&mut rt, Side::Left, 80.0);
    assert_eq!(rt.state.ui.prefs.sidebar_width, Some(336));
    assert_eq!(rect(&rt, "sidebar-slot")[2], 336.0);
    // The sidebar runs to the top: its controls are as wide, and the tabs start after it.
    assert_eq!(rect(&rt, "file-controls")[2], 336.0);
    assert!(rect(&rt, "tabs")[0] >= 336.0);

    // Drag right sidebar wider (pointer moves left by 60pt).
    drag_handle(&mut rt, Side::Right, -60.0);
    assert_eq!(rt.state.ui.prefs.right_sidebar_width, Some(316));
    assert_eq!(rect(&rt, "right-sidebar-slot")[2], 316.0);
    assert_eq!(rect(&rt, "right-controls")[2], 316.0);

    // Reloading prefs preserves both widths.
    let saved_path = _dir.0.join("preferences.json");
    let reloaded = crate::prefs::Prefs::load(Some(saved_path));
    assert_eq!(reloaded.sidebar_width, Some(336));
    assert_eq!(reloaded.right_sidebar_width, Some(316));

    // Double-click resets the left sidebar back to default.
    let (x, y) = handle_center(&rt, Side::Left);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    settle(&mut rt);
    assert_eq!(rt.state.ui.prefs.sidebar_width, None);
    assert_eq!(rect(&rt, "sidebar-slot")[2], metrics::SIDEBAR_WIDTH);
}

#[test]
fn minimum_sidebar_width_keeps_the_title_bar_buttons_visible() {
    let (_dir, mut rt) = open_with_prefs((1280.0, 800.0));
    rt.set_chrome_insets(rune::ChromeInsets::new(72.0, 0.0, 36.0));
    rt.state.ui.prefs.sidebar_width = Some(224);
    settle(&mut rt);
    assert_eq!(rect(&rt, "sidebar-slot")[2], resize::LEFT_MIN_WIDTH);

    drag_handle(&mut rt, Side::Left, -32.0);
    assert!(rt.state.sidebar);
    assert_eq!(
        rt.state.ui.prefs.sidebar_width,
        Some(resize::LEFT_MIN_WIDTH as u32)
    );

    let [x, _, width, _] = rect(&rt, "files-toggle");
    let [views_x, _, views_width, _] = rect(&rt, "sidebar-views");
    assert!(x >= views_x + views_width);
    assert!(x + width + metrics::SPACE_2 <= rect(&rt, "file-controls")[2]);
}

#[test]
fn dragging_past_the_minimum_collapses_the_sidebar_and_keeps_its_width() {
    let (_dir, mut rt) = open_with_prefs((1280.0, 800.0));
    let (x, y) = handle_center(&rt, Side::Left);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_move(x - 180.0, y);
    rt.frame(DT);
    assert!(
        rt.state.sidebar,
        "the drag target stays mounted until release"
    );
    rt.pointer_up(x - 180.0, y);
    settle(&mut rt);
    assert!(!rt.state.sidebar);
    assert_eq!(
        rt.state.ui.prefs.sidebar_width,
        Some(metrics::SIDEBAR_WIDTH as u32)
    );
}

#[test]
fn keyboard_resizing_adjusts_and_resets_the_focused_splitter() {
    let (_dir, mut rt) = open_with_prefs((1280.0, 800.0));
    rt.state.right_sidebar = false;
    settle(&mut rt);

    // Focus the left splitter via click without dragging.
    let (x, y) = handle_center(&rt, Side::Left);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);

    rt.key(KeyEvent {
        key: Key::Right,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.prefs.sidebar_width, Some(264));

    rt.key(KeyEvent {
        key: Key::Right,
        mods: Mods::SHIFT,
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.prefs.sidebar_width, Some(288));

    rt.key(KeyEvent {
        key: Key::Home,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    assert_eq!(
        rt.state.ui.prefs.sidebar_width,
        Some(resize::LEFT_MIN_WIDTH as u32)
    );

    rt.key(KeyEvent {
        key: Key::End,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    assert_eq!(
        rt.state.ui.prefs.sidebar_width,
        Some(resize::MAX_WIDTH as u32)
    );

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.prefs.sidebar_width, None);
}

#[test]
fn narrow_windows_leave_room_for_the_editor() {
    let (_dir, mut rt) = open_with_prefs((680.0, 600.0));
    rt.state.ui.prefs.sidebar_width = Some(480);
    rt.state.ui.prefs.right_sidebar_width = Some(480);
    settle(&mut rt);
    let left = rect(&rt, "sidebar-slot")[2];
    let right = rect(&rt, "right-sidebar-slot")[2];
    let page = rect(&rt, "page")[2];
    assert!(
        page >= 260.0,
        "editor should keep at least 260pt (left={left}, right={right}, page={page})"
    );
}

#[test]
fn resize_hover_continues_through_the_title_bar() {
    let (_dir, mut rt) = open_with_prefs((1280.0, 800.0));
    for side in [Side::Left, Side::Right] {
        let (x, y) = handle_center(&rt, side);
        rt.pointer_move(x, y);
        settle(&mut rt);
        let key = format!("{}-top", side.key());
        let [top_x, top_y, top_w, top_h] = rect(&rt, &key);
        let [body_x, body_y, body_w, _] = rect(&rt, &format!("{}-line", side.key()));
        assert_eq!((top_x, top_w), (body_x, body_w));
        assert_eq!(top_y + top_h, body_y);
        assert!(top_h > 0.0);

        rt.pointer_move(640.0, y);
        settle(&mut rt);
        assert!(rt.find(&key).is_none());
    }
}

#[test]
fn opening_settings_aligns_title_bar_with_settings_sidebar_immediately() {
    let mut rt = samples();
    settle(&mut rt);
    // Hide the left sidebar first so `file-controls` starts narrow.
    rt.click("files-toggle");
    settle(&mut rt);
    rt.click("open-settings");
    rt.frame(DT);
    let controls = rect(&rt, "file-controls");
    let sidebar = rect(&rt, "settings-sidebar");
    assert_eq!(
        controls[2], sidebar[2],
        "title bar matches settings sidebar width on the first frame"
    );
}

#[test]
fn rapid_settings_toggles_restore_the_collapsed_title_bar_on_every_frame() {
    let mut rt = samples();
    settle(&mut rt);
    rt.click("files-toggle");
    settle(&mut rt);
    let closed = rect(&rt, "file-controls");
    let button = rect(&rt, "files-toggle");
    let tabs = rt.presented("tabs").unwrap().0;
    for step in 0..24 {
        command(&mut rt, ',');
        assert_eq!(rt.state.ui.open, step % 2 == 0);
        if step % 2 == 0 {
            assert_eq!(
                rect(&rt, "file-controls")[2],
                rect(&rt, "settings-sidebar")[2]
            );
        } else {
            assert_eq!(rect(&rt, "file-controls"), closed, "after toggle {step}");
            assert_eq!(rt.presented("files-toggle").unwrap().0, button);
            assert_eq!(rt.presented("tabs").unwrap().0, tabs);
        }
    }
}

#[test]
fn holding_settings_toggles_once_per_press() {
    let mut rt = samples();
    settle(&mut rt);
    let menu = commands::menu(&rt.state.ui.keymap, false, false);
    let settings = commands::all()
        .iter()
        .position(|c| c.id == "settings")
        .unwrap();
    assert!(menu[settings].is_keys_first());
    for open in [true, false] {
        command(&mut rt, ',');
        assert_eq!(rt.state.ui.open, open);
        for _ in 0..12 {
            rt.repeat_key(KeyEvent {
                key: Key::Command(','),
                mods: Mods::CMD,
            });
            rt.frame(DT);
            assert_eq!(rt.state.ui.open, open);
        }
    }
}

#[test]
fn settings_and_editor_clamp_saved_widths_on_the_first_frame() {
    let mut state = State::load(None).unwrap();
    state.samples();
    state.ui.prefs.sidebar_width = Some(480);
    state.ui.prefs.right_sidebar_width = Some(480);
    state.right_sidebar = true;
    state.right_view = Some(crate::sidebar::View::Outline);
    let mut rt = app(state).headless_runtime((680.0, 600.0), Env::new(true, 2.0));
    rt.frame(0.0);
    let width = rect(&rt, "sidebar-slot")[2];
    assert_eq!(width, resize::LEFT_MIN_WIDTH);
    assert_eq!(rect(&rt, "file-controls")[2], width);
    command(&mut rt, ',');
    rt.frame(DT);
    assert_eq!(rect(&rt, "settings-sidebar")[2], width);
    assert_eq!(rect(&rt, "file-controls")[2], width);
    command(&mut rt, ',');
    assert_eq!(rt.presented("file-controls").unwrap().0[2], width);
    assert_eq!(rt.presented("sidebar-slot").unwrap().0[2], width);
}

#[test]
fn toggle_commands_mark_keys_first_and_ignore_repeat() {
    let mut rt = samples();
    settle(&mut rt);
    let menu = commands::menu(&rt.state.ui.keymap, false, false);
    for id in [
        "settings",
        "quick-open",
        "toggle-pin",
        "toggle-group",
        "workspace-search",
        "show-backlinks",
        "toggle-sidebar",
        "toggle-right-sidebar",
        "toggle-word-count",
        "toggle-zen",
        "palette",
    ] {
        let i = commands::all().iter().position(|c| c.id == id).unwrap();
        assert!(commands::all()[i].ignore_repeat, "{id}");
        if rt.state.ui.keymap.shortcut(i).is_some() {
            assert!(menu[i].is_keys_first(), "{id}");
        }
    }
    let before = rt.state.sidebar;
    command(&mut rt, '/');
    assert_eq!(rt.state.sidebar, !before);
    rt.repeat_key(KeyEvent {
        key: Key::Command('/'),
        mods: Mods::CMD,
    });
    rt.frame(DT);
    assert_eq!(rt.state.sidebar, !before);
    command(&mut rt, 'k');
    assert!(rt.state.palette.is_open());
    rt.repeat_key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods::CMD,
    });
    rt.frame(DT);
    assert!(rt.state.palette.is_open());
    command(&mut rt, 'k');
    assert!(!rt.state.palette.is_open());
}
