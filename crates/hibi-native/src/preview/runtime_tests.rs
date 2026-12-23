//! The preview driven through `Runtime`: clicks, shortcuts and undo across both views.

use rune::{Env, Key, KeyEvent, Mods, PhysicalInput, Runtime, TextEdit};

use crate::app;
use crate::panes::View;
use crate::preview::{Preview, Window};
use crate::session::{State, Tab};

const DT: f64 = 1.0 / 60.0;
const NOTE: &str = "# Tasks\n\n- [ ] first\n- [x] second\n\nSee [docs](https://example.org/a) and [[Reading list]].\n\nplain end";

fn runtime(source: &str) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    state.samples();
    let note = &mut state.notes[0];
    note.edit = TextEdit::new(source).into();
    note.edit.set_caret(source.len());
    note.reparse(&state.parser);
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(false, 2.0));
    rt.frame(0.0);
    rt.click("note-editor");
    // The click put the caret under the pointer; the tests start from the end of the note.
    rt.state.notes[0].edit.set_caret(source.len());
    rt.frame(DT);
    rt
}

/// A point that the editor hit-tests into `lo..=hi`, found by scanning along the line of `lo`.
fn point_in(rt: &Runtime<State>, lo: usize, hi: usize) -> (f32, f32) {
    let line = rt.text_line("note-editor", lo).expect("a line");
    let y = line.rect[1] + line.rect[3] / 2.0;
    let mut x = line.rect[0];
    while x < line.rect[0] + line.rect[2] {
        if rt
            .text_offset_at("note-editor", x, y)
            .is_some_and(|offset| (lo..=hi).contains(&offset))
        {
            return (x, y);
        }
        x += 1.0;
    }
    panic!("nothing at {lo}..={hi} on its line");
}

/// Click on the text at bytes `lo..=hi` with `mods` held.
fn press(rt: &mut Runtime<State>, lo: usize, hi: usize, mods: Mods) {
    let (x, y) = point_in(rt, lo, hi);
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.frame(DT);
}

fn command(rt: &mut Runtime<State>, key: char, mods: Mods) {
    rt.key(KeyEvent {
        key: Key::Command(key),
        mods: Mods::CMD | mods,
    });
    rt.frame(DT);
}

fn text(rt: &Runtime<State>) -> &str {
    &rt.state.notes[0].edit.text
}

fn first_done() -> String {
    NOTE.replacen("[ ]", "[x]", 1)
}

fn both_flipped() -> String {
    first_done().replacen("[x] second", "[ ] second", 1)
}

#[test]
fn clicking_a_checkbox_flips_the_marker_in_one_undoable_edit() {
    let first = NOTE.find("[ ]").unwrap();
    let second = NOTE.find("[x]").unwrap();
    let mut rt = runtime(NOTE);
    press(&mut rt, first, first + 3, Mods::NONE);
    assert_eq!(text(&rt), first_done());
    assert!(
        rt.state.notes[0].edited_at.is_some(),
        "the widget uses the normal edit path"
    );
    press(&mut rt, second, second + 3, Mods::NONE);
    assert_eq!(text(&rt), both_flipped());
    // The parse follows, so the markers stay clickable.
    assert_eq!(
        rt.state.notes[0].nodes(),
        rt.state.parser.parse(text(&rt)).unwrap()
    );

    // Each click is its own undo step, in the preview and in the source.
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), first_done());
    rt.click("source-toggle");
    assert_eq!(rt.state.view_mode(), View::Source);
    rt.click("note-editor");
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), NOTE);
    command(&mut rt, 'z', Mods::SHIFT);
    assert_eq!(text(&rt), first_done());
    rt.click("preview-toggle");
    assert_eq!(rt.state.view_mode(), View::Normal);
    rt.click("note-editor");
    command(&mut rt, 'z', Mods::SHIFT);
    assert_eq!(text(&rt), both_flipped());
    assert_eq!(
        rt.state.notes[0].nodes(),
        rt.state.parser.parse(text(&rt)).unwrap()
    );
}

