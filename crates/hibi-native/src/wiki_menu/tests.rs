use crate::{app, session::State};
use rune::{Env, Ime, Key, KeyEvent, Mods};

#[test]
fn completes_workspace_link_and_undoes_it() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("other")).unwrap();
    std::fs::write(dir.join("Note.md"), "").unwrap();
    std::fs::write(dir.join("other/Berry.md"), "A berry note\n").unwrap();
    let mut state = State::load(None).unwrap();
    state.open_workspace(&dir.canonicalize().unwrap()).unwrap();
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt.update(|s, tx| s.open_workspace_file("Note.md", tx));
    rt.frame(0.016);
    rt.frame(0.016);
    rt.ime(Ime::Commit("[[Ber".into()));
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.find("wiki-menu").is_some());
    assert!(rt.find("wiki-other/Berry.md").is_some());
    assert!(rt.find("wiki-preview").is_none());
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("A berry note"))
    );
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    rt.frame(0.016);
    let i = rt.state.active_note().unwrap();
    assert_eq!(rt.state.notes[i].edit.text, "[[Berry]]");
    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods::CMD,
    });
    rt.frame(0.016);
    assert_eq!(rt.state.notes[i].edit.text, "[[Ber");
}

#[test]
fn duplicate_mouse_selection_preserves_suffix_and_escape_dismisses() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("one")).unwrap();
    std::fs::create_dir_all(dir.join("two")).unwrap();
    std::fs::write(dir.join("Note.md"), " after").unwrap();
    std::fs::write(dir.join("one/Berry.md"), "First berry\n").unwrap();
    std::fs::write(dir.join("two/Berry.md"), "Second berry\n").unwrap();
    let mut state = State::load(None).unwrap();
    state.open_workspace(&dir.canonicalize().unwrap()).unwrap();
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt.update(|s, tx| s.open_workspace_file("Note.md", tx));
    rt.frame(0.016);
    rt.frame(0.016);
    rt.ime(Ime::Commit("[[Ber".into()));
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.find("wiki-one/Berry.md").is_some());
    assert!(rt.find("wiki-two/Berry.md").is_some());
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    rt.frame(0.016);
    assert!(rt.find("wiki-menu").is_none());
    rt.ime(Ime::Commit("r".into()));
    rt.frame(0.016);
    rt.frame(0.016);
    rt.click("wiki-two/Berry.md");
    rt.frame(0.016);
    let i = rt.state.active_note().unwrap();
    assert_eq!(rt.state.notes[i].edit.text, " after[[two/Berry]]");
}

#[test]
fn escaped_and_code_triggers_do_not_open() {
    for (prefix, suffix) in [
        ("\\", ""),
        ("`", "`"),
        ("`example ", ""),
        ("$x + ", ""),
        ("<!-- ", " -->"),
        ("$", "$"),
        ("---\nkey: ", "\n---\n"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("Note.md"), format!("{prefix}{suffix}")).unwrap();
        std::fs::write(temp.path().join("Berry.md"), "Berry").unwrap();
        let mut state = State::load(None).unwrap();
        state
            .open_workspace(&temp.path().canonicalize().unwrap())
            .unwrap();
        let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
        rt.frame(0.0);
        rt.update(|s, tx| s.open_workspace_file("Note.md", tx));
        rt.frame(0.016);
        rt.frame(0.016);
        rt.update(|s, _| {
            let i = s.active_note().unwrap();
            let edit = &mut s.notes[i].edit;
            edit.set_caret(prefix.len());
        });
        rt.ime(Ime::Commit("[[Ber".into()));
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("wiki-menu").is_none(), "prefix {prefix:?}");
    }
}

#[test]
fn completion_keeps_existing_heading_alias_and_surrounding_text() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("Note.md"),
        "Before [[#Heading|Alias]] after",
    )
    .unwrap();
    std::fs::write(temp.path().join("Berry.md"), "Berry\n").unwrap();
    let mut state = State::load(None).unwrap();
    state
        .open_workspace(&temp.path().canonicalize().unwrap())
        .unwrap();
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt.update(|s, tx| s.open_workspace_file("Note.md", tx));
    rt.frame(0.016);
    rt.frame(0.016);
    rt.update(|s, _| {
        let i = s.active_note().unwrap();
        s.notes[i].edit.set_caret("Before [[".len());
    });
    rt.ime(Ime::Commit("Ber".into()));
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.find("wiki-menu").is_some());
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::NONE,
    });
    rt.frame(0.016);
    let i = rt.state.active_note().unwrap();
    assert_eq!(
        rt.state.notes[i].edit.text,
        "Before [[Berry#Heading|Alias]] after"
    );
}
