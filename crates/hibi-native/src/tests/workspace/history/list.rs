//! The timeline list: day rows, the rail, tooltips, keys, and reading what it lists.

use super::compare::{Repo, show, show_arrival, week};
use super::*;
use rune::ElementInfo;
use std::time::Duration;

/// Waits for everything the panel reads. A commit inside a closed or scrolled-away row has
/// no element to wait for.
fn loaded(rt: &mut Runtime<State>) {
    wait_for(rt, "history", |rt| !rt.state.history.loading());
    settle(rt);
}

fn open_loaded(rt: &mut Runtime<State>) {
    rt.update(crate::history::show);
    loaded(rt);
}

/// The keys of every row, Now and the days included, top to bottom.
fn rows(rt: &Runtime<State>) -> Vec<String> {
    let mut found: Vec<(f32, String)> = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "option")
        .filter_map(|e| Some((e.target[1], e.key?)))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, key)| key).collect()
}

fn selected(rt: &Runtime<State>) -> Vec<String> {
    let tree = rt.accessibility_tree();
    let labels: Vec<&str> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.is_selected() == Some(true))
        .filter_map(|(_, node)| node.label())
        .collect();
    rows(rt)
        .into_iter()
        .filter(|key| labels.contains(&element(rt, key).label.unwrap().as_str()))
        .collect()
}

fn day(rt: &Runtime<State>) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("history-day-"))
        })
        .expect("a day row")
}

fn chevron(rt: &Runtime<State>) -> String {
    day(rt)
        .key
        .unwrap()
        .replacen("history-day-", "history-chevron-", 1)
}

/// Opens or closes the day by its chevron.
fn toggle(rt: &mut Runtime<State>) {
    let key = chevron(rt);
    click(rt, &key);
}

fn help(rt: &Runtime<State>, key: &str) -> String {
    element(rt, key).help.unwrap()
}

#[test]
fn days_start_closed_and_open_and_close_by_chevron_and_arrows() {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    let key = day(&rt).key.unwrap();
    let closed = [
        "history-now",
        "history-git-0",
        key.as_str(),
        "history-git-4",
    ];
    assert_eq!(rows(&rt), closed);
    assert_eq!(day(&rt).expanded, Some(false));
    assert_eq!(element(&rt, "history-git-0").expanded, None);
    assert_eq!(help(&rt, &chevron(&rt)), "Expand day");
    for row in rows(&rt) {
        assert_eq!(element(&rt, &row).rect[3], 30.0, "{row}");
    }

    // The chevron opens the day without choosing anything else.
    toggle(&mut rt);
    assert_eq!(day(&rt).expanded, Some(true));
    assert_eq!(help(&rt, &chevron(&rt)), "Collapse day");
    assert_eq!(
        entries(&rt),
        [
            "history-git-0",
            "history-git-1",
            "history-git-2",
            "history-git-3",
            "history-git-4"
        ]
    );
    assert_eq!(selected(&rt), ["history-git-0"]);
    assert_eq!(label(&rt, "history-git-1"), "11:00 AM");
    let text_left = |key: &str| {
        let row = element(&rt, key);
        rt.elements()
            .into_iter()
            .find(|e| e.path.starts_with(&row.path) && e.text.is_some())
            .unwrap()
            .rect[0]
    };
    assert_eq!(text_left("history-git-1") - text_left(&key), 14.0);
    assert_eq!(text_left("history-git-0"), text_left(&key));
    toggle(&mut rt);
    assert_eq!(rows(&rt), closed);
    assert_eq!(selected(&rt), ["history-git-0"]);

    // Arrows do the same on the selected row, the filter being empty.
    click(&mut rt, &key);
    press(&mut rt, Key::Right);
    assert_eq!(day(&rt).expanded, Some(true));
    press(&mut rt, Key::Right);
    assert_eq!(selected(&rt), std::slice::from_ref(&key));
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Down);
    assert_eq!(selected(&rt), ["history-git-2"]);
    // Left goes from a child to its day, then closes it.
    press(&mut rt, Key::Left);
    assert_eq!(selected(&rt), std::slice::from_ref(&key));
    assert_eq!(day(&rt).expanded, Some(true));
    press(&mut rt, Key::Left);
    assert_eq!(rows(&rt), closed);
    press(&mut rt, Key::Left);
    assert_eq!(selected(&rt), std::slice::from_ref(&key));
}

