//! The workspace indexes behind backlinks, tags, quick open and tabs: that they follow the
//! files, and how long they take with thousands. The probe is ignored; run it with
//! `HIBI_PROBE_FILES=20000 cargo test --release -p hibi-native scale_probe -- --ignored --nocapture`.

use super::*;
use std::time::Instant;

fn listed(rt: &Runtime<State>, prefix: &str) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter_map(|e| e.key)
        .filter_map(|key| key.strip_prefix(prefix).map(str::to_owned))
        .collect()
}

fn backlinks(rt: &mut Runtime<State>, expected: &[&str]) {
    for _ in 0..100 {
        if listed(rt, "backlink-") == expected {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
        rt.frame(DT);
    }
    assert_eq!(listed(rt, "backlink-"), expected);
}

#[test]
fn backlinks_follow_files_that_come_go_move_and_make_names_ambiguous() {
    let dir = Dir::new();
    dir.file("workspace/Target.md", "# Target\n");
    dir.file("workspace/Caf\u{e9}.md", "[[Target]]\n");
    // A decomposed file name, linked to by a composed one.
    dir.file("workspace/Nai\u{308}ve.md", "# Accents\n");
    dir.file("workspace/From.md", "[[Na\u{ef}ve]] [[Target]]\n");
    dir.file("workspace/deep/er/Inner.md", "[up](../../Target.md)\n");
    let mut rt = open(&dir, false);
    rt.click("Target.md");
    command(&mut rt, ';');
    backlinks(&mut rt, &["Caf\u{e9}.md", "From.md", "deep/er/Inner.md"]);

    // Other notes of the name, even one beside a source, leave the link with the one at the
    // root, which its exact path names.
    dir.file("workspace/deep/Target.md", "# Other target\n");
    dir.file("workspace/deep/er/Target.md", "# Nearer\n");
    dir.file("workspace/deep/er/Near.md", "[[Target]]\n");
    dir.file("workspace/New.md", "[[Target]]\n");
    backlinks(
        &mut rt,
        &[
            "Caf\u{e9}.md",
            "From.md",
            "New.md",
            "deep/er/Inner.md",
            "deep/er/Near.md",
        ],
    );

    // A renamed folder takes its sources with it.
    let ws = dir.0.join("workspace");
    std::fs::rename(ws.join("deep"), ws.join("moved")).unwrap();
    backlinks(
        &mut rt,
        &[
            "Caf\u{e9}.md",
            "From.md",
            "New.md",
            "moved/er/Inner.md",
            "moved/er/Near.md",
        ],
    );

    // A change of the same length is still a change.
    dir.file("workspace/New.md", "[[Tarrot]]\n");
    backlinks(
        &mut rt,
        &[
            "Caf\u{e9}.md",
            "From.md",
            "moved/er/Inner.md",
            "moved/er/Near.md",
        ],
    );

    // Hidden, the view stops reading. Shown again, it has what changed meanwhile.
    command(&mut rt, ';');
    std::fs::remove_file(ws.join("From.md")).unwrap();
    dir.file("workspace/Later.md", "[[Target]]\n");
    command(&mut rt, ';');
    if rt.find("backlink-Caf\u{e9}.md").is_none() {
        command(&mut rt, ';');
    }
    backlinks(
        &mut rt,
        &[
            "Caf\u{e9}.md",
            "Later.md",
            "moved/er/Inner.md",
            "moved/er/Near.md",
        ],
    );

    // Making the only target of the name ambiguous takes the link away.
    dir.file("workspace/a/Twin.md", "one\n");
    dir.file("workspace/Uses.md", "[[Twin]] [[Na\u{ef}ve]]\n");
    rt.state.open_behind("a/Twin.md");
    rt.state.active = rt.state.tabs.last().copied();
    backlinks(&mut rt, &["Uses.md"]);
    dir.file("workspace/b/Twin.md", "two\n");
    backlinks(&mut rt, &[]);
    std::fs::remove_file(ws.join("b/Twin.md")).unwrap();
    backlinks(&mut rt, &["Uses.md"]);

    // Unsaved text counts, not what the file holds.
    rt.state.open_behind("Uses.md");
    let uses = rt.state.tabs.last().copied();
    let twin = rt.state.active;
    rt.state.active = uses;
    rt.frame(DT);
    rt.click(EDITOR);
    command(&mut rt, 'a');
    type_text(&mut rt, "nothing");
    rt.state.active = twin;
    backlinks(&mut rt, &[]);
}

/// Types a tag filter into the search field.
fn filter(rt: &mut Runtime<State>, query: &str) {
    rt.click("workspace-search-query");
    command(rt, 'a');
    type_text(rt, query);
}

#[test]
fn a_tag_filter_needs_no_new_search_and_follows_changed_and_replaced_files() {
    let dir = Dir::new();
    dir.file("workspace/One.md", "#alpha\n\n#beta and #beta\n#beta\n");
    dir.file("workspace/Two.md", "---\ntags: [beta]\n---\n#gamma\n");
    dir.file("workspace/plain.txt", "#beta\n");
    dir.file("outside.md", "#secret #beta\n");
    let mut rt = open(&dir, false);
    rt.click("view-search");
    rt.frame(DT);
    rt.click("view-tags");
    wait_for(&mut rt, "tags", |rt| {
        listed(rt, "workspace-tag:") == ["alpha", "beta", "gamma"]
    });

    // The filter answers within the frame it is typed in.
    filter(&mut rt, "#beta");
    assert_eq!(listed(&rt, "workspace-tag:"), ["beta"]);
    assert_eq!(listed(&rt, "workspace-search-file:"), ["One.md", "Two.md"]);
    assert_eq!(
        listed(&rt, "workspace-hit:"),
        ["One.md:3", "One.md:4", "Two.md:2"]
    );
    filter(&mut rt, "nothing");
    assert!(listed(&rt, "workspace-search-file:").is_empty());
    filter(&mut rt, "#gamma");
    assert_eq!(listed(&rt, "workspace-hit:"), ["Two.md:4"]);

    // The same length, so only the file's times say it changed.
    dir.file("workspace/Two.md", "---\ntags: [beta]\n---\n#delta\n");
    wait_for(&mut rt, "the changed tag", |rt| {
        listed(rt, "workspace-hit:").is_empty()
    });
    filter(&mut rt, "#delta");
    assert_eq!(listed(&rt, "workspace-hit:"), ["Two.md:4"]);

    // A note replaced by a link out of the workspace is not read, whatever was kept of it.
    let two = dir.0.join("workspace/Two.md");
    std::fs::remove_file(&two).unwrap();
    std::os::unix::fs::symlink(dir.0.join("outside.md"), &two).unwrap();
    filter(&mut rt, "#beta");
    wait_for(&mut rt, "the link gone", |rt| {
        listed(rt, "workspace-search-file:") == ["One.md"]
    });
    filter(&mut rt, "secret");
    assert!(listed(&rt, "workspace-tag:").is_empty());
}

#[test]
fn many_tabs_are_trimmed_by_last_use_and_quick_open_knows_them() {
    let dir = Dir::new();
    for i in 0..60 {
        dir.file(&format!("workspace/n{i:02}.md"), "text\n");
    }
    dir.file("workspace/other/n07.md", "another\n");
    let mut rt = open(&dir, false);
    rt.state.ui.prefs.editor.tab_limit = 0;
    for i in 0..60 {
        rt.state.open_behind(&format!("n{i:02}.md"));
    }
    let tabs = rt.state.tabs.clone();
    assert_eq!(tabs.len(), 60);
    for &tab in tabs.iter().rev() {
        rt.state.touch_tab(tab);
    }
    rt.state.active = Some(tabs[59]);

    let items = crate::palette::quick_open_items(&rt.state);
    let item = |path: &str| items.iter().find(|item| item.path == path).unwrap();
    assert_eq!(
        (item("n00.md").open, item("n00.md").recent),
        (true, Some(0))
    );
    assert_eq!(item("n58.md").recent, Some(58));
    // The tab on screen isn't somewhere to go.
    assert_eq!((item("n59.md").open, item("n59.md").recent), (true, None));
    assert_eq!(item("other/n07.md").open, false);

    // A name two files share is written with its folder, a name of one bare.
    assert_eq!(
        rt.state.wikilinks(&tabs[7..9]).unwrap(),
        "- [[n07]]\n- [[n08]]\n"
    );

    rt.state.ui.prefs.editor.tab_limit = 3;
    rt.state.trim_tabs();
    assert_eq!(rt.state.tabs, [tabs[0], tabs[1], tabs[59]]);
}

fn status(rt: &Runtime<State>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("workspace-search-status"))
        .and_then(|e| e.text)
}