#[test]
fn a_checkbox_click_does_not_merge_into_the_typing_before_it() {
    let first = NOTE.find("[ ]").unwrap();
    let mut rt = runtime(NOTE);
    rt.ime(rune::Ime::Commit("!".into()));
    rt.frame(DT);
    let typed = text(&rt).to_owned();
    press(&mut rt, first, first + 3, Mods::NONE);
    assert_ne!(text(&rt), typed);
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), typed);
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), NOTE);
}

#[test]
fn links_open_with_command_click_and_plain_clicks_only_edit() {
    let mut rt = runtime(NOTE);
    let docs = NOTE.find("docs").unwrap();
    press(&mut rt, docs, docs + 4, Mods::NONE);
    assert!(rt.take_url_requests().is_empty());
    assert_eq!(text(&rt), NOTE);
    press(&mut rt, docs, docs + 4, Mods::CMD);
    let requests = rt.take_url_requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(format!("{requests:?}").contains("https://example.org/a"));
}

#[test]
fn command_clicking_a_wikilink_opens_the_matching_note() {
    let mut rt = runtime(NOTE);
    let link = NOTE.find("Reading").unwrap();
    assert_eq!(rt.state.active_note(), Some(0));
    press(&mut rt, link, link + 12, Mods::NONE);
    assert_eq!(rt.state.active_note(), Some(0));
    press(&mut rt, link, link + 12, Mods::CMD);
    // The link opens on the next frame, so that its tab can animate in.
    for _ in 0..3 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.active_note(), Some(1));
    assert_eq!(rt.state.notes[1].title, "Reading list.md");
}

#[test]
fn wikilink_targets_ignore_case_extension_folders_and_anchors() {
    let mut rt = runtime(NOTE);
    for target in [
        "reading LIST",
        "Reading list.md",
        "notes/Reading list#Top",
        "Reading list|alias",
    ] {
        rt.state.active = Some(Tab::Note(0));
        rt.update(|s: &mut State, tx| s.open_link(target, tx));
        assert_eq!(rt.state.active_note(), Some(1), "{target}");
    }
    rt.state.active = Some(Tab::Note(0));
    rt.update(|s: &mut State, tx| s.open_link("Missing", tx));
    assert_eq!(rt.state.active_note(), Some(0));
}

#[test]
fn table_click_reveals_the_cell_source_and_edits_share_undo() {
    let source = "Before\n\n| Name | Value |\n| :--- | ---: |\n| **Å** | `é\\|b` |\n| |\n\nAfter";
    let start = source.find('|').unwrap();
    let table = format!("table-{start}");
    let body_cell = format!("{table}-1-1");
    let mut rt = runtime(source);
    let role = |rt: &Runtime<State>, key: &str| {
        let elements = rt.elements();
        let found = elements.iter().find(|e| e.key.as_deref() == Some(key));
        found.map(|e| e.role.to_string())
    };
    assert_eq!(role(&rt, &table).as_deref(), Some("table"));
    assert_eq!(
        role(&rt, &format!("{table}-0-0")).as_deref(),
        Some("columnheader")
    );
    assert_eq!(role(&rt, &body_cell).as_deref(), Some("cell"));
    let shown = rt
        .elements()
        .iter()
        .find_map(|e| (e.key.as_deref() == Some(&body_cell)).then(|| e.text.clone()));
    assert_eq!(shown.flatten().as_deref(), Some("é|b"));

    rt.click(&body_cell);
    rt.frame(2.0 * DT);
    let at = source.find("`é").unwrap();
    assert_eq!(rt.state.notes[0].edit.focus, at);
    assert!(gone(&mut rt, &table));
    rt.ime(rune::Ime::Commit("Q".into()));
    rt.frame(3.0 * DT);
    let mut edited = source.to_owned();
    edited.insert(at, 'Q');
    assert_eq!(text(&rt), edited);

    rt.click("source-toggle");
    assert_eq!(rt.state.view_mode(), View::Source);
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), source);
    rt.click("preview-toggle");
    command(&mut rt, 'a', Mods::NONE);
    assert_eq!(rt.state.notes[0].edit.anchor, 0);
    assert_eq!(rt.state.notes[0].edit.focus, source.len());
    assert!(gone(&mut rt, &table));
}