#[test]
fn arrows_move_the_caret_in_typed_filter_text() {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    click(&mut rt, "history-query");
    type_text(&mut rt, "am");
    press(&mut rt, Key::Left);
    type_text(&mut rt, "x");
    press(&mut rt, Key::Right);
    type_text(&mut rt, "y");
    let field = element(&rt, "history-query");
    assert_eq!(field.text.as_deref(), Some("axmy"));
}

#[test]
fn closing_a_day_moves_a_selection_inside_it_to_the_day() {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    toggle(&mut rt);
    click(&mut rt, "history-git-2");
    mode(&mut rt, '1');
    assert_eq!(
        preview_text(&rt).contains("count three"),
        true,
        "{}",
        preview_text(&rt)
    );
    toggle(&mut rt);
    let key = day(&rt).key.unwrap();
    assert_eq!(selected(&rt), [key]);
    // The preview and Restore are now the day's.
    assert!(preview_text(&rt).contains("count four"));
    click(&mut rt, "history-restore");
    assert_eq!(text(&rt), "count four\n");
}

/// The rail runs from the top of `first` to the bottom of `last`, at the list's left edge.
#[track_caller]
fn assert_rail(rt: &Runtime<State>, first: &str, last: &str) {
    let rail = element(rt, "history-rail").target;
    let (top, bottom) = (element(rt, first).target, element(rt, last).target);
    assert_eq!(rail[0], element(rt, "history-entries").target[0]);
    assert_eq!(rail[2], 3.0);
    assert_eq!(rail[1], top[1], "top");
    assert_eq!(rail[1] + rail[3], bottom[1] + bottom[3], "bottom");
    assert!(
        rail[0] + rail[2] <= top[0],
        "beside the rows, not over them"
    );
}

#[test]
fn the_rail_runs_beside_the_rows_whose_edits_the_diff_holds() {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    // This edit of the named commit is its own row.
    assert_rail(&rt, "history-git-0", "history-git-0");
    mode(&mut rt, '2');
    // Since then it is the unsaved edit, on Now.
    assert_rail(&rt, "history-now", "history-now");
    let key = day(&rt).key.unwrap();
    click(&mut rt, &key);
    assert_rail(&rt, "history-now", "history-git-0");
    mode(&mut rt, '1');
    assert_rail(&rt, &key, &key);
    toggle(&mut rt);
    assert_rail(&rt, &key, "history-git-3");
    click(&mut rt, "history-git-2");
    assert_rail(&rt, "history-git-2", "history-git-2");
    mode(&mut rt, '2');
    assert_rail(&rt, "history-now", "history-git-1");
    // Formatted or as source, the same edits are compared.
    for digit in ['3', '4'] {
        mode(&mut rt, digit);
        assert_rail(&rt, "history-now", "history-git-1");
    }
    mode(&mut rt, '1');
    click(&mut rt, "history-query");
    type_text(&mut rt, "count");
    assert!(rt.find("history-rail").is_none());
}

