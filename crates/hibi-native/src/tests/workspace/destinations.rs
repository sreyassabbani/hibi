use super::*;

fn alpha(dir: &Dir, text: &str) -> Runtime<State> {
    dir.file("workspace/Alpha.md", text);
    let mut rt = open(dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    rt
}

fn enter_link(rt: &mut Runtime<State>, inside: &str) -> usize {
    let note = rt.state.active_note().unwrap();
    let at = rt.state.notes[note].edit.text.find(inside).unwrap();
    rt.update(|s, tx| {
        s.notes[note].edit.set_caret(at);
        tx.focus(s.editor(), false);
    });
    settle(rt);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::SHIFT,
    });
    // First mount the destination, then resolve its line geometry.
    rt.frame(DT);
    settle(rt);
    at
}

fn position(rt: &Runtime<State>) -> (&str, usize) {
    let note = &rt.state.notes[rt.state.active_note().unwrap()];
    (&note.title, note.edit.focus)
}

#[test]
fn aliases_and_heading_only_links_remember_their_departure_and_scroll() {
    let dir = fixture();
    let beta = format!(
        "# Beta\n\n[[#résumé plan]]\n\n{}## **Résumé** plan\n\nend\n",
        "A paragraph.\n\n".repeat(100)
    );
    dir.file("workspace/notes/Beta.md", &beta);
    let mut rt = alpha(&dir, "# Alpha\n\n[[Beta#Beta|Launch]]\n");
    let start = enter_link(&mut rt, "Launch");
    assert_eq!(position(&rt), ("Beta.md", 0));
    let link = enter_link(&mut rt, "résumé");
    let far = beta.find("## **").unwrap();
    assert_eq!(position(&rt), ("Beta.md", far));
    let scroll = |rt: &Runtime<State>| rt.scroll_offset_f64("document").unwrap().1;
    let bottom = scroll(&rt);
    assert!(bottom > 500.0, "{bottom}");
    command(&mut rt, '[');
    settle(&mut rt);
    assert_eq!(position(&rt), ("Beta.md", link));
    assert!(scroll(&rt) < 1.0);
    command(&mut rt, '[');
    settle(&mut rt);
    assert_eq!(position(&rt), ("Alpha.md", start));
    for expected in [link, far] {
        command(&mut rt, ']');
        settle(&mut rt);
        assert_eq!(position(&rt), ("Beta.md", expected));
    }
    assert!((scroll(&rt) - bottom).abs() < 2.0);
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.key.as_deref() == Some(rt.state.editor()) && el.focused)
    );
}

#[test]
fn source_links_resolve_relative_markdown_and_report_a_missing_heading() {
    let dir = fixture();
    let text = "# Beta\n\nNew plans\n=========\n";
    dir.file("workspace/notes/Beta.md", text);
    let mut rt = alpha(
        &dir,
        "[Plans](notes/Beta.md#New%20plans) and [[Beta#Nowhere|alias]]",
    );
    rt.click("source-toggle");
    settle(&mut rt);
    enter_link(&mut rt, "Plans");
    assert_eq!(position(&rt), ("Beta.md", text.find("New").unwrap()));
    command(&mut rt, '[');
    settle(&mut rt);
    enter_link(&mut rt, "Nowhere");
    assert_eq!(position(&rt).0, "Beta.md");
    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|msg| msg.contains("Nowhere"))
    );
    assert_eq!(rt.state.tabs.len(), 2);
}

#[test]
fn an_unsaved_note_can_jump_back_to_a_selection_and_branch() {
    let mut rt = runtime(State::load(None).unwrap());
    command(&mut rt, 'n');
    type_text(&mut rt, "# First\n\n## Next\n\n### Last");
    rt.click("view-outline");
    settle(&mut rt);
    rt.update(|s, _| s.notes[0].edit.set_selection(5, 2));
    rt.click("outline-heading-9");
    settle(&mut rt);
    assert_eq!(position(&rt).1, 9);
    command(&mut rt, '[');
    settle(&mut rt);
    let edit = &rt.state.notes[0].edit;
    assert_eq!((edit.anchor, edit.focus), (5, 2));
    rt.click("outline-heading-18");
    settle(&mut rt);
    command(&mut rt, ']');
    settle(&mut rt);
    assert_eq!(position(&rt).1, 18);
}

#[test]
fn following_a_missing_link_asks_first_and_creates_exactly_the_requested_note() {
    let dir = fixture();
    let mut rt = alpha(&dir, "See [[notes/New idea|the plan]].");
    let new = dir.0.join("workspace/notes/New idea.md");
    enter_link(&mut rt, "the plan");
    assert!(rt.find("prompt-confirm").is_some());
    assert!(!new.exists());
    rt.click("prompt-cancel");
    settle(&mut rt);
    assert!(!new.exists());
    assert!(!rt.state.modal());
    let start = enter_link(&mut rt, "the plan");
    rt.click("prompt-confirm");
    settle(&mut rt);
    assert_eq!(dir.read("workspace/notes/New idea.md"), "");
    assert_eq!(
        rt.state.active_relative().as_deref(),
        Some("notes/New idea.md")
    );
    assert!(rt.find("notes/New idea.md").is_some());
    type_text(&mut rt, "new body");
    assert_eq!(rt.state.notes[1].edit.text, "new body");
    command(&mut rt, '[');
    settle(&mut rt);
    assert_eq!(position(&rt), ("Alpha.md", start));
}