#[test]
fn file_image_draws_below_its_source_line_and_keeps_the_editable_destination() {
    use rune::rune_a11y::Role;
    use std::path::PathBuf;
    use std::time::Duration;

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir =
        Fixture(std::env::temp_dir().join(format!("hibi-preview-image-{}", std::process::id())));
    std::fs::create_dir(&dir.0).unwrap();
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><rect width="120" height="60" fill="#3b82f6"/></svg>"##;
    std::fs::write(dir.0.join("blue tile.svg"), svg).unwrap();
    let note = dir.0.join("note.md");
    let source = "Before\n\n![Blue tile](blue%20tile.svg)\n\n![Remote](https://invalid.invalid/a.png)\n\n![Missing](missing.png)\n\nAfter";
    std::fs::write(&note, source).unwrap();
    let mut state = State::load(Some(&note)).unwrap().with_prefs(None);
    state.notes[0].edit.set_caret(source.len());
    let mut rt = app(state).headless_runtime((1050.0, 720.0), Env::new(false, 2.0));
    let image = format!("image-{}", source.find("![Blue").unwrap());
    let remote = format!("image-{}", source.find("![Remote").unwrap());
    let missing = format!("image-{}", source.find("![Missing").unwrap());
    for n in 0..200 {
        rt.frame(n as f64 * DT);
        if has_element(&rt, &image) && has_element(&rt, &missing) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!has_element(&rt, &remote));
    let tree = rt.accessibility_tree();
    let img = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(image.as_str()))
        .unwrap()
        .1
        .clone();
    assert_eq!(img.role(), Role::Image);
    assert_eq!(img.label(), Some("Blue tile"));
    let bounds = img.bounds().unwrap();
    assert!((bounds.width() - 120.0).abs() < 1.0, "{bounds:?}");
    assert!((bounds.height() - 60.0).abs() < 1.0, "{bounds:?}");
    assert!(
        tree.nodes
            .iter()
            .any(|(_, n)| n.author_id() == Some(missing.as_str()) && n.label() == Some("Missing"))
    );

    rt.click(&image);
    rt.frame(4.0);
    assert_eq!(
        rt.state.notes[0].edit.focus,
        source.find("Blue tile").unwrap()
    );
    assert!(has_element(&rt, &image));
    rt.ime(rune::Ime::Commit("A ".into()));
    rt.frame(4.0 + DT);
    assert!(text(&rt).contains("![A Blue tile](blue%20tile.svg)"));
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), source);
    rt.click("source-toggle");
    assert!(gone(&mut rt, &image));
}

/// Whether `key` is off screen once its exit has played.
fn gone(rt: &mut Runtime<State>, key: &str) -> bool {
    for _ in 0..40 {
        rt.frame(DT);
    }
    !has_element(rt, key)
}

fn has_element(rt: &Runtime<State>, key: &str) -> bool {
    rt.elements()
        .iter()
        .any(|element| element.key.as_deref() == Some(key))
}