#[test]
fn tooltips_and_labels_say_what_the_rows_leave_out() {
    let repo = week();
    let root = repo.0.0.join("workspace");
    let mut rt = repo.open();
    show(&mut rt);
    let hash = |at: &str| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["rev-parse", "--short", at])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let named = help(&rt, "history-git-0");
    assert_eq!(
        named,
        format!(
            "Mon, Mar 3, 2025, 10:00 AM\n{} · Test Author\nCount to five\n⇧-click to compare with the selected row",
            hash("HEAD")
        )
    );
    // An unnamed row shows neither hash nor author; its message is still there to read.
    let single = help(&rt, "history-git-4");
    assert!(single.contains("Sat, Mar 1, 2025, 10:00 AM"), "{single}");
    assert!(single.contains(&hash("HEAD~4")), "{single}");
    assert!(single.contains("vault backup: 2025-03-01 10:00:00\n⇧-click"));
    assert!(!label(&rt, "history-git-4").contains("Test Author"));
    let spoken = element(&rt, "history-git-4").label.unwrap();
    assert!(
        spoken.contains("Test Author") && spoken.contains("vault backup"),
        "{spoken}"
    );
    assert_eq!(element(&rt, "history-git-4").role, "option");
    assert_eq!(selected(&rt), ["history-git-0"]);
    let key = day(&rt).key.unwrap();
    assert_eq!(
        help(&rt, &key),
        "Sun, Mar 2, 2025\n3 edits · 9:00 AM – 11:00 AM\n⇧-click to compare with the selected row"
    );
}

#[test]
fn an_old_path_is_in_the_tooltip_and_the_filter_finds_it() {
    let repo = Repo::new();
    let root = repo.0.0.join("workspace");
    let body = "a line that stays\n".repeat(10);
    repo.backup("2025-03-01T10:00:00", &body);
    run_git(&root, &["mv", "Alpha.md", "Beta.md"]);
    std::fs::write(root.join("Beta.md"), format!("{body}and one more\n")).unwrap();
    run_git(&root, &["commit", "-q", "-am", "rename"]);
    let mut rt = open(&repo.0, false);
    click(&mut rt, "Beta.md");
    show(&mut rt);
    open_days(&mut rt);
    let oldest = entries(&rt).pop().unwrap();
    assert!(help(&rt, &oldest).contains("Alpha.md"));
    click(&mut rt, "history-query");
    type_text(&mut rt, "Alpha.md");
    assert_eq!(entries(&rt), [oldest]);
}

#[test]
fn a_note_with_only_local_versions_lists_them_by_day() {
    let dir = fixture();
    let mut rt = notes(&dir);
    for line in ["one ", "two ", "three "] {
        pause(&mut rt, 200);
        type_text(&mut rt, line);
        command(&mut rt, 's');
    }
    history(&mut rt);
    assert_eq!(rows(&rt).len(), 2, "Now and one day: {:?}", rows(&rt));
    let key = day(&rt).key.unwrap();
    assert_eq!(selected(&rt), std::slice::from_ref(&key));
    assert!(label(&rt, &key).starts_with("Today"));
    toggle(&mut rt);
    let tips: Vec<String> = entries(&rt).iter().map(|k| help(&rt, k)).collect();
    assert!(
        tips.iter().any(|tip| tip.contains("Saved version")),
        "{tips:#?}"
    );
}

#[test]
fn lowercase_interface_covers_the_rows_but_not_what_was_written() {
    let repo = week();
    let mut rt = repo.open();
    rt.state.ui.prefs.lowercase_ui = true;
    show(&mut rt);
    assert_eq!(label(&rt, "history-now"), "now");
    assert!(label(&rt, "history-git-0").starts_with("Count to five"));
    let key = day(&rt).key.unwrap();
    assert_eq!(label(&rt, &key), "sun, mar 2, 20253 edits");
    assert_eq!(help(&rt, &chevron(&rt)), "expand day");
    assert!(help(&rt, "history-git-0").contains("Test Author\nCount to five"));
}

#[test]
fn saved_versions_are_read_off_the_ui_thread() {
    let dir = fixture();
    let mut rt = notes(&dir);
    type_text(&mut rt, FIRST);
    command(&mut rt, 's');
    pause(&mut rt, 200);
    type_text(&mut rt, SECOND);
    command(&mut rt, 's');
    // A version that can't be read says so once it has been tried.
    let folder = history_dir(&dir);
    std::fs::write(folder.join("1-manual.txt"), [0xff, 0xfe]).unwrap();

    rt.state.history.local_wait = Some(Duration::ZERO);
    rt.update(crate::history::show);
    // Nothing was waited for.
    assert!(rt.state.history.loading());
    assert!(
        crate::history::items(&rt.state)
            .iter()
            .all(|item| !matches!(
                item.key,
                crate::history_timeline::Key::Moment(crate::history::Target::Version(_))
            ))
    );
    loaded(&mut rt);
    open_days(&mut rt);
    let refused = entries(&rt).into_iter().find(|key| {
        click(&mut rt, key);
        preview_text(&rt).starts_with("Couldn’t open this version.")
    });
    assert!(refused.is_some(), "{:?}", entries(&rt));
    assert!(element(&rt, "history-restore").disabled);
}

