//! The sentences of Settings, driven by mouse and keyboard.

use std::collections::BTreeSet;

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::{Section, scenes};
use crate::{State, app, ui};

fn runtime(state: State) -> Runtime<State> {
    let mut rt = app(state).headless_runtime((1050.0, 2400.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt
}

fn opened(scene: impl FnOnce(&mut State)) -> Runtime<State> {
    let mut state = State::load(None).unwrap();
    scene(&mut state);
    let mut rt = runtime(state);
    rt.settle_all();
    rt.frame(0.1);
    rt
}

/// Every word of `rt` with a capital that the lowercase interface has no reason to keep.
fn capitals(page: &str, rt: &Runtime<State>, found: &mut BTreeSet<String>) {
    for element in rt.elements() {
        let said = [&element.text, &element.label, &element.help];
        // Rune Kit names its own toasts and close buttons. A toast says the file's error as it came.
        if matches!(
            element.key.as_deref(),
            Some("toast-region" | "close" | "description")
        ) {
            continue;
        }
        for line in said.into_iter().flatten() {
            let mut rest = line.clone();
            let schemes = hibi_theme::BUNDLED
                .iter()
                .flat_map(|scheme| {
                    let license = Some(scheme.license.name);
                    [
                        Some(scheme.name),
                        scheme.group,
                        Some(scheme.author),
                        license,
                    ]
                })
                .flatten();
            // The sample's committer, and names of more than one word.
            for name in schemes.chain([
                // The sample folders.
                "Notes",
                "Lab report",
                "Ada Lovelace",
                "Login Items",
                "System Settings",
                // What Rune Kit's shortcut recorder says when it has none, which it can't be told.
                "Record shortcut",
            ]) {
                rest = rest.replace(name, "");
            }
            let stray = rest.split_whitespace().any(|word| {
                // Paths, files, addresses and shortcuts are as they are.
                if word.contains(['/', '@', '⌘', '⇧', '⌥', '⌃', '_']) {
                    return false;
                }
                // A key on its own, and a setting's name as the file has it, are too.
                word.split(|c: char| !c.is_alphanumeric()).any(|part| {
                    part.chars().count() > 1
                        && part.starts_with(char::is_uppercase)
                        && !ui::NAMES.contains(&part)
                })
            });
            if stray {
                found.insert(format!("{page}: {:?} {line:?}", element.key));
            }
        }
    }
}

#[test]
fn the_lowercase_interface_has_no_stray_capital_on_any_settings_page() {
    let mut found = BTreeSet::new();
    let low = |state: &mut State| state.ui.prefs.lowercase_ui = true;
    let sections = [
        ("general", Section::Workspace),
        ("editor", Section::Editor),
        ("appearance", Section::Appearance),
        ("hotkeys", Section::Hotkeys),
        ("dependencies", Section::Dependencies),
        ("about", Section::About),
    ];
    for on in [true, false] {
        for (name, section) in sections {
            let rt = opened(|s| {
                if on {
                    scenes::saving_on(s);
                } else {
                    scenes::saving_off(s);
                }
                s.ui.section = section;
                low(s);
            });
            capitals(name, &rt, &mut found);
        }
    }
    for (name, scene) in [
        ("folder", scenes::folder_on as fn(&mut State)),
        ("folder off", scenes::folder_off),
        ("justfile", scenes::justfile_on),
        ("justfile off", scenes::justfile_off),
        ("config general", scenes::config_general),
        ("config folder", scenes::config_folder),
        ("config list", scenes::config_list),
        ("config broken", scenes::config_broken),
        ("search", scenes::search_word),
    ] {
        let rt = opened(|s| {
            scene(s);
            low(s);
        });
        capitals(name, &rt, &mut found);
    }
    use crate::backups::scenes as backups;
    for (name, scene) in [
        ("remote form", backups::connect_form as fn(&mut State)),
        ("remote gh", backups::connect_gh),
        ("remote no key", backups::connect_no_key),
        ("remote unknown host", backups::connect_unknown_host),
        ("remote no permission", backups::connect_no_permission),
        ("remote not found", backups::connect_not_found),
        ("remote offline", backups::connect_offline),
        ("remote unrelated", backups::connect_unrelated),
        ("remote starter", backups::connect_starter),
        ("remote taken", backups::connect_taken),
        ("remote password", backups::connect_password),
        ("remote public", backups::connect_public),
        ("remote replace", backups::connect_replace),
        ("remote done", backups::connect_done),
        ("remote settings", backups::connected_settings),
        ("closed turned off", backups::closed_turned_off),
        ("closed development", backups::closed_development),
        ("different here", |s| {
            scenes::justfile_on(s);
            let folder = s.ui.selected_workspace.clone().unwrap();
            s.ui.prefs.edit_workspace(&folder, |w| {
                w.keys = Some(crate::prefs::Keybindings::Helix);
                w.typst = Some("/nowhere/typst".into());
                w.tectonic = Some("/nowhere/tectonic".into());
            });
        }),
        ("committer dialog", |s| {
            scenes::saving_on(s);
            s.ui.naming_committer = true;
        }),
        ("reset hotkeys", |s| {
            scenes::saving_on(s);
            s.ui.section = Section::Hotkeys;
            s.ui.confirm_hotkey_reset = true;
        }),
        ("delete copies", |s| {
            scenes::saving_on(s);
            s.recovery.confirm = Some(Default::default());
        }),
        ("clear undo", |s| {
            scenes::saving_on(s);
            s.ui.section = Section::Editor;
            s.history.ask_clear();
        }),
    ] {
        // The dialogs open over Settings, whose own text is under test.
        let rt = opened(|s| {
            scene(s);
            s.ui.open = true;
            low(s);
        });
        capitals(name, &rt, &mut found);
    }
    assert!(
        found.is_empty(),
        "{}",
        found.into_iter().collect::<Vec<_>>().join("\n")
    );
}

const DT: f64 = 1.0 / 60.0;

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.settle_all();
    rt.frame(DT);
}

fn click(rt: &mut Runtime<State>, key: &str) {
    rt.click(key);
    rt.settle_all();
    rt.frame(DT);
}

/// The key of whatever has the keyboard.
fn focused(rt: &Runtime<State>) -> String {
    rt.elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key)
        .unwrap_or_default()
}