/// Waits for the worker to deliver `key`. It may run the real `typst`, which is slow to start
/// while the other tests keep every core busy.
fn arrives(rt: &mut Runtime<State>, key: &str) {
    let start = std::time::Instant::now();
    while start.elapsed().as_secs() < 30 {
        rt.frame(DT);
        if has_element(rt, key) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{key} never arrived");
}

#[test]
fn formulas_are_drawn_and_a_click_or_the_arrow_keys_bring_back_their_source() {
    let source =
        "Top\n\nEnergy is $E = mc^2$ here.\n\n$$\n\\frac{1}{2}\n$$\n\nBad $\\frac{a$ one.\n\nEnd";
    let mut rt = runtime(source);
    let line = source.find("Energy").unwrap();
    let block = source.find("$$").unwrap();
    let (line_key, block_key) = (format!("math-line-{line}"), format!("math-{block}"));
    arrives(&mut rt, &line_key);
    arrives(&mut rt, &block_key);
    let bad = source.find("Bad").unwrap();
    assert!(
        !has_element(&rt, &format!("math-line-{bad}")),
        "stays as source"
    );

    rt.click(&line_key);
    assert!(gone(&mut rt, &line_key));
    let end = source.find(" here.").unwrap() + " here.".len();
    assert_eq!(rt.state.notes[0].edit.focus, end);
    rt.ime(rune::Ime::Commit("!".into()));
    rt.frame(DT);
    assert!(text(&rt).contains("$E = mc^2$ here.!"));
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), source);

    // Up from the next line lands in the formula's block, not beyond it.
    let after = source.find("Bad").unwrap();
    rt.state.notes[0].edit.set_caret(after);
    arrives(&mut rt, &block_key);
    for _ in 0..3 {
        rt.key(KeyEvent::from(Key::Up));
        rt.frame(DT);
        let at = rt.state.notes[0].edit.focus;
        if (block..block + 16).contains(&at) {
            assert!(gone(&mut rt, &block_key));
            return;
        }
    }
    panic!(
        "the arrow keys skipped the block, to {}",
        rt.state.notes[0].edit.focus
    );
}

#[test]
fn typst_fences_and_documents_are_typeset_and_errors_say_why() {
    let source =
        "```typst\n$ x^2 $\n```\n\n```typst\n#nope()\n```\n\n```rust\nlet x = 1;\n```\n\nEnd";
    let mut rt = runtime(source);
    arrives(&mut rt, "typst-0");
    let bad = source.find("```typst\n#nope").unwrap();
    arrives(&mut rt, &format!("typst-error-{bad}"));
    assert!(!has_element(&rt, &format!("typst-{bad}")));

    rt.update(|s: &mut State, _| {
        s.notes[0].title = "Desk.typ".into();
        s.notes[0].edit = TextEdit::new("= One\n#pagebreak()\n= Two").into();
    });
    arrives(&mut rt, "typst-page-1");
    // While a broken edit can't compile, the last good pages stay up beside the reason.
    rt.update(|s: &mut State, _| s.notes[0].edit = TextEdit::new("#nope()").into());
    arrives(&mut rt, "typst-error");
    assert!(has_element(&rt, "typst-page-1"));
    rt.update(|s: &mut State, _| s.notes[0].edit = TextEdit::new("= Recovered").into());
    arrives(&mut rt, "typst-page-0");
    for _ in 0..250 {
        if !has_element(&rt, "typst-page-1") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    assert!(!has_element(&rt, "typst-page-1"));
    rt.click("source-toggle");
    rt.frame(DT);
    assert!(has_element(&rt, "note-editor"));
}

#[test]
#[ignore = "manual check of a real document: set HIBI_NOTE to a .typ or .tex file"]
fn a_real_document_is_typeset() {
    let path = std::env::var_os("HIBI_NOTE").expect("HIBI_NOTE");
    let state = State::load(Some(std::path::Path::new(&path))).unwrap();
    let program = state.notes[state.active_note().unwrap()]
        .engine()
        .unwrap()
        .command();
    let first = format!("{program}-page-0");
    let prefix = format!("{program}-page-");
    let error = format!("{program}-error");
    let mut rt = app(state).headless_runtime((1050.0, 900.0), Env::new(true, 2.0));
    let started = std::time::Instant::now();
    while !has_element(&rt, &first) {
        rt.frame(DT);
        let shown: Vec<_> = rt
            .elements()
            .iter()
            .filter_map(|e| e.text.clone())
            .collect();
        assert!(!has_element(&rt, &error), "{shown:?}");
        assert!(started.elapsed().as_secs() < 60, "timed out");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let pages = rt
        .elements()
        .iter()
        .filter(|e| {
            let key = e.key.as_deref().unwrap_or("");
            key.starts_with(&prefix)
        })
        .count();
    println!("{pages} pages in {:.2?}", started.elapsed());
}

#[test]
fn shift_click_opens_the_clicked_tag_in_the_sidebar() {
    let source = "Track #ideas/native in this note.";
    let mut rt = runtime(source);
    let at = source.find('#').unwrap();
    press(&mut rt, at + 2, at + 10, Mods::SHIFT);
    for _ in 0..5 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.view, crate::sidebar::View::Tags);
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.text.as_deref() == Some("#ideas/native"))
    );
}

