//! ⌘; with the sidebar closed: the lines that link here, over the page.

use super::*;

const PAGE: &str = "peek-page";

/// Alpha, with links to it from two notes, and the sidebar closed.
fn linked() -> (Dir, Runtime<State>) {
    let dir = fixture();
    dir.file(
        "workspace/Cards.md",
        &format!(
            "---\ntags: [x]\n---\n\n# Cards\n\n{}- mercury (**[[Alpha]]**)\n- lithium, [again](/Alpha.md) and [[Alpha]]\n- [ ] sodium [[Alpha#top|the first]]\n\n{}",
            "Filler before.\n\n".repeat(40),
            "Filler after.\n\n".repeat(40),
        ),
    );
    dir.file(
        "workspace/notes/Beta.md",
        "See [[Alpha]] too.\n\n[[Cards]]\n",
    );
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    command(&mut rt, '/');
    settle(&mut rt);
    assert!(!rt.state.sidebar);
    (dir, rt)
}

fn peek(rt: &mut Runtime<State>) {
    command(rt, ';');
    wait_for(rt, "the peek", |rt| rt.find("peek-row-0").is_some());
    settle(rt);
}

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    // The preview glides to a line of the note it shows.
    for _ in 0..60 {
        rt.frame(DT);
    }
    settle(rt);
}

fn rows(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|el| {
            let key = el.key.as_deref();
            key.is_some_and(|key| key.starts_with("peek-row-"))
        })
        .filter_map(|el| el.label)
        .collect()
}

fn chosen(rt: &Runtime<State>) -> &str {
    rt.state.peek.chosen_label().unwrap()
}

fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    let elements = rt.elements();
    let found = elements.iter().find(|el| el.key.as_deref() == Some(key));
    found.unwrap_or_else(|| panic!("no {key}")).rect
}

/// Where the line that holds `text` is in the preview, from its middle, in points.
fn off_center(rt: &Runtime<State>, text: &str) -> f32 {
    let at = rt.state.peek.previewed().unwrap().find(text).unwrap();
    let line = rt.text_line("peek-note", at).unwrap().rect;
    let [_, y, _, h] = rect(rt, PAGE);
    line[1] + line[3] / 2.0 - (y + h / 2.0)
}

#[test]
fn the_peek_lists_every_line_and_shows_it_in_its_note() {
    let (_dir, mut rt) = linked();
    peek(&mut rt);
    assert!(!rt.state.sidebar, "the sidebar stays closed");
    assert_eq!(
        rows(&rt),
        [
            "mercury (Alpha), Cards.md, line 87",
            "lithium, again and Alpha, Cards.md, line 88",
            "sodium the first, Cards.md, line 89",
            "See Alpha too., notes/Beta.md, line 1",
        ]
    );
    assert_eq!(chosen(&rt), "mercury (Alpha)");
    assert!(off_center(&rt, "mercury").abs() < 24.0);

    press(&mut rt, Key::Down, Mods::NONE);
    assert_eq!(chosen(&rt), "lithium, again and Alpha");
    assert!(off_center(&rt, "lithium").abs() < 24.0);
    press(&mut rt, Key::Up, Mods::NONE);
    press(&mut rt, Key::Up, Mods::NONE);
    assert_eq!(chosen(&rt), "See Alpha too.");
    assert!(rt.state.peek.previewed().unwrap().starts_with("See "));

    // Reading on in the preview moves nothing else.
    press(&mut rt, Key::Home, Mods::NONE);
    let before = off_center(&rt, "mercury");
    press(&mut rt, Key::PageDown, Mods::NONE);
    assert!(off_center(&rt, "mercury") < before - 50.0);
    assert_eq!(chosen(&rt), "mercury (Alpha)");

    // Escape and the shortcut both go back to writing.
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.find(PAGE).is_none());
    type_text(&mut rt, "x");
    assert_eq!(rt.state.notes[0].edit.text.matches('x').count(), 1);
    peek(&mut rt);
    command(&mut rt, ';');
    settle(&mut rt);
    assert!(rt.find(PAGE).is_none() && !rt.state.sidebar);
}

