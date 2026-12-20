use super::*;

#[test]
fn right_sidebar_can_follow_the_note_while_the_file_explorer_stays_open() {
    let dir = fixture();
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    rt.click("right-sidebar-toggle");
    settle(&mut rt);
    rt.click("right-sidebar-views");
    settle(&mut rt);
    rt.click("menu-view-outline");
    settle(&mut rt);
    assert_eq!(rt.state.view, crate::sidebar::View::Workspace);
    assert_eq!(rt.state.right_view, Some(crate::sidebar::View::Outline));
    assert!(rt.find("Alpha.md").is_some());
    assert!(rt.find("outline-heading-0").is_some());

    rt.click("right-sidebar-views");
    settle(&mut rt);
    rt.click("menu-view-search");
    settle(&mut rt);
    assert_eq!(rt.state.right_view, Some(crate::sidebar::View::Search));
    assert!(rt.find("workspace-search-query").is_some());
    rt.click("right-sidebar-toggle");
    settle(&mut rt);
    assert!(!rt.state.right_sidebar);
    assert!(rt.state.sidebar);
    rt.click("right-sidebar-toggle");
    settle(&mut rt);
    assert_eq!(rt.state.right_view, Some(crate::sidebar::View::Search));
}

#[test]
fn outline_tracks_the_live_document_and_reveals_the_selected_heading() {
    let mut rt = runtime(State::load(None).unwrap().with_prefs(None));
    command(&mut rt, 'n');
    let middle = "A wrapping paragraph with 🌿 and several words.\n\n".repeat(40);
    let prefix = "# 🌿 **Garden**\n\n```md\n## Hidden\n```\n\n";
    let headings = "## **Summer** [plans](other.md)\n\n### Seeds\n\n";
    let source = format!("{prefix}{middle}{headings}");
    type_text(&mut rt, &source);
    rt.click("view-outline");
    settle(&mut rt);

    let section = prefix.len() + middle.len();
    let seeds = section + headings.find("###").unwrap();
    let section_key = format!("outline-heading-{section}");
    let seeds_key = format!("outline-heading-{seeds}");
    let rows = rt
        .elements()
        .into_iter()
        .filter(|el| {
            el.key
                .as_deref()
                .is_some_and(|key| key.starts_with("outline-heading-"))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rows.iter()
            .filter_map(|el| el.label.as_deref())
            .collect::<Vec<_>>(),
        ["🌿 Garden", "Summer plans", "Seeds"]
    );
    assert!(rows[2].item_selected);

    rt.click("outline-heading-0");
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.range(), (0, 0));
    rt.click(&section_key);
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.range(), (section, section));
    let elements = rt.elements();
    let document = elements
        .iter()
        .find(|el| el.key.as_deref() == Some("document"))
        .unwrap();
    let editor = elements
        .iter()
        .find(|el| el.key.as_deref() == Some(EDITOR))
        .unwrap();
    let caret = editor.caret.unwrap();
    assert!(editor.focused);
    assert!(
        caret[1] >= document.rect[1] && caret[1] + caret[3] <= document.rect[1] + document.rect[3]
    );
    assert!(
        elements
            .iter()
            .any(|el| el.key.as_deref() == Some(&section_key) && el.item_selected)
    );

    rt.click("source-toggle");
    rt.click(&seeds_key);
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.range(), (seeds, seeds));
    type_text(&mut rt, "## Added from the editor\n\n");
    settle(&mut rt);
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.label.as_deref() == Some("Added from the editor"))
    );
    rt.click("view-workspace");
    settle(&mut rt);
    assert!(rt.find(&section_key).is_none());
}