#[test]
fn a_changed_workspace_cannot_replace_or_duplicate_a_note_on_confirmation() {
    let dir = fixture();
    let mut rt = alpha(&dir, "See [[New idea]].");
    enter_link(&mut rt, "New idea");
    dir.file("workspace/New idea.md", "kept");
    rt.click("prompt-confirm");
    settle(&mut rt);
    assert_eq!(dir.read("workspace/New idea.md"), "kept");
    assert!(!dir.0.join("workspace/New idea 2.md").exists());
    assert_eq!(position(&rt).0, "Alpha.md");
    assert!(rt.state.error.is_some());
}

#[test]
fn ambiguous_and_unsafe_names_do_not_offer_creation_or_open_a_random_tab() {
    let dir = fixture();
    dir.file("workspace/other/Beta.md", "# More");
    std::os::unix::fs::symlink(&dir.0, dir.0.join("workspace/escape")).unwrap();
    let mut rt = alpha(
        &dir,
        "[[notes/Beta]] [[Beta|ambiguous]] [[../Out]] [[escape/Away]] [[.git/Secret]]",
    );
    enter_link(&mut rt, "notes/Beta");
    command(&mut rt, '[');
    settle(&mut rt);
    for inside in ["ambiguous", "../Out", "escape/Away", ".git/Secret"] {
        enter_link(&mut rt, inside);
        assert_eq!(position(&rt).0, "Alpha.md");
        assert!(rt.find("prompt-confirm").is_none());
        assert!(rt.state.error.is_some(), "{inside}");
    }
}

#[test]
fn background_links_leave_the_current_caret_and_forward_history_alone() {
    let dir = fixture();
    let beta = "# Beta\n\n## Detail\n";
    dir.file("workspace/notes/Beta.md", beta);
    let mut rt = alpha(&dir, "# Alpha\n\nSee [[#End]].\n\n## End");
    let start = enter_link(&mut rt, "#End");
    let end = position(&rt).1;
    command(&mut rt, '[');
    settle(&mut rt);
    for link in ["#End", "Beta#Detail"] {
        follow(&mut rt, link, true);
        settle(&mut rt);
        assert_eq!(position(&rt), ("Alpha.md", start));
    }
    assert_eq!(
        rt.state.notes[1].edit.focus,
        beta.find("## Detail").unwrap()
    );
    command(&mut rt, ']');
    settle(&mut rt);
    assert_eq!(position(&rt), ("Alpha.md", end));
}

#[test]
fn a_link_to_a_distant_heading_in_another_note_reveals_the_line() {
    let dir = fixture();
    let beta = format!("# Beta\n\n{}## Detail\n", "Another line.\n\n".repeat(84));
    dir.file("workspace/notes/Beta.md", &beta);
    let mut rt = alpha(&dir, "[[Beta#Detail]]");
    enter_link(&mut rt, "Beta");
    let at = beta.find("## Detail").unwrap();
    assert_eq!(position(&rt), ("Beta.md", at));
    let [_, y, _, h] = rt.state.view_rect();
    let line = rt.text_line(rt.state.editor(), at).unwrap().rect;
    assert!(
        line[1] >= y && line[1] + line[3] <= y + h,
        "{line:?} in {y}, {h}"
    );
}

#[test]
fn source_draft_suggestions_follow_the_selection_and_ignore_preedit() {
    let dir = fixture();
    dir.file("workspace/Lab 1.md", "# One\n\nFirst experiment");
    dir.file("workspace/Lab 2.md", "# Two\n\nSecond experiment");
    let mut rt = open(&dir, false);
    command(&mut rt, 'n');
    settle(&mut rt);
    rt.click("source-toggle");
    settle(&mut rt);
    rt.ime(Ime::Preedit("[[Lab".into(), Some((5, 5)), Vec::new()));
    rt.frame(DT);
    assert!(rt.find("wiki-menu").is_none());
    type_text(&mut rt, "[[Lab");
    let check = |rt: &Runtime<State>, file: &str| {
        let selected = format!("wiki-{file}/wiki-highlight");
        let elements = rt.elements();
        assert!(elements.iter().any(|e| e.path.ends_with(&selected)));
        assert!(
            !elements
                .iter()
                .any(|e| e.key.as_deref() == Some("wiki-preview")
                    || e.text.as_deref().is_some_and(|t| t.contains("experiment")))
        );
    };
    settle(&mut rt);
    check(&rt, "Lab 1.md");
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    check(&rt, "Lab 2.md");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "[[Lab 2]]");
    assert!(rt.find("wiki-menu").is_none());
}