/// Tabs until `key` has the keyboard.
fn tab_to(rt: &mut Runtime<State>, key: &str) {
    for _ in 0..80 {
        if focused(rt) == key {
            return;
        }
        press(rt, Key::Tab);
    }
    panic!("Tab never reached {key}");
}

fn label(rt: &Runtime<State>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no {key}"))
        .label
        .unwrap_or_default()
}

/// The entries of the open menu, and which one is ticked.
fn entries(rt: &Runtime<State>) -> (Vec<String>, Option<String>) {
    let tree = rt.accessibility_tree();
    let chosen = tree
        .nodes
        .iter()
        .find(|(_, node)| format!("{:?}", node.toggled()) == "Some(True)")
        .and_then(|(_, node)| node.label())
        .map(str::to_owned);
    let said = (0..)
        .map_while(|i| {
            let key = format!("word-menu-{i}");
            let found = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(&key));
            found.and_then(|e| e.label)
        })
        .collect();
    (said, chosen)
}

#[test]
fn a_word_is_reached_with_tab_opened_and_chosen_and_keeps_the_keyboard() {
    let mut rt = opened(scenes::saving_on);
    // Each row's words come in reading order, then its switch.
    let order = [
        "autosave.delay",
        "autosave-enabled",
        "recovery.days",
        "recovery.megabytes",
        "recovery.openAtLaunch",
        "keep-recovery",
        "backups.committer",
    ];
    tab_to(&mut rt, order[0]);
    for next in &order[1..] {
        press(&mut rt, Key::Tab);
        assert_eq!(&focused(&rt), next);
    }

    for (word, key) in [
        ("autosave.delay", Key::Enter),
        ("recovery.days", Key::Text(" ".into())),
        ("recovery.megabytes", Key::Enter),
        ("recovery.openAtLaunch", Key::Text(" ".into())),
    ] {
        tab_to(&mut rt, word);
        let before = label(&rt, word);
        press(&mut rt, key);
        assert!(rt.state.ui.word.is_some(), "{word} didn’t open");
        press(&mut rt, Key::Escape);
        assert!(rt.state.ui.word.is_none());
        assert_eq!(focused(&rt), word, "Escape gives the keyboard back");
        assert_eq!(label(&rt, word), before);

        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert!(rt.state.ui.word.is_none());
        assert_eq!(focused(&rt), word);
        assert_ne!(label(&rt, word), before, "{word} didn’t change");
    }
    let recovery = rt.state.ui.prefs.recovery;
    assert_eq!((recovery.days, recovery.megabytes), (90, 1024));
    assert!(recovery.open_at_launch, "arrows go round to the other one");
    assert_eq!(rt.state.ui.prefs.autosave.delay, 5);
    assert_eq!(label(&rt, "autosave.delay"), "Save after, 5 seconds");

    // Typing goes to the entry that starts that way.
    tab_to(&mut rt, "recovery.days");
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Text("u".into()));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.ui.prefs.recovery.days, 0);
    assert_eq!(
        label(&rt, "recovery.days"),
        "Delete unclaimed copies after, until you discard it"
    );
}