/// Frames until `done`, and what they cost the UI thread: wall time, work and the worst frame.
fn until(rt: &mut Runtime<State>, what: &str, done: impl Fn(&Runtime<State>) -> bool) {
    let start = Instant::now();
    let (mut work, mut worst, mut frames) = (Duration::ZERO, Duration::ZERO, 0);
    let mut at = 1.0;
    loop {
        let frame = Instant::now();
        at += DT;
        rt.frame(at);
        let cost = frame.elapsed();
        work += cost;
        worst = worst.max(cost);
        frames += 1;
        if done(rt) {
            break;
        }
        if frames % 500 == 0 {
            println!(
                "  {what}: {frames} frames, {:?}, worst {worst:?}",
                start.elapsed()
            );
        }
        assert!(
            start.elapsed().as_secs() < 120,
            "timed out: {what}: {:?}",
            rt.elements()
                .into_iter()
                .filter_map(|e| e.key.filter(|k| k.contains("backlink")).or(e.text))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    println!(
        "{what}: wall {:?}, UI work {work:?}, worst frame {worst:?}, {frames} frames",
        start.elapsed()
    );
}

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    println!("{what}: {:?}", start.elapsed());
    out
}

#[test]
#[ignore]
fn scale_probe() {
    let count: usize = std::env::var("HIBI_PROBE_FILES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(10_000);
    let dir = Dir::new();
    let body = "Some ordinary words about the garden and the weather.\n".repeat(16);
    for i in 0..count {
        dir.file(
            &format!("workspace/folder{:03}/Note {i}.md", i % 200),
            &format!(
                "# Note {i}\n\n[[Note {}]] [next](../folder{:03}/Note%20{}.md) #tag{} #common\n\n{body}",
                (i + 1) % count,
                (i + 2) % 200,
                i + 2,
                i % 300
            ),
        );
    }
    dir.file("workspace/Target.md", "# Target\n");
    dir.file("workspace/zz-last.md", "[[Target]] #zzlast\n");

    let mut state = State::load(None).unwrap();
    state.ui.prefs.autosave.enabled = false;
    state.ui.prefs.editor.tab_limit = 0;
    timed("open workspace", || {
        state.open_workspace(&dir.0.join("workspace")).unwrap()
    });
    timed("open 500 tabs", || {
        for i in 0..500 {
            state.open_behind(&format!("folder{:03}/Note {i}.md", i % 200));
        }
    });
    let tabs = state.tabs.clone();
    for &tab in &tabs {
        state.touch_tab(tab);
    }
    state.active = Some(tabs[0]);
    timed("quick_open_items, 500 tabs", || {
        crate::palette::quick_open_items(&state).len()
    });
    timed("copy wikilinks of 500 tabs", || state.wikilinks(&tabs));
    timed("links of one entry", || state.entry_links("zz-last.md"));
    state.ui.prefs.editor.tab_limit = 10;
    timed("trim 500 tabs to 10", || state.trim_tabs());
    assert_eq!(state.tabs.len(), 10);
    timed("open Target", || {
        state.open_behind("Target.md");
        let at = state.tabs.len() - 1;
        state.active = Some(state.tabs[at]);
    });

    let mut rt = runtime(state);
    timed("show quick open", || {
        crate::palette::show(&mut rt.state, crate::palette::Mode::QuickOpen)
    });
    timed("quick open, a date query", || {
        crate::palette::set_query(&mut rt.state, "tomorrow")
    });
    rt.click("palette-close");
    println!("active {:?}", rt.state.active_relative());
    let start = Instant::now();
    command(&mut rt, ';');
    println!("show backlinks click: {:?}", start.elapsed());
    until(&mut rt, "index backlinks", |rt| {
        rt.find("backlink-zz-last.md").is_some()
    });
    dir.file("workspace/aaa-new.md", "[[Target]]\n");
    until(&mut rt, "backlinks after a file is added", |rt| {
        rt.find("backlink-aaa-new.md").is_some() && rt.find("backlink-zz-last.md").is_some()
    });
    rt.click("view-search");
    rt.frame(DT);
    rt.click("view-tags");
    until(&mut rt, "tag inventory", |rt| {
        status(rt).is_some_and(|s| !s.starts_with("Searching"))
    });
    rt.click("workspace-search-query");
    for key in ["z", "z"] {
        let start = Instant::now();
        rt.ime(Ime::Commit(key.into()));
        rt.frame(DT);
        println!("tag keystroke frame: {:?}", start.elapsed());
        until(&mut rt, "tag filter settles", |rt| {
            status(rt).is_some_and(|s| !s.starts_with("Searching"))
        });
    }
    rt.click("view-search");
    rt.click("workspace-search-query");
    for key in ["zzl", "ast"] {
        rt.ime(Ime::Commit(key.into()));
        rt.frame(DT);
        until(&mut rt, "text search", |rt| {
            status(rt).is_some_and(|s| !s.starts_with("Searching"))
        });
        println!("  status: {:?}", status(&rt));
    }
}