#[test]
fn choosing_a_line_opens_its_note_with_the_caret_at_the_link() {
    let (dir, mut rt) = linked();
    peek(&mut rt);
    press(&mut rt, Key::Down, Mods::NONE);
    press(&mut rt, Key::Enter, Mods::NONE);
    let cards = dir.read("workspace/Cards.md");
    let note = rt.state.active_note().unwrap();
    assert_eq!(rt.state.notes[note].title, "Cards.md");
    let at = cards.find("[again]").unwrap();
    assert_eq!(rt.state.notes[note].edit.range(), (at, at));
    assert!(!rt.state.sidebar && rt.find(PAGE).is_none());
    let line = rt.text_line(EDITOR, at).unwrap().rect;
    let [_, y, _, h] = rect(&rt, "document");
    assert!(line[1] >= y && line[1] + line[3] <= y + h, "in view");
    type_text(&mut rt, "!");
    assert!(rt.state.notes[note].edit.text.contains("lithium, ![again]"));

    // The other way to open leaves the note that was asked about on the left.
    peek(&mut rt);
    assert_eq!(rows(&rt), ["Cards, notes/Beta.md, line 3"]);
    press(&mut rt, Key::Enter, Mods::CMD);
    let split = rt.state.panes.split.expect("a split");
    let titles = split.tabs.map(|tab| rt.state.tab_title(tab).0);
    assert_eq!(titles, ["Cards.md", "Beta.md"]);
}

#[test]
fn the_filter_keeps_lines_in_order_and_the_pointer_opens_one() {
    let (_dir, mut rt) = linked();
    peek(&mut rt);
    type_text(&mut rt, "CARDS u");
    settle(&mut rt);
    let left = rows(&rt);
    assert_eq!(left.len(), 3, "{left:?}");
    type_text(&mut rt, "m s");
    settle(&mut rt);
    assert_eq!(
        rows(&rt),
        [
            "lithium, again and Alpha, Cards.md, line 88",
            "sodium the first, Cards.md, line 89"
        ]
    );
    assert!(has_text(&rt, "2 of 4"));
    type_text(&mut rt, "zzz");
    settle(&mut rt);
    assert!(rows(&rt).is_empty() && rt.find(PAGE).is_none());
    assert!(has_text(&rt, "No backlinks match"));
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(rt.find("peek-query").is_some(), "there is nothing to open");
    press(&mut rt, Key::Escape, Mods::NONE);

    command(&mut rt, ';');
    wait_for(&mut rt, "the restored filter", |rt| {
        has_text(rt, "No backlinks match")
    });
    assert!(has_text(&rt, "CARDS um szzz"));
    assert!(rt.find("peek-scope").is_some());
    // The restored filter is selected, so the next keystroke replaces it.
    type_text(&mut rt, "Beta");
    settle(&mut rt);
    assert_eq!(rows(&rt).len(), 1);
    rt.click("peek-row-0");
    settle(&mut rt);
    let note = rt.state.active_note().unwrap();
    assert_eq!(rt.state.notes[note].title, "Beta.md");
}

#[test]
fn unsaved_links_count_and_a_note_without_any_says_so() {
    let (_dir, mut rt) = linked();
    command(&mut rt, 'p');
    type_text(&mut rt, "gamma");
    press(&mut rt, Key::Enter, Mods::NONE);
    command(&mut rt, ';');
    wait_for(&mut rt, "empty backlinks", |rt| {
        has_text(rt, "No notes link here")
    });
    assert!(rt.find("peek-query").is_some() && !rt.state.sidebar);
    assert!(rt.find("peek-scope").is_some());
    assert!(!has_text(&rt, "Navigate"));
    command(&mut rt, ';');
    assert!(rt.find("peek-query").is_none());
    type_text(&mut rt, "[[Alpha]] ");
    let note = rt.state.active_note().unwrap();
    assert!(rt.state.notes[note].edit.text.contains("[[Alpha]] "));

    command(&mut rt, 'p');
    type_text(&mut rt, "beta");
    press(&mut rt, Key::Enter, Mods::NONE);
    press(&mut rt, Key::Up, Mods::CMD);
    type_text(&mut rt, "Now [[Alpha]] twice. ");
    command(&mut rt, 'p');
    type_text(&mut rt, "alpha");
    press(&mut rt, Key::Enter, Mods::NONE);
    peek(&mut rt);
    assert!(
        rows(&rt).contains(&"Now Alpha twice. See Alpha too., notes/Beta.md, line 1".to_owned()),
        "{:?}",
        rows(&rt)
    );
}