#[test]
fn clicking_a_revealed_wikilink_or_heading_keeps_the_caret_collapsed() {
    let source = "\
1. First achievement at competition\n\
2. Second achievement at competition with a longer title line\n\
3. Third achievement at competition with a longer title line\n\
4. Fourth achievement at competition\n\
5. Fifth achievement at competition\n\
\n\
### Extracurriculars\n\
\n\
[[ECs|See Detail]]\n\
\n\
### Recommendation Letters\n\
\n\
- Mr. Alpha (teacher; club sponsor)\n\
- Mr. Beta (teacher; seminar advisor)\n\
  Lots of good notes about both.\n";
    let mut rt = runtime(source);
    let alpha = source.find("Alpha").unwrap();
    press(&mut rt, alpha, alpha + 5, Mods::NONE);
    assert_eq!(
        rt.state.notes[0].edit.anchor,
        rt.state.notes[0].edit.focus,
        "clicking Alpha selected text: {:?}",
        (rt.state.notes[0].edit.anchor, rt.state.notes[0].edit.focus)
    );

    // Click See Detail with a tiny 2px trackpad jitter before pointer_up.
    let detail = source.find("See Detail").unwrap();
    let (x, y) = point_in(&rt, detail, detail + 10);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_move(x + 2.0, y);
    rt.frame(DT);
    rt.pointer_up(x + 2.0, y);
    rt.frame(DT);
    let (a, f) = (rt.state.notes[0].edit.anchor, rt.state.notes[0].edit.focus);
    let len = a.abs_diff(f);
    eprintln!(
        "After clicking See Detail with 2px jitter: anchor={a} focus={f} len={len} text={:?}",
        &source[a.min(f)..a.max(f)]
    );
    assert_eq!(
        a,
        f,
        "clicking See Detail with 2px jitter selected {:?}",
        &source[a.min(f)..a.max(f)]
    );

    // Click See Detail cleanly and check no multi-line selection forms.
    press(&mut rt, detail, detail + 10, Mods::NONE);
    let (a, f) = (rt.state.notes[0].edit.anchor, rt.state.notes[0].edit.focus);
    eprintln!("After clean click on See Detail: anchor={a} focus={f}");
    assert_eq!(
        a,
        f,
        "clean click selected {:?}",
        &source[a.min(f)..a.max(f)]
    );
}

#[test]
fn typst_and_latex_source_panes_get_syntax_highlighting_spans() {
    use crate::preview::{code, typeset::Engine};
    let scheme = crate::prefs::Prefs::default().scheme(true);
    let theme = &scheme.colors;
    let kit = crate::ui::kit(scheme);

    assert_eq!(
        Engine::for_title("hw.typ").unwrap().syntax_lang(),
        Some("typst")
    );
    assert_eq!(
        Engine::for_title("paper.tex").unwrap().syntax_lang(),
        Some("latex")
    );
    assert_eq!(Engine::for_title("notes.org").unwrap().syntax_lang(), None);

    let typ_src = "// A comment\n#let greeting = \"hi\"\n= Heading\n";
    let typ_spans = code::source_spans("typst", typ_src, theme, &kit).expect("typst spans");
    assert!(!typ_spans.is_empty(), "expected Typst highlight spans");
    let comment_color = crate::color(theme.syntax_comment);
    assert!(
        typ_spans.iter().any(|s| s.color == comment_color),
        "expected Typst comment color in spans"
    );

    let tex_src = "% A comment\n\\documentclass{article}\n\\section{Intro}\n";
    let tex_spans = code::source_spans("latex", tex_src, theme, &kit).expect("latex spans");
    assert!(!tex_spans.is_empty(), "expected LaTeX highlight spans");
    assert!(
        tex_spans.iter().any(|s| s.color == comment_color),
        "expected LaTeX comment color in spans"
    );
}