#[test]
fn backlinks_resolve_real_links_and_use_unsaved_buffers_after_the_tab_closes() {
    let dir = fixture();
    dir.file("workspace/Target note.md", "# Target\n\n[[Target note]]\n");
    dir.file(
        "workspace/notes/Markdown.md",
        "[direct](../Target%20note.md#target) and [reference][id]\n\n[id]: </Target note.md>\n",
    );
    dir.file(
        "workspace/Wiki.md",
        "[[target NOTE#Target|alias]] twice ![[Target note]]",
    );
    dir.file(
        "workspace/References.md",
        "[read this][tArGeT]\n\n[Target]: </Target note.md>",
    );
    dir.file("workspace/Other.md", "# Other\n");
    dir.file(
        "workspace/Unused.md",
        "[id]: <Target note.md>\n\n[undefined]",
    );
    dir.file(
        "workspace/Code.md",
        "`[[Target note]]`\n\n```md\n[link](<Target note.md>)\n```\n\n    [[Target note]]\n",
    );
    dir.file("workspace/NotLinks.md", "Target note.md\n\n![image](<Target note.md>)\n\n[remote](https://example.org/Target%20note.md)\n");
    dir.file("workspace/.git/NotListed.md", "[[Target note]]");
    dir.file("another-workspace/Outside.md", "[[Target note]]");
    let mut rt = open(&dir, false);

    rt.click("Target note.md");
    command(&mut rt, ';');
    settle(&mut rt);
    wait_for(&mut rt, "backlinks", |rt| paths(rt).len() == 3);
    assert_eq!(
        paths(&rt),
        ["References.md", "Wiki.md", "notes/Markdown.md"]
    );

    rt.click("backlink-notes/Markdown.md");
    settle(&mut rt);
    let active = rt.state.active_note().unwrap();
    assert_eq!(rt.state.notes[active].title, "Markdown.md");
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.text.as_deref() == Some("No notes link to this note."))
    );

    command(&mut rt, 'a');
    type_text(&mut rt, "I removed the links from this buffer.");
    command(&mut rt, 'w');
    open_from_tree(&mut rt, "Other.md");
    type_text(&mut rt, "\n[[Target note]]");
    command(&mut rt, 'w');
    open_from_tree(&mut rt, "Target note.md");
    wait_for(&mut rt, "edited backlinks", |rt| {
        paths(rt) == ["Other.md", "References.md", "Wiki.md"]
    });

    rt.click("backlink-Other.md");
    settle(&mut rt);
    let active = rt.state.active_note().unwrap();
    assert!(rt.state.notes[active].edit.text.contains("[[Target note]]"));
    assert_eq!(dir.read("workspace/Other.md"), "# Other\n");
    assert!(dir.read("workspace/notes/Markdown.md").contains("[direct]"));

    open_from_tree(&mut rt, "Target note.md");
    dir.file("workspace/Wiki.md", "Removed outside Hibi.");
    wait_for(&mut rt, "backlinks after an outside edit", |rt| {
        paths(rt) == ["Other.md", "References.md"]
    });
}

#[test]
fn workspace_search_opens_and_reveals_workspace_hits_and_tracks_edits() {
    let dir = Dir::new();
    let needle = "searchable İris";
    let long_note = format!(
        "# Details\n{}A SEARCHABLE İRIS grows here.\n",
        "Other plants.\n".repeat(90)
    );
    dir.file("outside.md", "searchable İris");
    dir.file("workspace/.hidden.md", "searchable İris");
    dir.file("workspace/notes/Details.md", &long_note);
    dir.file(
        "workspace/Plants.md",
        "Searchable İris.\nAnother searchable İris.\n",
    );
    dir.file(
        "second/Fresh.md",
        "Only this workspace has a searchable İris.\n",
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.0.join("outside.md"), dir.0.join("workspace/Link.md")).unwrap();

    let mut state = State::load(None).unwrap().with_prefs(None);
    state.ui.prefs.autosave.enabled = false;
    state.ui.prefs.all_files = false;
    state.open_file(&dir.0.join("outside.md")).unwrap();
    let mut rt = runtime(state);
    let shift_command = |rt: &mut Runtime<State>, key| {
        rt.key(KeyEvent {
            key: Key::Command(key),
            mods: Mods {
                shift: true,
                ..Mods::CMD
            },
        });
        rt.frame(DT);
    };
    let plain_key = |rt: &mut Runtime<State>, key| {
        rt.key(KeyEvent {
            key,
            mods: Mods::NONE,
        });
        rt.frame(DT);
    };
    let has_text = |rt: &Runtime<State>, value| {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(value))
    };

    shift_command(&mut rt, 'f');
    type_text(&mut rt, needle);
    assert!(has_text(&rt, "No workspace open"));
    assert!(rt.find("workspace-hit:outside.md:1").is_none());

    shift_command(&mut rt, 'o');
    rt.resolve_file_dialog(Some(dir.0.join("workspace")))
        .unwrap();
    rt.frame(DT);
    wait_for(&mut rt, "workspace search results", |rt| {
        has_text(rt, "3 matches in 2 files")
    });
    assert!(rt.find("workspace-hit:notes/Details.md:92").is_some());
    assert!(rt.find("workspace-hit:Plants.md:1").is_some());
    assert!(rt.find("workspace-hit:Plants.md:2").is_some());
    assert!(rt.find("workspace-hit:.hidden.md:1").is_none());
    assert!(rt.find("workspace-hit:Link.md:1").is_none());

    rt.click("workspace-search-file:Plants.md");
    settle(&mut rt);
    assert!(rt.find("workspace-hit:Plants.md:1").is_none());
    rt.click("workspace-search-file:Plants.md");
    settle(&mut rt);
    rt.click("workspace-hit:notes/Details.md:92");
    settle(&mut rt);
    let note = &rt.state.notes[rt.state.active_note().unwrap()];
    assert_eq!(note.title, "Details.md");
    assert_eq!(note.edit.focus, long_note.find("A SEARCHABLE").unwrap());
    assert!(rt.scroll_offset_f64("document").unwrap().1 > 500.0);

    command(&mut rt, 'a');
    type_text(&mut rt, "Draft replaces the disk result.");
    wait_for(&mut rt, "updated draft results", |rt| {
        has_text(rt, "2 matches in 1 file")
    });
    assert!(rt.find("workspace-hit:notes/Details.md:92").is_none());
    assert_eq!(dir.read("workspace/notes/Details.md"), long_note);

    shift_command(&mut rt, 'f');
    type_text(&mut rt, "draft replaces");
    wait_for(&mut rt, "draft match", |rt| {
        has_text(rt, "1 match in 1 file")
    });
    assert!(rt.find("workspace-hit:notes/Details.md:1").is_some());
    assert!(rt.find("workspace-hit:Plants.md:1").is_none());
    plain_key(&mut rt, Key::Down);
    plain_key(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.notes[rt.state.active_note().unwrap()].edit.focus,
        0
    );

    shift_command(&mut rt, 'f');
    type_text(&mut rt, needle);
    dir.file("workspace/Plants.md", "A disk edit removed both matches.\n");
    wait_for(&mut rt, "outside edit reflected in search", |rt| {
        has_text(rt, "No matches found")
    });
    shift_command(&mut rt, 'o');
    rt.resolve_file_dialog(Some(dir.0.join("second"))).unwrap();
    rt.frame(DT);
    wait_for(&mut rt, "new workspace results", |rt| {
        rt.find("workspace-hit:Fresh.md:1").is_some()
    });
    assert!(rt.find("workspace-hit:Plants.md:1").is_none());

    shift_command(&mut rt, 'f');
    plain_key(&mut rt, Key::Escape);
    assert!(has_text(&rt, "Type to find text across all notes."));
    plain_key(&mut rt, Key::Escape);
    assert!(rt.find("workspace-tree").is_some());
    rt.click("view-search");
    assert!(rt.find("workspace-search-query").is_some());
}

