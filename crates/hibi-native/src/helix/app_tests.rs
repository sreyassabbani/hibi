//! Helix keys through the running app: typing, prompts, menus, tabs and both views.
use rune::{ClipboardContent, Env, Ime, Key, KeyEvent, Mods, Runtime};

use crate::app;
use crate::palette;
use crate::panes::View;
use crate::prefs::Keybindings;
use crate::session::{Origin, State, Tab};

const DT: f64 = 1.0 / 60.0;

fn settle(rt: &mut Runtime<State>) {
    rt.settle_all();
    rt.frame(DT);
    rt.frame(DT);
}

/// The notes open in `view` with Helix keys, the cursor at the start of the first.
fn runtime(view: View, notes: &[&str]) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    for (i, text) in notes.iter().enumerate() {
        state.add(format!("{i}.md"), Origin::Draft, (*text).into());
    }
    state.ui.prefs.editor.keys = Keybindings::Helix;
    state.set_views(view);
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt.update(|s: &mut State, tx| {
        s.active = Some(Tab::Note(0));
        s.notes[0].edit.set_caret(0);
        s.focus_active(tx);
    });
    settle(&mut rt);
    rt
}

fn send(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

fn press(rt: &mut Runtime<State>, typed: &str) {
    for c in typed.chars() {
        send(rt, Key::Text(c.to_string()), Mods::NONE);
    }
}

fn escape(rt: &mut Runtime<State>) {
    send(rt, Key::Escape, Mods::NONE);
}

fn enter(rt: &mut Runtime<State>) {
    send(rt, Key::Enter, Mods::NONE);
}

fn text(rt: &Runtime<State>) -> &str {
    &rt.state.notes[rt.state.active_note().unwrap()].edit.text
}

/// The primary selection's ends.
fn selection(rt: &Runtime<State>) -> (usize, usize) {
    let edit = &rt.state.notes[rt.state.active_note().unwrap()].edit;
    (edit.anchor, edit.focus)
}

fn status(rt: &Runtime<State>) -> String {
    crate::helix::status(&rt.state, rt.state.active_note().unwrap()).unwrap()
}

#[test]
fn motions_select_and_operators_act_in_both_views() {
    for view in [View::Source, View::Normal] {
        let original = "# Title\n\nhello **bold** world 👋\n";
        let mut rt = runtime(view, &[original]);
        assert!(rt.find("helix-mode").is_some(), "{view:?}");
        assert_eq!(status(&rt), "NOR");
        press(&mut rt, "2j");
        assert_eq!(selection(&rt), (9, 10), "{view:?}");
        press(&mut rt, "wd");
        assert_eq!(text(&rt), "# Title\n\n**bold** world 👋\n", "{view:?}");
        press(&mut rt, "i");
        assert_eq!(status(&rt), "INS");
        press(&mut rt, "so ");
        // A composed character, as an input method sends one.
        rt.ime(Ime::Preedit("に".into(), None, Vec::new()));
        settle(&mut rt);
        rt.ime(Ime::Commit("日本 ".into()));
        settle(&mut rt);
        escape(&mut rt);
        assert_eq!(
            text(&rt),
            "# Title\n\nso 日本 **bold** world 👋\n",
            "{view:?}"
        );
        assert_eq!(status(&rt), "NOR");
        press(&mut rt, "u");
        assert_eq!(text(&rt), "# Title\n\n**bold** world 👋\n", "{view:?}");
        press(&mut rt, "u");
        assert_eq!(text(&rt), original, "{view:?}");
        press(&mut rt, "U");
        assert_eq!(text(&rt), "# Title\n\n**bold** world 👋\n", "{view:?}");
    }
}

/// With the Markdown markers hidden, the cursor can still reach and change them.
#[test]
fn formatted_text_with_hidden_markers_edits_the_source() {
    let mut rt = runtime(View::Normal, &["**bold** x\n\n- [ ] task\n"]);
    rt.update(|s: &mut State, _| s.ui.prefs.editor.markers = false);
    settle(&mut rt);
    press(&mut rt, "ll");
    assert_eq!(selection(&rt), (2, 3));
    press(&mut rt, "miw");
    assert_eq!(selection(&rt), (2, 6));
    press(&mut rt, "d");
    assert_eq!(text(&rt), "**** x\n\n- [ ] task\n");
    press(&mut rt, "u2jxd");
    assert_eq!(text(&rt), "**bold** x\n\n");
}

#[test]
fn several_selections_type_together_and_undo_as_one() {
    let mut rt = runtime(View::Source, &["one two one\n"]);
    press(&mut rt, "%s");
    assert!(rt.find("helix-command").is_some());
    assert!(rt.state.modal());
    rt.ime(Ime::Commit("one".into()));
    enter(&mut rt);
    assert!(!rt.state.modal());
    assert!(status(&rt).contains("2 sels"), "{}", status(&rt));
    press(&mut rt, "c");
    press(&mut rt, "12");
    send(&mut rt, Key::Backspace, Mods::NONE);
    enter(&mut rt);
    press(&mut rt, "3");
    escape(&mut rt);
    assert_eq!(text(&rt), "1\n3 two 1\n3\n");
    press(&mut rt, "u");
    assert_eq!(text(&rt), "one two one\n");
    assert_eq!(rt.state.notes[0].edit.carets().len(), 2);
    press(&mut rt, ",");
    assert_eq!(rt.state.notes[0].edit.carets().len(), 1);
}

#[test]
fn pending_keys_show_hints_and_the_space_menu_opens_hibi() {
    let mut rt = runtime(View::Source, &["a\n", "b\n"]);
    assert!(rt.find("helix-hints").is_none());
    for prefix in ["g", "m", " "] {
        press(&mut rt, prefix);
        assert!(rt.find("helix-hints").is_some(), "{prefix:?}");
        escape(&mut rt);
        assert!(rt.find("helix-hints").is_none(), "{prefix:?}");
    }
    press(&mut rt, " ?");
    assert_eq!(rt.state.palette.mode(), Some(palette::Mode::Commands));
    escape(&mut rt);
    press(&mut rt, " f");
    assert_eq!(rt.state.palette.mode(), Some(palette::Mode::QuickOpen));
    escape(&mut rt);
    press(&mut rt, " s");
    assert_eq!(rt.state.view, crate::sidebar::View::Outline);
    press(&mut rt, "gn");
    assert_eq!(rt.state.active, Some(Tab::Note(1)));
    press(&mut rt, "gp");
    assert_eq!(rt.state.active, Some(Tab::Note(0)));
    for (command, note) in [("bn", 1), ("buffer-previous", 0)] {
        press(&mut rt, ":");
        rt.ime(Ime::Commit(command.into()));
        enter(&mut rt);
        assert_eq!(rt.state.active, Some(Tab::Note(note)), "{command}");
    }
    press(&mut rt, ":");
    rt.ime(Ime::Commit("nonsense".into()));
    enter(&mut rt);
    assert!(status(&rt).contains("No such command"), "{}", status(&rt));
    assert_eq!(text(&rt), "a\n");
}

#[test]
fn app_shortcuts_and_tab_cycling_still_reach_the_app() {
    let mut rt = runtime(View::Source, &["a\n", "b\n"]);
    for inserting in [false, true] {
        if inserting {
            press(&mut rt, "i");
        }
        send(&mut rt, Key::Tab, Mods::CTRL);
        assert_eq!(rt.state.active, Some(Tab::Note(1)), "{inserting}");
        send(&mut rt, Key::Tab, Mods::CTRL);
        assert_eq!(rt.state.active, Some(Tab::Note(0)), "{inserting}");
        send(&mut rt, Key::Command('k'), Mods::CMD);
        assert!(rt.state.palette.is_open(), "{inserting}");
        escape(&mut rt);
    }
}

#[test]
fn the_system_clipboard_and_command_v() {
    let mut rt = runtime(View::Source, &["abc def\n"]);
    press(&mut rt, "w y");
    press(&mut rt, "gl p");
    // A headless window hands the clipboard over when asked.
    let requests = rt.take_clipboard_read_requests();
    assert_eq!(requests.len(), 1);
    assert!(rt.complete_clipboard_read(requests[0].id, ClipboardContent::new("abc ")));
    settle(&mut rt);
    assert_eq!(text(&rt), "abc defabc \n");
    // ⌘V goes in at the block cursor without eating the character under it.
    press(&mut rt, "gg");
    assert_eq!(selection(&rt), (0, 1));
    send(&mut rt, Key::Command('v'), Mods::CMD);
    assert_eq!(selection(&rt), (0, 0));
    // The window then delivers the paste to the field.
    rt.paste("abc ");
    settle(&mut rt);
    assert_eq!(text(&rt), "abc abc defabc \n");
}

#[test]
fn the_view_follows_the_cursor() {
    let long = (1..200)
        .map(|i| format!("line {i}\n\n"))
        .collect::<String>();
    for view in [View::Source, View::Normal] {
        let mut rt = runtime(view, &[&long]);
        let offset = |rt: &Runtime<State>| rt.scroll_offset_f64("document").unwrap().1;
        press(&mut rt, "ge");
        assert!(offset(&rt) > 1000.0, "{view:?}: {}", offset(&rt));
        press(&mut rt, "gg");
        assert!(offset(&rt) < 100.0, "{view:?}: {}", offset(&rt));
        send(&mut rt, Key::Command('d'), Mods::CTRL);
        send(&mut rt, Key::Command('d'), Mods::CTRL);
        send(&mut rt, Key::Command('d'), Mods::CTRL);
        assert!(offset(&rt) > 100.0, "{view:?}: {}", offset(&rt));
        let before = offset(&rt);
        press(&mut rt, "zt");
        assert!(offset(&rt) > before, "{view:?}");
        press(&mut rt, "gc");
        assert!(selection(&rt).0 > 0);
    }
}

#[test]
fn settings_offer_one_choice_of_keybindings() {
    let mut rt = runtime(View::Source, &["a\n"]);
    rt.update(|s: &mut State, tx| {
        s.ui.prefs.editor.keys = Keybindings::Standard;
        crate::settings::toggle(s, tx);
        s.ui.section = crate::settings::Section::Editor;
    });
    settle(&mut rt);
    // The modal options are closed up under Keybindings until they apply.
    let closed = |rt: &Runtime<State>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .expect("the row")
            .inert
    };
    assert!(closed(&rt, "setting-modal-insert"));
    for (segment, keys) in [
        ("keys-helix", Keybindings::Helix),
        ("keys-vim", Keybindings::Vim),
    ] {
        rt.update(|_: &mut State, tx| tx.scroll_into_view("keybindings"));
        settle(&mut rt);
        rt.click(segment);
        settle(&mut rt);
        assert_eq!(rt.state.ui.prefs.editor.keys, keys);
        assert!(!closed(&rt, "setting-modal-insert"));
        assert!(!closed(&rt, "setting-modal-status"));
    }
}
