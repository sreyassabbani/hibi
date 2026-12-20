use super::*;
use crate::EDITOR;
use crate::{app, session::Tab};
use rune::{Env, Ime, Runtime};

const DT: f64 = 1.0 / 60.0;

fn key(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
}

fn command(rt: &mut Runtime<State>, c: char) {
    key(rt, Key::Command(c), Mods::CMD);
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    rt.ime(Ime::Commit(text.into()));
    rt.frame(DT);
    rt.settle_all();
}

fn runtime(source: &str, source_view: bool) -> Runtime<State> {
    let mut s = State::load(None).unwrap().with_prefs(None);
    if source_view {
        s.set_views(crate::panes::View::Source);
    }
    let mut rt = app(s).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    command(&mut rt, 'n');
    type_text(&mut rt, source);
    rt
}

fn selected(rt: &Runtime<State>) -> &str {
    let edit = &rt.state.notes[0].edit;
    &edit.text[selection(edit)]
}

fn count(rt: &Runtime<State>, expected: &str) {
    assert!(
        rt.elements().iter().any(|el| {
            el.key.as_deref() == Some("editor-find-status") && el.label.as_deref() == Some(expected)
        }),
        "expected match count {expected}"
    );
}

#[test]
fn find_wraps_in_both_directions_and_restores_editor_focus() {
    let mut rt = runtime("🪴 Café and CAFE\u{301}. Again CAFÉ.", true);
    command(&mut rt, 'f');
    type_text(&mut rt, "café");
    count(&rt, "1/3");
    assert_eq!(selected(&rt), "Café");
    key(&mut rt, Key::Enter, Mods::SHIFT);
    count(&rt, "3/3");
    assert_eq!(selected(&rt), "CAFÉ");
    rt.click("editor-find-next");
    count(&rt, "1/3");
    key(&mut rt, Key::Enter, Mods::default());
    count(&rt, "2/3");
    assert_eq!(selected(&rt), "CAFE\u{301}");
    key(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("editor-find").is_none());
    type_text(&mut rt, "tea");
    assert_eq!(rt.state.notes[0].edit.text, "🪴 Café and tea. Again CAFÉ.");
    command(&mut rt, 'f');
    count(&rt, "1/2");
    assert_eq!(rt.state.find.query.text, "café");
    type_text(&mut rt, "absent");
    count(&rt, "No results");
    rt.click("editor-find-close");
    assert!(rt.find("editor-find").is_none());
}

#[test]
fn replacing_one_and_all_are_separate_undo_steps() {
    let source = "🪴 Café / café / CAFE\u{301}";
    let mut rt = runtime(source, true);
    key(&mut rt, Key::Command('f'), Mods::CMD | Mods::ALT);
    type_text(&mut rt, "café");
    rt.click(REPLACEMENT);
    type_text(&mut rt, "🍵");
    rt.click("editor-replace-one");
    assert_eq!(rt.state.notes[0].edit.text, "🪴 🍵 / café / CAFE\u{301}");
    assert_eq!(selected(&rt), "café");
    count(&rt, "1/2");
    rt.click("editor-replace-all");
    assert_eq!(rt.state.notes[0].edit.text, "🪴 🍵 / 🍵 / 🍵");
    count(&rt, "No results");
    key(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("editor-find").is_none());
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, "🪴 🍵 / café / CAFE\u{301}");
    command(&mut rt, 'z');
    assert_eq!(rt.state.notes[0].edit.text, source);
}

#[test]
fn preview_finds_visible_text_and_source_finds_markdown() {
    let mut rt = runtime("**orchid** and [orchid](https://orchid.example).", false);
    command(&mut rt, 'f');
    type_text(&mut rt, "orchid");
    count(&rt, "1/2");
    rt.click("source-toggle");
    count(&rt, "1/3");
    rt.click("preview-toggle");
    count(&rt, "1/2");
    rt.click("editor-find-toggle-replace");
    type_text(&mut rt, "iris");
    assert_eq!(rt.state.find.replacement.text, "iris");
    key(&mut rt, Key::Enter, Mods::default());
    assert_eq!(
        rt.state.notes[0].edit.text,
        "**iris** and [orchid](https://orchid.example)."
    );
    rt.click("editor-replace-all");
    assert_eq!(
        rt.state.notes[0].edit.text,
        "**iris** and [iris](https://orchid.example)."
    );
    command(&mut rt, 'n');
    assert_eq!(rt.state.active, Some(Tab::Note(1)));
    assert!(rt.state.find.query.text.is_empty());
    assert!(rt.find("editor-find").is_some());
    type_text(&mut rt, "new query");
    assert_eq!(rt.state.find.query.text, "new query");
    rt.click("file-0");
    assert!(rt.state.find.query.text.is_empty());
}

#[test]
fn a_match_that_crosses_hidden_markdown_is_searchable_in_preview() {
    let mut rt = runtime("A **bold** phrase.", false);
    key(&mut rt, Key::Command('f'), Mods::CMD | Mods::ALT);
    type_text(&mut rt, "a bold phrase");
    count(&rt, "1/1");
    assert_eq!(selected(&rt), "A **bold** phrase");
    for id in ["editor-replace-one", "editor-replace-all"] {
        assert!(
            rt.elements()
                .iter()
                .any(|el| { el.key.as_deref() == Some(id) && el.disabled })
        );
    }
}

#[test]
fn next_match_scrolls_into_view_while_the_query_keeps_focus() {
    let source = format!(
        "first orchid\n{}last orchid",
        "A separate line.\n".repeat(100)
    );
    let mut rt = runtime(&source, true);
    command(&mut rt, 'f');
    type_text(&mut rt, "orchid");
    let editor_y = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .find(|el| el.key.as_deref() == Some(EDITOR))
            .unwrap()
            .rect[1]
    };
    let top = editor_y(&rt);
    key(&mut rt, Key::Enter, Mods::default());
    count(&rt, "2/2");
    assert!(editor_y(&rt) < top - 600.0);
    key(&mut rt, Key::Enter, Mods::default());
    count(&rt, "1/2");
    let returned = editor_y(&rt);
    assert!(
        returned > 0.0,
        "first match scroll positions: {top}, {returned}"
    );
}

#[test]
fn folded_matches_are_whole_non_overlapping_byte_ranges() {
    let text = "☕ ﬃ ffi e\u{301} é ΕΣ ες";
    for (query, expected) in [
        ("ffi", vec!["ﬃ", "ffi"]),
        ("é", vec!["e\u{301}", "é"]),
        ("εσ", vec!["ΕΣ", "ες"]),
        ("e", vec![]),
    ] {
        let found: Vec<_> = literal_ranges(text, query)
            .into_iter()
            .map(|range| &text[range])
            .collect();
        assert_eq!(found, expected);
    }
    assert_eq!(literal_ranges("fﬀ", "ff"), vec![1..4]);
}