#[test]
fn markdown_source_is_colored_and_sets_code_and_math_in_monospace() {
    let source = "# Head\n\nprose `code` $x^2$\n\n$$\n\\frac{a}{b}\n$$\n\nend";
    let mut rt = runtime(source);
    rt.update(|s: &mut State, tx| s.show_view(View::Source, tx));
    for _ in 0..60 {
        rt.frame(DT);
    }
    let theme = &crate::prefs::Prefs::default().scheme(true).colors;
    let shown = Preview::source(&rt.state, 0, Window::everything(), theme);
    let ink = |text: &str| {
        let at = source.find(text).unwrap();
        let on = |s: &&rune::Span| s.start as usize <= at && at < s.end as usize;
        shown
            .styles
            .iter()
            .filter(on)
            .filter_map(|s| s.color)
            .last()
    };
    let mono = |text: &str| {
        let at = source.find(text).unwrap();
        let covers = |s: &rune::Span| s.start as usize <= at && at < s.end as usize;
        shown.styles.iter().any(|s| s.mono && covers(s))
    };
    for text in ["`code`", "$x^2$", "$$", "\\frac"] {
        assert!(mono(text), "{text}");
    }
    assert!(!mono("prose") && !mono("Head") && !mono("end"));
    let color = |c| Some(crate::color(c));
    assert_eq!(ink("Head"), color(theme.syntax_heading));
    assert_eq!(ink("# Head"), color(theme.syntax_meta));
    assert_eq!(ink("$$"), color(theme.syntax_meta));
    assert_eq!(ink("code`"), color(theme.syntax_code));
    let command = ink("\\frac");
    assert!(command.is_some() && command != color(theme.code_ink));
    assert!(shown.concealed.is_empty(), "source hides nothing");
}

/// Where each of `words` is drawn.
fn places(rt: &Runtime<State>, source: &str, words: &[&str]) -> Vec<[f32; 4]> {
    words
        .iter()
        .map(|word| {
            let at = source.find(word).unwrap();
            rt.text_line("note-editor", at).unwrap().rect
        })
        .collect()
}

#[test]
fn moving_the_caret_or_selecting_moves_no_text() {
    let source = "Intro\n\n> Quoted words\n> and more\n\nMiddle\n\n- item\n\n```rust\nlet a = 1;\n```\n\nAfter\n\n---\n\nEnd";
    let words = [
        "Intro", "Quoted", "and", "Middle", "item", "let", "After", "End",
    ];
    let mut rt = runtime(source);
    let before = places(&rt, source, &words);
    for at in 0..=source.len() {
        rt.state.notes[0].edit.set_caret(at);
        rt.frame(DT);
        rt.frame(DT);
        assert_eq!(places(&rt, source, &words), before, "caret at {at}");
    }
    rt.state.notes[0].edit.set_selection(2, source.len() - 1);
    rt.frame(DT);
    assert_eq!(places(&rt, source, &words), before, "selected");
}