#[test]
fn local_versions_are_listed_before_git_answers() {
    let dir = fixture();
    let root = dir.0.join("workspace");
    run_git(&root, &["init", "-q"]);
    run_git(&root, &["add", "Alpha.md"]);
    run_git(&root, &["commit", "-q", "-m", "first"]);
    let mut rt = notes(&dir);
    type_text(&mut rt, FIRST);
    command(&mut rt, 's');
    rt.update(crate::history::show);
    rt.frame(0.0);
    assert!(rt.find("history-git-0").is_none());
    assert!(rows(&rt).len() > 1, "{:?}", rows(&rt));
    show_arrival(&mut rt);
}

/// Whether the whole of the row `key` can be seen.
fn in_view(rt: &Runtime<State>, key: &str) -> bool {
    rt.elements()
        .into_iter()
        .any(|e| e.key.as_deref() == Some(key) && e.visible[3] >= 29.5)
}

#[test]
fn the_selected_row_stays_in_view_as_days_open() {
    let repo = Repo::new();
    for day in 1..=20 {
        repo.backup(&format!("2025-03-{day:02}T10:00:00"), format!("{day}\n"));
    }
    // Then a day of three, and above it one too long to fit the list.
    for (day, edits) in [(21, 3), (22, 14)] {
        for hour in 0..edits {
            let date = format!("2025-03-{day}T{:02}:00:00", hour + 8);
            repo.backup(&date, format!("{day} {hour}\n"));
        }
    }
    let mut rt = repo.open();
    rt.set_viewport((1100.0, 500.0), 2.0);
    open_loaded(&mut rt);
    press(&mut rt, Key::End);
    let oldest = entries(&rt).pop().unwrap();
    assert!(in_view(&rt, &oldest));
    // A filter and its removal leave the chosen row in view.
    click(&mut rt, "history-query");
    type_text(&mut rt, "3/1/2025");
    settle(&mut rt);
    assert_eq!(selected(&rt), std::slice::from_ref(&oldest));
    for _ in "3/1/2025".chars() {
        press(&mut rt, Key::Backspace);
    }
    assert!(in_view(&rt, &oldest), "after filtering");
    press(&mut rt, Key::Home);
    assert!(in_view(&rt, "history-now"));

    let list = element(&rt, "history-entries").target;
    let fits = ((list[3] - 4.0) / 30.0) as usize;
    assert!((8..14).contains(&fits), "{fits}");
    // A row near the foot of the list, below both days.
    for _ in 2..fits {
        press(&mut rt, Key::Down);
    }
    let picked = selected(&rt).remove(0);
    assert!(in_view(&rt, &picked));
    let days: Vec<String> = rows(&rt)
        .into_iter()
        .filter(|key| key.starts_with("history-day-"))
        .collect();
    let chevron = |day: &str| day.replacen("history-day-", "history-chevron-", 1);

    // Three rows open above the selection: the list follows it, the day still in sight.
    click(&mut rt, &chevron(&days[1]));
    assert_eq!(element(&rt, &days[1]).expanded, Some(true));
    assert_eq!(selected(&rt), std::slice::from_ref(&picked));
    assert!(in_view(&rt, &picked), "followed");
    assert!(in_view(&rt, &days[1]));
    click(&mut rt, &chevron(&days[1]));
    assert!(in_view(&rt, &picked));

    // More rows than fit can't have both, so the day just opened stays where it is.
    press(&mut rt, Key::Home);
    press(&mut rt, Key::Down);
    for _ in 2..fits {
        press(&mut rt, Key::Down);
    }
    let before = element(&rt, &days[0]).rect;
    click(&mut rt, &chevron(&days[0]));
    assert_eq!(element(&rt, &days[0]).expanded, Some(true));
    assert_eq!(element(&rt, &days[0]).rect, before);

    // Opening the selected day from the keyboard keeps its row in view.
    press(&mut rt, Key::Home);
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Left);
    press(&mut rt, Key::Right);
    assert_eq!(selected(&rt), std::slice::from_ref(&days[0]));
    assert!(in_view(&rt, &days[0]));
}