#[test]
fn an_open_sidebar_still_shows_backlinks_and_zen_stays() {
    let (_dir, mut rt) = linked();
    command(&mut rt, '/');
    settle(&mut rt);
    command(&mut rt, ';');
    wait_for(&mut rt, "the view", |rt| {
        rt.find("backlink-Cards.md").is_some()
    });
    assert!(rt.find("peek-query").is_none());
    command(&mut rt, ';');
    settle(&mut rt);
    assert_eq!(rt.state.view, crate::sidebar::View::Workspace);
    rt.update(|s: &mut State, tx| s.toggle_zen(tx));
    settle(&mut rt);
    peek(&mut rt);
    assert!(rt.state.zen);
}

#[test]
fn only_the_part_of_a_long_note_around_the_line_is_drawn() {
    let (dir, mut rt) = linked();
    let body = |i: usize| format!("Paragraph {i} of a long note.\n\n");
    let long: String = (0..4000)
        .map(|i| {
            if i % 1000 == 500 {
                "- one\n- the [[Alpha]] line\n\n".into()
            } else {
                body(i)
            }
        })
        .collect();
    dir.file("workspace/Long.md", &long);
    dir.file(
        "workspace/List.md",
        &format!(
            "- first\n{}- to [[Alpha]]\n{}",
            "- item\n  - nested\n".repeat(2000),
            "- more\n".repeat(4000)
        ),
    );
    wait_for(&mut rt, "the files", |rt| {
        rt.state
            .workspace_files()
            .iter()
            .filter(|f| f.starts_with('L'))
            .count()
            == 2
    });
    peek(&mut rt);
    type_text(&mut rt, "l the alpha");
    settle(&mut rt);
    for _ in 0..4 {
        let text = rt.state.peek.previewed().unwrap();
        assert!(text.len() < 13 * 1024, "{}", text.len());
        assert!(text.contains("line"));
        assert!(off_center(&rt, "the [[Alpha]] line").abs() < 24.0);
        press(&mut rt, Key::Down, Mods::NONE);
    }
    press(&mut rt, Key::Escape, Mods::NONE);
    peek(&mut rt);
    type_text(&mut rt, "list.md");
    settle(&mut rt);
    assert!(off_center(&rt, "to [[Alpha]]").abs() < 24.0);
}

#[test]
fn a_day_lists_the_lines_that_mention_it() {
    let dir = fixture();
    dir.file("workspace/2026/12/06.md", "The moon.\n");
    dir.file(
        "workspace/Cards.md",
        "# Chemistry\n\n- hydrogen (@2026.12.13)\n- mercury (@2026.12.06)\n",
    );
    dir.file(
        "workspace/2026/11/30.md",
        "**Goals (@2026.11.30 to @2026.12.06):**\n",
    );
    let mut rt = open(&dir, false);
    let root = rt.state.workspace.as_ref().unwrap().root.clone();
    rt.update(move |s: &mut State, tx| {
        s.ui.prefs.edit_workspace(&root, |w| w.daily_notes = true);
        s.open_workspace_file("2026/12/06.md", tx);
        s.sidebar = false;
    });
    settle(&mut rt);
    peek(&mut rt);
    assert_eq!(
        rows(&rt),
        [
            "Goals (2026.11.30 to 2026.12.06):, 2026/11/30.md, line 1",
            "mercury (2026.12.06), Cards.md, line 4",
        ]
    );
}