#[test]
fn a_word_opens_its_menu_under_a_click_with_the_value_ticked() {
    let mut rt = opened(scenes::saving_on);
    click(&mut rt, "autosave.delay");
    let (said, chosen) = entries(&rt);
    assert_eq!(
        said,
        [
            "1 second",
            "2 seconds",
            "5 seconds",
            "10 seconds",
            "30 seconds"
        ]
    );
    assert_eq!(chosen.as_deref(), Some("2 seconds"));
    let rect = |key: &str| {
        let elements = rt.elements();
        let found = elements.iter().find(|e| e.key.as_deref() == Some(key));
        found.unwrap_or_else(|| panic!("no {key}")).rect
    };
    let (word, menu) = (rect("autosave.delay"), rect("word-menu-0"));
    assert!(
        menu[1] > word[1] && (menu[0] - word[0]).abs() < 12.0,
        "{word:?} {menu:?}"
    );
    click(&mut rt, "word-menu-3");
    assert_eq!(rt.state.ui.prefs.autosave.delay, 10);
}

#[test]
fn a_switch_turned_off_replaces_its_sentence_and_keeps_the_values() {
    let mut rt = opened(scenes::saving_on);
    rt.state.ui.prefs.autosave.delay = 10;
    rt.frame(DT);
    let row = |rt: &Runtime<State>| {
        let elements = rt.elements();
        let found = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("setting-autosave-enabled"));
        found.expect("the row").rect[3]
    };
    let tall = row(&rt);
    click(&mut rt, "autosave-enabled");
    assert!(rt.find("autosave.delay").is_none());
    assert_eq!(row(&rt), tall, "the card doesn’t jump");
    click(&mut rt, "autosave-enabled");
    assert_eq!(label(&rt, "autosave.delay"), "Save after, 10 seconds");
}

#[test]
fn values_that_are_not_on_the_menu_are_ticked_at_the_top() {
    let mut rt = opened(|s| {
        scenes::justfile_on(s);
        let folder = s.ui.selected_workspace.clone().unwrap();
        s.ui.prefs.edit_workspace(&folder, |w| {
            w.backups = true;
            w.backup_minutes = Some(7);
        });
    });
    click(&mut rt, "backupMinutes");
    let (said, chosen) = entries(&rt);
    assert_eq!(said, ["7 minutes", "15 minutes", "30 minutes", "hour"]);
    assert_eq!(chosen.as_deref(), Some("7 minutes"));

    let mut rt = opened(|s| {
        scenes::justfile_on(s);
        let folder = s.ui.selected_workspace.clone().unwrap();
        s.ui.prefs
            .edit_workspace(&folder, |w| w.build_recipe = Some("gone".into()));
    });
    click(&mut rt, "buildRecipe");
    let (said, chosen) = entries(&rt);
    assert_eq!(said[0], "gone", "{said:?}");
    assert_eq!(chosen.as_deref(), Some("gone"));
}

#[test]
fn turning_recovery_off_with_nothing_waiting_asks_nothing_and_says_so() {
    let mut rt = opened(scenes::saving_on);
    click(&mut rt, "keep-recovery");
    assert!(!rt.state.ui.prefs.recovery.keep);
    let said = rt
        .elements()
        .into_iter()
        .any(|e| e.text.as_deref() == Some("Nothing is kept if Hibi stops suddenly"));
    assert!(said);
}