/// Opens a file from the tree, then returns to its backlinks.
fn open_from_tree(rt: &mut Runtime<State>, name: &str) {
    rt.click("view-workspace");
    rt.frame(DT);
    rt.click(name);
    rt.click("view-backlinks");
    rt.click(EDITOR);
    rt.frame(DT);
}

fn paths(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|el| {
            el.key
                .as_deref()
                .is_some_and(|key| key.starts_with("backlink-"))
        })
        .filter_map(|el| el.label)
        .collect()
}

#[test]
fn tag_search_uses_markdown_syntax_and_tracks_unsaved_notes() {
    let dir = fixture();
    dir.file(
        "workspace/Alpha.md",
        "See #Ideas/Native and #ideas/native.\n",
    );
    dir.file("workspace/notes/Beta.md", "# Heading #ideas/native\n\n`#ideas/native`\n\n[#ideas/native](note.md)\n\n#ideas/native-extra\n");
    let mut rt = open(&dir, false);
    rt.click("view-search");
    settle(&mut rt);
    rt.click("view-tags");
    settle(&mut rt);
    wait_for(&mut rt, "tag inventory", |rt| {
        rt.find("workspace-tag:ideas/native").is_some()
            && rt.find("workspace-tag:ideas/native-extra").is_some()
    });
    rt.click("workspace-tag:ideas/native");
    wait_for(&mut rt, "matching tag", |rt| {
        rt.find("workspace-hit:Alpha.md:1").is_some()
    });
    assert!(rt.elements().iter().all(|el| {
        !el.key
            .as_deref()
            .unwrap_or_default()
            .starts_with("workspace-hit:notes/Beta.md")
    }));
    rt.click("workspace-hit:Alpha.md:1");
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].title, "Alpha.md");
    command(&mut rt, 'a');
    rt.key(KeyEvent::from(Key::Backspace));
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.text, "");
    wait_for(&mut rt, "results to include the unsaved removal", |rt| {
        rt.find("workspace-hit:Alpha.md:1").is_none()
            && rt.find("workspace-tag:ideas/native").is_none()
    });
}

#[test]
fn tags_include_yaml_metadata_and_ignore_non_markdown_files() {
    let dir = fixture();
    dir.file(
        "workspace/Alpha.md",
        "---\r\ntags:\r\n  - Garden\r\n  - '#research/notes'\r\n---\r\n\r\nA note.\r\n",
    );
    dir.file("workspace/notes/deep/Gamma.txt", "#text-only");
    let mut rt = open(&dir, false);
    rt.click("view-search");
    settle(&mut rt);
    rt.click("view-tags");
    settle(&mut rt);
    wait_for(&mut rt, "frontmatter tags", |rt| {
        rt.find("workspace-tag:garden").is_some()
            && rt.find("workspace-tag:research/notes").is_some()
    });
    assert!(rt.find("workspace-tag:text-only").is_none());
    rt.click("workspace-tag:research/notes");
    wait_for(&mut rt, "frontmatter tag line", |rt| {
        rt.find("workspace-hit:Alpha.md:4").is_some()
    });
}