#[test]
fn the_peek_renders_tables_images_and_math_like_a_tab() {
    let dir = fixture();
    dir.file(
        "workspace/bed.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="60"><rect width="160" height="60" fill="#8caaee"/></svg>"##,
    );
    dir.file(
        "workspace/Rich.md",
        "# Rich\n\nSee [[Alpha]] with $e^{i\\pi} + 1 = 0$.\n\n| Key | Value |\n| :--- | :--- |\n| a | 1 |\n\n$$\n\\sqrt{2}\n$$\n\n![Blue bed](bed.svg)\n",
    );
    dir.file(
        "workspace/Next.md",
        "# Next\n\nAlso [[Alpha]].\n\n$$\n\\frac{1}{2}\n$$\n",
    );
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    command(&mut rt, '/');
    settle(&mut rt);
    peek(&mut rt);
    type_text(&mut rt, "Next");
    settle(&mut rt);
    assert_eq!(chosen(&rt), "Also Alpha.");
    // Clear filter so Rich.md is next after Next.md, or select Rich.md directly.
    press(&mut rt, Key::Escape, Mods::NONE);
    peek(&mut rt);
    type_text(&mut rt, "Rich");
    settle(&mut rt);
    wait_for(&mut rt, "rich preview widgets", |rt| {
        let elements = rt.elements();
        let has_table = elements.iter().any(|el| el.role == "table");
        let has_image = elements
            .iter()
            .any(|el| el.label.as_deref() == Some("Blue bed"));
        let has_block_math = elements.iter().any(|el| {
            (el.key.as_deref().is_some_and(|k| k.starts_with("math-")) && el.role == "img")
                || el.label.as_deref().is_some_and(|l| l.contains("\\sqrt{2}"))
        });
        let has_inline_math = elements.iter().any(|el| {
            el.key
                .as_deref()
                .is_some_and(|k| k.starts_with("math-line-"))
        });
        has_table && has_image && has_block_math && has_inline_math
    });
}

fn has_text(rt: &Runtime<State>, text: &str) -> bool {
    let elements = rt.elements();
    elements.iter().any(|el| el.text.as_deref() == Some(text))
}

#[test]
fn workspace_search_peek_opens_unicode_match_and_preserves_sidebar() {
    let dir = fixture();
    let body = format!("first\r\n{}éclair needle here\r\n", "long ".repeat(100));
    dir.file("workspace/Search.md", &body);
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    command(&mut rt, '/');
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    assert!(rt.find("peek-query").is_some());
    type_text(&mut rt, "needle");
    wait_for(&mut rt, "search result", |rt| {
        rt.find("peek-row-0").is_some()
    });
    // Open immediately after the results arrive, even if the preview has not.
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    settle(&mut rt);
    let note = rt.state.active_note().unwrap();
    assert_eq!(rt.state.notes[note].title, "Search.md");
    let at = body.find("needle").unwrap();
    assert_eq!(rt.state.notes[note].edit.range(), (at, at));
    assert!(!rt.state.sidebar);
}

#[test]
fn workspace_search_peek_filters_drafts_and_opens_right_in_zen() {
    let (_dir, mut rt) = linked();
    type_text(&mut rt, "unsaved zebra ");
    rt.update(|s: &mut State, tx| s.toggle_zen(tx));
    settle(&mut rt);
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    type_text(&mut rt, "missing");
    type_text(&mut rt, " zebra");
    press(&mut rt, Key::Backspace, Mods::CMD);
    type_text(&mut rt, "zebra");
    wait_for(&mut rt, "draft result", |rt| {
        rt.find("peek-row-0").is_some()
    });
    assert!(chosen(&rt).contains("zebra"));
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.state.zen && !rt.state.sidebar);
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    assert!(has_text(&rt, "zebra"));
    wait_for(&mut rt, "draft result again", |rt| {
        rt.find("peek-row-0").is_some()
    });
    press(&mut rt, Key::Enter, Mods::CMD);
    assert!(rt.state.panes.split.is_some());
}

#[test]
fn workspace_search_with_visible_sidebar_stays_in_sidebar() {
    let dir = fixture();
    dir.file("workspace/Search.md", "sidebar needle\n");
    let mut rt = open(&dir, false);
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    type_text(&mut rt, "needle");
    wait_for(&mut rt, "sidebar hit", |rt| {
        rt.find("workspace-hit:Search.md:1").is_some()
    });
    assert!(rt.state.sidebar);
    assert!(rt.find("peek-query").is_none());
}