#[test]
fn the_committer_dialog_opens_from_the_keyboard_and_closes_back() {
    let mut rt = opened(scenes::saving_on);
    tab_to(&mut rt, "backups.committer");
    press(&mut rt, Key::Enter);
    assert!(rt.find("committer-ask").is_some());
    let typing = |rt: &Runtime<State>| {
        let elements = rt.elements();
        elements
            .iter()
            .any(|e| e.focused && e.path.contains("committer-ask"))
    };
    assert!(typing(&rt), "the field has the keyboard");
    press(&mut rt, Key::Escape);
    assert!(rt.find("committer-ask").is_none());
    assert_eq!(focused(&rt), "backups.committer");
}

#[test]
fn every_word_of_a_folder_opens_from_the_keyboard_and_gets_it_back() {
    for (scene, words) in [
        (
            scenes::folder_on as fn(&mut State),
            &["dailyLog", "backupMinutes", "backupsWhenClosed"][..],
        ),
        (
            scenes::justfile_on,
            &["buildRecipe", "exportRecipe", "cleanRecipe"],
        ),
    ] {
        let mut rt = opened(scene);
        for word in words {
            tab_to(&mut rt, word);
            press(&mut rt, Key::Enter);
            assert!(rt.state.ui.word.is_some(), "{word} didn’t open");
            assert!(rt.find("word-menu-0").is_some(), "{word} has no menu");
            press(&mut rt, Key::Escape);
            assert_eq!(focused(&rt), *word);
        }
    }
}

#[test]
fn search_goes_to_a_word_by_what_it_is_and_marks_it_while_off() {
    for (scene, query, hit, word) in [
        (
            scenes::saving_off as fn(&mut State),
            "size limit",
            "setting-recovery-megabytes",
            "recovery.megabytes",
        ),
        (
            scenes::folder_off,
            "how often",
            "ws-setting-backup-every",
            "backupMinutes",
        ),
        (
            scenes::folder_off,
            "daily log",
            "ws-setting-daily-log",
            "dailyLog",
        ),
    ] {
        let mut rt = opened(scene);
        assert!(rt.find(word).is_none(), "{word} is off");
        click(&mut rt, "settings-search");
        rt.ime(rune::Ime::Commit(query.into()));
        rt.settle_all();
        rt.frame(DT);
        click(&mut rt, &format!("search-hit-{hit}"));
        assert!(rt.find(word).is_some(), "{query} didn’t show {word}");
        assert!(super::points_at(&rt.state, word), "{word} isn’t marked");
    }
}

#[test]
fn a_word_changed_over_the_config_file_has_a_way_back_that_says_which() {
    let mut rt = opened(scenes::config_folder);
    let back = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.key
                .as_deref()
                .is_some_and(|key| key.starts_with("go-back-"))
        })
        .expect("a way back");
    let said = back.help.unwrap_or_default();
    assert!(said.starts_with("How often: "), "{said}");
    let key = back.key.unwrap();
    assert!(label(&rt, "backupMinutes").ends_with("hour"));
    click(&mut rt, &key);
    assert!(label(&rt, "backupMinutes").ends_with("15 minutes"));
    assert!(rt.find(&key).is_none());
}

#[test]
fn the_backups_row_offers_who_commits_in_its_menu() {
    let mut rt = opened(scenes::folder_on);
    let [x, y, ..] = {
        let elements = rt.elements();
        let row = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("ws-setting-backups"));
        row.expect("the row").rect
    };
    rt.secondary_down(x + 20.0, y + 20.0);
    rt.secondary_up(x + 20.0, y + 20.0);
    rt.settle_all();
    rt.frame(DT);
    let items: Vec<_> = rt.elements().into_iter().filter_map(|e| e.label).collect();
    assert!(items.iter().any(|l| l == "Remote…"), "{items:?}");
    click_label(&mut rt, "Commit as…");
    assert!(rt.find("committer-ask").is_some());
}

fn click_label(rt: &mut Runtime<State>, label: &str) {
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.label.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("no {label}"))
        .rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.settle_all();
    rt.frame(DT);
}