#[test]
fn arrows_and_clicks_reach_blank_lines() {
    let source = "One\n\nTwo";
    let mut rt = runtime(source);
    rt.state.notes[0].edit.set_caret(0);
    rt.frame(DT);
    let key = |rt: &mut Runtime<State>, key| {
        rt.key(KeyEvent::from(key));
        rt.frame(DT);
        rt.state.notes[0].edit.focus
    };
    assert_eq!(key(&mut rt, Key::Down), 4);
    assert_eq!(key(&mut rt, Key::Down), 5);
    assert_eq!(key(&mut rt, Key::Left), 4);
    assert_eq!(key(&mut rt, Key::Left), 3);
    let line = rt.text_line("note-editor", 4).unwrap().rect;
    let (x, y) = (line[0] + 4.0, line[1] + line[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert_eq!(rt.state.notes[0].edit.focus, 4);
}

#[test]
fn a_quote_is_edited_without_meeting_its_marks() {
    let source = "One\n> Two\n> Three";
    let two = source.find("Two").unwrap();
    let mut rt = runtime(source);
    let key = |rt: &mut Runtime<State>, key| {
        rt.key(KeyEvent::from(key));
        rt.frame(DT);
        rt.state.notes[0].edit.focus
    };
    rt.state.notes[0].edit.set_caret(3);
    rt.frame(DT);
    assert_eq!(key(&mut rt, Key::Right), two);
    assert_eq!(key(&mut rt, Key::Left), 3);
    key(&mut rt, Key::Right);
    let line = rt.text_line("note-editor", two).unwrap().rect;
    let (x, y) = (line[0] + 1.0, line[1] + line[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert_eq!(rt.state.notes[0].edit.focus, two);
    rt.ime(rune::Ime::Commit("x".into()));
    rt.frame(DT);
    assert_eq!(text(&rt), "One\n> xTwo\n> Three");
    key(&mut rt, Key::Backspace);
    assert_eq!(text(&rt), source);
    key(&mut rt, Key::Backspace);
    assert_eq!(text(&rt), "One\nTwo\n> Three");
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), source);
}

#[test]
fn a_wrapped_task_lines_up_with_its_first_line() {
    let source = format!("- [ ] {}\n\nend", "wrap ".repeat(60));
    let rt = runtime(&source);
    let second = rt.text_line("note-editor", 6).unwrap().next.unwrap();
    // Where the hit test first moves past each line's first letter.
    let first_x = point_in(&rt, 7, 7).0;
    let wrapped_x = point_in(&rt, second + 1, second + 1).0;
    assert!(
        (first_x - wrapped_x).abs() <= 1.0,
        "first line at {first_x}, wrapped line at {wrapped_x}"
    );
}

/// Press ⌘L with the selection at `anchor..focus` of a note holding `source`.
fn cycled(source: &str, anchor: usize, focus: usize, times: usize) -> String {
    let mut rt = runtime(source);
    rt.state.notes[0].edit.set_selection(anchor, focus);
    rt.frame(DT);
    for _ in 0..times {
        command(&mut rt, 'l', Mods::NONE);
    }
    text(&rt).to_owned()
}

#[test]
fn command_l_cycles_a_line_through_open_done_and_plain() {
    assert_eq!(cycled("milk", 4, 4, 1), "- [ ] milk");
    assert_eq!(cycled("milk", 4, 4, 2), "- [x] milk");
    assert_eq!(cycled("milk", 4, 4, 3), "milk");
    assert_eq!(cycled("", 0, 0, 1), "- [ ] ");
    assert_eq!(cycled("  * milk", 8, 8, 1), "  * [ ] milk");
    assert_eq!(cycled("2. milk", 7, 7, 1), "2. [ ] milk");
    assert_eq!(cycled("2. milk", 7, 7, 3), "2. milk");
    assert_eq!(cycled("> - [ ] milk", 12, 12, 1), "> - [x] milk");
}

#[test]
fn command_l_moves_a_selection_together_and_undoes_in_one_step() {
    let source = "one\n\n- [x] two";
    let all = source.len();
    assert_eq!(cycled(source, 0, all, 1), "- [ ] one\n\n- [x] two");
    assert_eq!(cycled(source, 0, all, 2), "- [x] one\n\n- [x] two");
    assert_eq!(cycled(source, 0, all, 3), "one\n\ntwo");

    let mut rt = runtime("milk");
    command(&mut rt, 'l', Mods::NONE);
    assert_eq!(rt.state.notes[0].edit.focus, "- [ ] milk".len());
    command(&mut rt, 'z', Mods::NONE);
    assert_eq!(text(&rt), "milk");
}