#[test]
fn workspace_search_centers_the_match_and_back_restores_the_current_note() {
    let dir = fixture();
    let body = format!(
        "# Alpha\n\n{}éclair needle here\n\n{}",
        "More text.\n\n".repeat(60),
        "Next.\n\n".repeat(60)
    );
    dir.file("workspace/Alpha.md", &body);
    let mut rt = open(&dir, false);
    rt.click("Alpha.md");
    settle(&mut rt);
    let from = rt.state.notes[0].edit.focus;
    command(&mut rt, '/');
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    type_text(&mut rt, "needle");
    wait_for(&mut rt, "selected preview", |rt| {
        rt.find("peek-note").is_some()
    });
    settle(&mut rt);
    assert!(off_center(&rt, "needle").abs() < 24.0);
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(rt.state.notes[0].edit.focus, body.find("needle").unwrap());
    command(&mut rt, '[');
    settle(&mut rt);
    assert_eq!(rt.state.notes[0].edit.focus, from);
    assert!(!rt.state.sidebar);
}

#[test]
fn search_and_backlinks_remember_separate_queries_and_refresh_results() {
    let (_dir, mut rt) = linked();
    let search = |rt: &mut Runtime<State>| press(rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    search(&mut rt);
    assert!(rt.find("peek-scope").is_some());
    assert!(has_text(&rt, "Search all notes"));
    assert!(!has_text(&rt, "Open right"));
    let empty = rect(&rt, "palette-footer");
    type_text(&mut rt, "violet");
    wait_for(&mut rt, "no results", |rt| has_text(rt, "No matches found"));
    search(&mut rt);
    assert!(rt.find("peek-query").is_none());
    type_text(&mut rt, "violet draft ");
    peek(&mut rt);
    type_text(&mut rt, "lithium");
    command(&mut rt, ';');
    search(&mut rt);
    wait_for(&mut rt, "new draft match", |rt| {
        rt.find("peek-row-0").is_some()
    });
    assert!(chosen(&rt).contains("violet draft"));
    assert_eq!(empty, rect(&rt, "palette-footer"));
    type_text(&mut rt, "mercury");
    wait_for(&mut rt, "replacement query", |rt| {
        rt.find("peek-row-0").is_some()
    });
    assert!(chosen(&rt).contains("mercury"));
    rt.click("palette-close");
    settle(&mut rt);
    peek(&mut rt);
    assert_eq!(rows(&rt).len(), 1);
    assert!(chosen(&rt).contains("lithium"));
    press(&mut rt, Key::Escape, Mods::NONE);
    search(&mut rt);
    assert!(has_text(&rt, "mercury"));
}

#[test]
fn panel_shortcuts_ignore_key_repeat_and_queries_stay_in_the_workspace() {
    let (dir, mut rt) = linked();
    for (key, mods) in [
        (Key::Command(';'), Mods::CMD),
        (Key::Command('f'), Mods::CMD | Mods::SHIFT),
    ] {
        press(&mut rt, key.clone(), mods);
        rt.repeat_key(KeyEvent {
            key: key.clone(),
            mods,
        });
        rt.frame(DT);
        assert!(rt.find("peek-query").is_some());
        type_text(&mut rt, "private filter");
        press(&mut rt, key, mods);
        assert!(rt.find("peek-query").is_none());
    }
    dir.file("other/Here.md", "# Here");
    dir.file("other/There.md", "[[Here]]");
    rt.update(|s, tx| s.switch_workspace(&dir.0.join("other"), tx));
    settle(&mut rt);
    rt.update(|s, tx| s.open_workspace_file("Here.md", tx));
    settle(&mut rt);
    if rt.state.sidebar {
        command(&mut rt, '/');
    }
    peek(&mut rt);
    assert!(!has_text(&rt, "private filter"));
    command(&mut rt, ';');
    press(&mut rt, Key::Command('f'), Mods::CMD | Mods::SHIFT);
    assert!(has_text(&rt, "Search all notes"));
}