#[test]
fn a_picked_row_stays_in_view_when_git_lists_above_it() {
    let repo = Repo::new();
    for day in 1..=30 {
        repo.backup(&format!("2030-03-{day:02}T10:00:00"), format!("{day}\n"));
    }
    let mut rt = open(&repo.0, false);
    rt.state.use_history(repo.0.support().join("history"));
    click(&mut rt, "Alpha.md");
    command(&mut rt, 'a');
    type_text(&mut rt, "local only\n");
    command(&mut rt, 's');
    rt.set_viewport((1100.0, 500.0), 2.0);
    rt.update(crate::history::show);
    rt.frame(0.0);
    assert!(rt.find("history-git-0").is_none());
    rt.key(KeyEvent {
        key: Key::End,
        mods: Mods::default(),
    });
    loaded(&mut rt);
    let now = selected(&rt);
    assert_eq!(now.len(), 1);
    assert!(in_view(&rt, &now[0]), "{now:?}");
}

#[test]
fn a_long_list_builds_only_the_rows_it_shows() {
    let repo = Repo::new();
    let mut stream = String::new();
    // 200 commits over 10 days, fed to Git in one go.
    for n in 0..200 {
        let time = 1_735_732_800 + i64::from(n / 20) * 86_400 + i64::from(n % 20) * 600;
        let body = format!("line {n}\n");
        let message = "vault backup: 2025-01-01 12:00:00";
        stream.push_str(&format!(
            "commit refs/heads/main\ncommitter A <a@b.c> {time} +0000\ndata {}\n{message}\n\
             M 644 inline Alpha.md\ndata {}\n{body}\n",
            message.len(),
            body.len()
        ));
    }
    let root = repo.0.0.join("workspace");
    run_git(&root, &["checkout", "-q", "-b", "main"]);
    let mut import = std::process::Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["fast-import", "--quiet", "--force"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut import.stdin.take().unwrap(), stream.as_bytes()).unwrap();
    assert!(import.wait().unwrap().success());
    repo.write("line now\n");
    // And as many saved versions as are kept, spread among them.
    let folder = crate::undo_history::directory(
        &repo.0.support().join("history"),
        &root.join("Alpha.md").canonicalize().unwrap(),
    );
    std::fs::create_dir_all(&folder).unwrap();
    for n in 0..100_u64 {
        let time = (1_735_732_800 + n / 10 * 86_400 + n % 10 * 1100 + 300) * 1000;
        let name = folder.join(format!("{time}-manual.txt"));
        std::fs::write(name, format!("saved {n}\n")).unwrap();
    }
    let mut rt = repo.open();
    rt.state.use_history(repo.0.support().join("history"));
    let started = std::time::Instant::now();
    open_loaded(&mut rt);
    println!(
        "opening 200 commits and 100 versions: {:?}",
        started.elapsed()
    );
    assert_eq!(element(&rt, "history-count").text.as_deref(), Some("300"));
    // Ten days of thirty edits, each opened from the keyboard.
    for _ in 0..10 {
        press(&mut rt, Key::Right);
        for _ in 0..31 {
            press(&mut rt, Key::Down);
        }
    }
    press(&mut rt, Key::Home);
    let built = rows(&rt).len();
    assert!(built > 10 && built < 130, "{built}");
    press(&mut rt, Key::End);
    assert!(entries(&rt).contains(&"history-git-199".to_owned()));
    let started = std::time::Instant::now();
    for _ in 0..40 {
        press(&mut rt, Key::Up);
    }
    println!(
        "40 selections in a list of 300 edits: {:?}",
        started.elapsed()
    );
}
