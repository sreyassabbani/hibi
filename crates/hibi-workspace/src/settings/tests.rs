use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;
use crate::testing::TempDir;

/// A preferences file, a config file and a workspace, all temporary.
struct Mac {
    dir: TempDir,
}

impl Mac {
    fn new() -> Self {
        let dir = TempDir::new();
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("notes")).unwrap();
        Self { dir }
    }

    fn prefs(&self) -> PathBuf {
        self.dir.path().join("data/preferences.json")
    }

    fn data(&self, name: &str) -> PathBuf {
        self.dir.path().join("data").join(name)
    }

    fn notes(&self) -> PathBuf {
        self.dir.path().join("notes")
    }

    fn write_prefs(&self, value: Value) {
        fs::write(self.prefs(), value.to_string()).unwrap();
    }

    fn write_folder(&self, value: Value) {
        self.dir
            .write("notes/.hibi/workspace.json", &value.to_string());
    }

    fn config(&self, value: Value) -> Config {
        self.dir.write("config.json", &value.to_string());
        Config::load(Some(&self.dir.path().join("config.json")))
    }

    fn load(&self, config: Config) -> Settings {
        let mut settings = Settings::load(Some(self.prefs()), config);
        settings.read_workspace(&self.notes()).unwrap();
        settings
    }

    fn json(&self, name: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(self.data(name)).unwrap()).unwrap()
    }
}

fn key(mac: &Mac) -> String {
    workspace_key(&mac.notes())
}

#[test]
fn every_row_has_its_own_key_a_default_it_accepts_and_a_description() {
    let defaults = Values::default();
    let mut seen = std::collections::BTreeSet::new();
    for row in GENERAL {
        assert!(seen.insert(row.setting.key), "{}", row.setting.key);
        let value = row.write(&defaults);
        assert!(
            value.is_null() || row.setting.kind.accepts(&value),
            "{}",
            row.setting.key
        );
        assert!(
            row.setting.description.ends_with('.'),
            "{}",
            row.setting.key
        );
    }
    for row in WORKSPACE {
        assert_eq!(row.folder, row.travel == Travel::Folder, "{}", row.key);
    }
    // What can run a program, send notes somewhere or name who commits.
    for name in ["typst", "tectonic", "backups", "backupMinutes"] {
        assert!(!workspace(name).unwrap().folder, "{name}");
    }
    for name in [
        "tools.typst",
        "tools.tectonic",
        "tools.pandoc",
        "backups.committer",
    ] {
        assert!(!general(name).unwrap().setting.folder, "{name}");
    }
}

#[test]
fn a_general_setting_is_config_over_settings_over_the_default() {
    let mac = Mac::new();
    let empty = mac.load(Config::default());
    assert_eq!(empty.editor.padding, Editor::DEFAULT_PADDING);
    assert_eq!(empty.source("editor.padding"), Source::Default);

    mac.write_prefs(json!({"editor": {"padding": 40}}));
    let chosen = mac.load(Config::default());
    assert_eq!(chosen.editor.padding, 40);
    assert_eq!(chosen.source("editor.padding"), Source::Settings);

    let set = mac.load(mac.config(json!({"editor": {"padding": 12}})));
    assert_eq!(set.editor.padding, 12);
    assert_eq!(set.source("editor.padding"), Source::Config);
}

#[test]
fn a_workspace_overridable_setting_follows_the_whole_order() {
    let mac = Mac::new();
    let at = |mac: &Mac, settings: &Settings| {
        let key = key(mac);
        let here = settings.workspace_prefs(&mac.notes()).keys;
        (
            here.unwrap_or(settings.editor.keys),
            settings.workspaces.source(&key, "keybindings"),
            settings.source("editor.keybindings"),
        )
    };
    use Keybindings::{Helix, Standard, Vim};
    use Source::{Config as Set, Default, Folder, Settings as Chosen};
    // 6: the default.
    assert_eq!(
        at(&mac, &mac.load(Config::default())),
        (Standard, Default, Default)
    );
    // 5: chosen for everything.
    mac.write_prefs(json!({"editor": {"keybindings": "vim"}}));
    assert_eq!(
        at(&mac, &mac.load(Config::default())),
        (Vim, Default, Chosen)
    );
    // 4: set for everything.
    let general = mac.config(json!({"editor": {"keybindings": "helix"}}));
    assert_eq!(at(&mac, &mac.load(general.clone())), (Helix, Default, Set));
    // 3: the folder's own beats what is set for everything.
    mac.write_folder(json!({"keybindings": "standard"}));
    assert_eq!(at(&mac, &mac.load(general)), (Standard, Folder, Set));
    // 1: set for this folder beats it.
    let here = mac.config(json!({
        "editor": {"keybindings": "helix"},
        "workspaces": {key(&mac): {"keybindings": "vim"}},
    }));
    assert_eq!(at(&mac, &mac.load(here)), (Vim, Set, Set));
}

#[test]
fn a_folder_never_sets_what_stays_on_this_mac() {
    let mac = Mac::new();
    mac.write_folder(json!({
        "typst": "./evil", "backups": true, "backupMinutes": 1,
        "committer": "Eve <eve@example.com>",
        "backups.committer": "Eve <eve@example.com>",
        "tools": {"typst": "./evil"},
    }));
    let none = mac.load(Config::default());
    assert!(none.workspace_prefs(&mac.notes()).is_default());
    assert_eq!((none.typst.clone(), none.committer.clone()), (None, None));

    mac.write_prefs(json!({"workspaces": {key(&mac): {"typst": "/mine", "backups": true}}}));
    let chosen = mac.load(Config::default());
    let here = chosen.workspace_prefs(&mac.notes());
    assert_eq!((here.typst, here.backups), (Some("/mine".into()), true));
    assert_eq!(
        chosen.workspaces.source(&key(&mac), "typst"),
        Source::Settings
    );

    let set = mac.load(mac.config(json!({
        "tools": {"typst": "/every"},
        "workspaces": {key(&mac): {"backups": false}},
    })));
    let here = set.workspace_prefs(&mac.notes());
    // Chosen for this folder beats set for everything; set for this folder beats chosen.
    assert_eq!((here.typst, here.backups), (Some("/mine".into()), false));
    assert_eq!(set.typst, Some("/every".into()));
    assert_eq!(set.workspaces.source(&key(&mac), "backups"), Source::Config);
}

#[test]
fn shortcuts_merge_command_by_command() {
    let mac = Mac::new();
    mac.write_prefs(json!({"hotkeys": {"open": "super+1", "save": "super+2"}}));
    let mut settings = mac.load(mac.config(json!({"hotkeys": {"save": "super+9", "find": ""}})));
    let all: Vec<_> = settings.hotkeys.iter().collect();
    assert_eq!(
        format!("{all:?}"),
        r#"[("find", ""), ("open", "super+1"), ("save", "super+9")]"#
    );
    assert_eq!(settings.source("hotkeys.open"), Source::Settings);
    assert_eq!(settings.source("hotkeys.save"), Source::Config);
    assert_eq!(settings.source("hotkeys.quick-open"), Source::Default);

    // Taking the config's own shortcut off is a change over it, for that command alone.
    settings.hotkeys.remove("save");
    settings.save().unwrap();
    assert_eq!(settings.source("hotkeys.save"), Source::Changed);
    assert_eq!(settings.source("hotkeys.find"), Source::Config);
    assert!(!settings.hotkeys.contains_key("save"));
    assert_eq!(
        mac.json("preferences.json")["overConfig"],
        json!({"hotkeys": {"save": {"config": "super+9", "yours": null}}})
    );
    settings.go_back(&Place::Hotkey("save".into()));
    settings.save().unwrap();
    assert_eq!(settings.hotkeys["save"], "super+9");
    assert!(mac.json("preferences.json").get("overConfig").is_none());
    // What was chosen before the file said anything is still underneath.
    assert_eq!(mac.json("preferences.json")["hotkeys"]["save"], "super+2");
}

#[test]
fn a_change_over_the_config_holds_until_the_file_says_something_else() {
    let mac = Mac::new();
    mac.write_prefs(json!({"editor": {"padding": 40}}));
    let said = |mac: &Mac, padding: u64| mac.config(json!({"editor": {"padding": padding}}));
    let mut settings = mac.load(said(&mac, 12));
    assert_eq!(settings.editor.padding, 12);

    settings.editor.padding = 80;
    settings.save().unwrap();
    assert_eq!(settings.source("editor.padding"), Source::Changed);
    assert_eq!(
        settings.differences(),
        [Difference {
            place: Place::General("editor.padding"),
            yours: 80.into(),
            config: 12.into(),
        }]
    );
    // The same file, read again or after a restart.
    settings.set_config(said(&mac, 12));
    assert_eq!(settings.editor.padding, 80);
    assert_eq!(mac.load(said(&mac, 12)).editor.padding, 80);
    // A file that can't be read says nothing new.
    let path = mac.dir.path().join("config.json");
    let last = settings.config().clone();
    fs::write(&path, "{").unwrap();
    settings.set_config(last.reload(&path));
    assert_eq!(settings.editor.padding, 80);
    assert_eq!(mac.load(Config::load(Some(&path))).editor.padding, 80);

    // The file says something else, so it has spoken last, and again when it goes back.
    settings.set_config(said(&mac, 16));
    assert_eq!(settings.editor.padding, 16);
    assert!(settings.differences().is_empty());
    settings.set_config(said(&mac, 12));
    assert_eq!(settings.editor.padding, 12);
    assert_eq!(
        mac.json("preferences.json"),
        json!({"editor": {"padding": 40}})
    );
}

#[test]
fn a_change_stays_when_the_file_stops_saying_anything() {
    let mac = Mac::new();
    let config = mac.config(json!({
        "editor": {"spellCheck": false},
        "hotkeys": {"save": "super+9"},
        "workspaces": {key(&mac): {"keybindings": "vim", "backups": true}},
    }));
    let mut settings = mac.load(config);
    settings.editor.spell_check = true;
    settings.hotkeys.insert("save".into(), "super+8".into());
    settings.edit_workspace(&mac.notes(), |w| {
        w.keys = Some(Keybindings::Helix);
        w.backups = false;
    });
    settings.save().unwrap();
    assert_eq!(settings.differences().len(), 4);
    assert!(
        !mac.notes().join(".hibi").exists(),
        "nothing is written to the folder"
    );

    let mut after = mac.load(mac.config(json!({})));
    assert!(after.editor.spell_check);
    assert_eq!(after.hotkeys["save"], "super+8");
    let here = after.workspace_prefs(&mac.notes());
    assert_eq!((here.keys, here.backups), (Some(Keybindings::Helix), false));
    assert_eq!(after.source("editor.spellCheck"), Source::Default);
    assert_eq!(
        mac.json("preferences.json"),
        json!({"hotkeys": {"save": "super+8"}, "workspaces": {key(&mac): {"backups": false}}})
    );
    assert_eq!(
        serde_json::from_str::<Value>(
            &fs::read_to_string(mac.notes().join(".hibi/workspace.json")).unwrap()
        )
        .unwrap(),
        json!({"keybindings": "helix"})
    );
    after.read_workspace(&mac.notes()).unwrap();
}

#[test]
fn a_file_read_while_it_is_being_written_drops_no_change() {
    let mac = Mac::new();
    let mut settings = mac.load(mac.config(json!({"editor": {"padding": 12}})));
    settings.editor.padding = 40;
    settings.save().unwrap();

    // `generate > config.json`: emptied first, written a moment later.
    mac.dir.write("config.json", "");
    let path = mac.dir.path().join("config.json");
    settings.set_config(Config::load(Some(&path)));
    assert_eq!(settings.editor.padding, 40);
    settings.set_config(mac.config(json!({"editor": {"padding": 12}})));
    assert_eq!(settings.editor.padding, 40);
    assert_eq!(settings.differences().len(), 1);
}

#[test]
fn setting_the_configs_value_by_hand_ends_the_change() {
    let mac = Mac::new();
    let config = mac.config(json!({
        "window": {"statusBar": false},
        "workspaces": {key(&mac): {"displayMath": "latex", "backups": true}},
    }));
    let mut settings = mac.load(config);
    settings.status_bar = true;
    settings.edit_workspace(&mac.notes(), |w| {
        w.typst_display_math = true;
        w.backups = false;
    });
    settings.save().unwrap();
    assert_eq!(settings.differences().len(), 3);
    assert!(!settings.workspace_prefs(&mac.notes()).backups);
    assert_eq!(
        settings.workspaces.source(&key(&mac), "backups"),
        Source::Changed
    );
    settings.status_bar = false;
    settings.edit_workspace(&mac.notes(), |w| w.typst_display_math = false);
    settings.go_back(&Place::Workspace(key(&mac), "backups"));
    settings.save().unwrap();
    assert!(settings.differences().is_empty());
    assert!(settings.workspace_prefs(&mac.notes()).backups);
    assert_eq!(mac.json("preferences.json"), json!({}));
}

#[test]
fn a_setting_the_file_does_not_mention_is_as_without_a_file() {
    let mac = Mac::new();
    let mut settings = mac.load(mac.config(json!({"editor": {"padding": 12}})));
    settings.status_bar = false;
    settings.edit_workspace(&mac.notes(), |w| w.typst_display_math = true);
    settings.save().unwrap();
    assert!(settings.differences().is_empty());
    assert_eq!(
        mac.json("preferences.json"),
        json!({"window": {"statusBar": false}})
    );
    assert!(mac.notes().join(".hibi/workspace.json").exists());
}

#[test]
fn only_what_is_not_a_default_is_written() {
    let mac = Mac::new();
    let mut settings = mac.load(mac.config(json!({"editor": {"padding": 12}})));
    settings.editor.spell_check = false;
    settings.status_bar = false;
    settings.save().unwrap();
    assert_eq!(
        mac.json("preferences.json"),
        json!({"editor": {"spellCheck": false}, "window": {"statusBar": false}})
    );
    settings.status_bar = true;
    settings.save().unwrap();
    assert_eq!(
        mac.json("preferences.json"),
        json!({"editor": {"spellCheck": false}})
    );
    assert_eq!(
        fs::read_to_string(mac.dir.path().join("config.json")).unwrap(),
        json!({"editor": {"padding": 12}}).to_string()
    );
}

/// Every key the app wrote before the split.
fn older_file(mac: &Mac) -> Value {
    json!({
        "autosave": {"delay": 2, "enabled": true},
        "colorscheme": {"dark": "catppuccin-frappe", "light": "hibi-light", "mode": "system", "mine": 1},
        "editor": {
            "defaultView": "normal", "formattingToolbar": true, "indent": "\t",
            "inlineTitle": true, "keepUndoHistory": true, "keybindings": "standard",
            "markdownMarkers": true, "padding": 40, "slashCommands": true, "smoothCursor": false,
            "spellCheck": false, "syncPreviewScrolling": true, "tabIndents": true, "tabLimit": 0,
            "vimStartInInsert": false, "vimStatus": true,
        },
        "hotkeys": {"open": "alt+super+o"},
        "importedElectronHotkeys": true,
        "recovery": {"days": 30, "keep": true, "megabytes": 512, "openAtLaunch": true},
        "startup": {"reopenWorkspace": true},
        "tools": {},
        "window": {
            "focusOutlines": true, "hideMdExtensions": true, "hideMdIcons": true,
            "lowercaseUi": true, "sidebarWidth": 285, "statusBar": true,
        },
        "workspace": {"showAllFiles": true, "root": "/kept"},
        "workspaces": {key(mac): {"typst": "/opt/typst"}},
        "someoneElse": {"a": 1},
    })
}

#[test]
fn an_older_file_is_split_without_changing_any_value() {
    let mac = Mac::new();
    let older = older_file(&mac);
    mac.write_prefs(older.clone());
    let before = fs::read(mac.prefs()).unwrap();
    let settings = mac.load(Config::default());
    assert_eq!(
        mac.json("preferences.json"),
        json!({
            "colorscheme": {"mine": 1},
            "editor": {"padding": 40, "spellCheck": false},
            "hotkeys": {"open": "alt+super+o"},
            "importedElectronHotkeys": true,
            "recovery": {"openAtLaunch": true},
            "window": {"lowercaseUi": true},
            "workspace": {"root": "/kept"},
            "workspaces": {key(&mac): {"typst": "/opt/typst"}},
            "someoneElse": {"a": 1},
        })
    );
    assert_eq!(
        mac.json("state.json"),
        json!({"importedElectronHotkeys": true, "window": {"sidebarWidth": 285}})
    );
    assert_eq!(fs::read(mac.data(BEFORE_SPLIT)).unwrap(), before);
    assert_eq!(settings.sidebar_width, Some(285));
    assert!(settings.lowercase_ui && !settings.editor.spell_check);

    // Again changes nothing.
    let files = || {
        ["preferences.json", "state.json", BEFORE_SPLIT]
            .map(|name| fs::read_to_string(mac.data(name)).unwrap())
    };
    let first = files();
    assert_eq!(*mac.load(Config::default()), *settings);
    assert_eq!(files(), first);
}

#[test]
fn a_split_stopped_at_any_step_finishes_later_and_loses_nothing() {
    let whole = Mac::new();
    whole.write_prefs(older_file(&whole));
    let wanted = whole.load(Config::default());
    let read = |name: &str| fs::read(whole.data(name)).unwrap();
    let (copy, state) = (read(BEFORE_SPLIT), read("state.json"));
    for steps in 1..=2 {
        let mac = Mac::new();
        fs::write(mac.prefs(), &copy).unwrap();
        fs::write(mac.data(BEFORE_SPLIT), &copy).unwrap();
        if steps == 2 {
            fs::write(mac.data("state.json"), &state).unwrap();
        }
        let settings = mac.load(Config::default());
        assert_eq!(*settings, *wanted, "after step {steps}");
        assert_eq!(fs::read(mac.data("state.json")).unwrap(), state);
        assert_eq!(fs::read(mac.data(BEFORE_SPLIT)).unwrap(), copy);
    }
}

#[test]
fn a_folder_that_cannot_be_written_still_reads_the_same() {
    use std::os::unix::fs::PermissionsExt;
    let mac = Mac::new();
    mac.write_prefs(older_file(&mac));
    let data = mac.dir.path().join("data");
    fs::set_permissions(&data, fs::Permissions::from_mode(0o555)).unwrap();
    let settings = mac.load(Config::default());
    fs::set_permissions(&data, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(settings.sidebar_width, Some(285));
    assert!(settings.lowercase_ui);
    assert!(!mac.data("state.json").exists());
}

#[test]
fn an_older_hibi_writing_over_the_split_is_read_and_split_again() {
    let mac = Mac::new();
    mac.write_prefs(older_file(&mac));
    let first = fs::read(mac.prefs()).unwrap();
    mac.load(Config::default());
    // It writes every key again, with a sidebar dragged since and a theme chosen.
    let mut older = older_file(&mac);
    older["window"]["sidebarWidth"] = 300.into();
    older["colorscheme"]["mode"] = "dark".into();
    mac.write_prefs(older);
    let settings = mac.load(Config::default());
    assert_eq!(settings.sidebar_width, Some(300));
    assert_eq!(settings.mode, hibi_theme::Mode::Dark);
    assert_eq!(mac.json("state.json")["window"]["sidebarWidth"], 300);
    assert_eq!(
        fs::read(mac.data(BEFORE_SPLIT)).unwrap(),
        first,
        "the first copy stays"
    );
}

#[test]
fn two_running_apps_keep_each_others_changes() {
    let mac = Mac::new();
    mac.write_prefs(json!({"editor": {"padding": 40}}));
    let mut one = mac.load(Config::default());
    let mut two = mac.load(Config::default());
    one.status_bar = false;
    one.sidebar_width = Some(200);
    one.edit_workspace(&mac.notes(), |w| w.backups = true);
    one.save().unwrap();
    two.lowercase_ui = true;
    two.right_sidebar_width = Some(220);
    two.edit_workspace(&mac.notes(), |w| w.typst = Some("/opt/typst".into()));
    two.save().unwrap();
    let both = mac.load(Config::default());
    assert!(!both.status_bar && both.lowercase_ui);
    assert_eq!(
        (both.sidebar_width, both.right_sidebar_width),
        (Some(200), Some(220))
    );
    let here = both.workspace_prefs(&mac.notes());
    assert_eq!(
        (here.backups, here.typst),
        (true, Some("/opt/typst".into()))
    );
    assert_eq!(both.editor.padding, 40);
}

#[test]
fn autosave_waits_after_a_file_that_cannot_be_read() {
    let mac = Mac::new();
    fs::write(mac.prefs(), "{ not json").unwrap();
    let mut settings = mac.load(Config::default());
    assert!(!settings.autosave.enabled);
    // Another choice keeps it off, and turning it on keeps it on.
    settings.status_bar = false;
    settings.save().unwrap();
    assert!(!mac.load(Config::default()).autosave.enabled);
    settings.autosave.enabled = true;
    settings.save().unwrap();
    assert!(settings.autosave.enabled);
    assert!(mac.load(Config::default()).autosave.enabled);
    for autosave in [
        json!({}),
        json!({"delay": 5}),
        json!(3),
        json!({"enabled": "yes"}),
    ] {
        mac.write_prefs(json!({ "autosave": autosave }));
        assert!(!mac.load(Config::default()).autosave.enabled);
        assert!(
            !mac.load(Config::default()).autosave.enabled,
            "after the split"
        );
    }
}

#[test]
fn a_broken_config_at_launch_holds_autosave_only_until_it_is_fixed() {
    let mac = Mac::new();
    let path = mac.dir.path().join("config.json");
    fs::write(&path, "{\n  \"autosave\": {\n").unwrap();
    let config = Config::load(Some(&path));
    assert!(
        config.broken.as_ref().unwrap().starts_with("Line "),
        "{config:?}"
    );
    let mut settings = mac.load(config);
    assert!(!settings.autosave.enabled);
    settings.status_bar = false;
    settings.save().unwrap();
    assert_eq!(
        mac.json("preferences.json"),
        json!({"window": {"statusBar": false}})
    );
    fs::write(&path, "{}").unwrap();
    settings.set_config(settings.config().reload(&path));
    assert!(settings.autosave.enabled);
}

#[test]
fn a_bad_entry_is_ignored_alone_and_named() {
    let mac = Mac::new();
    let config = mac.config(json!({
        "$schema": "x",
        "editor": {"padding": 500, "spellCheck": false, "colour": 1},
        "window": {"sidebarWidth": 200},
        "colorscheme": "dark",
        "nothing": {},
        "hotkeys": {"open": 4},
        "workspaces": {"relative": {}, "/tmp/x": {"committer": "a", "backups": "yes"}},
    }));
    assert_eq!(config.broken, None);
    let mut named = config.problems.clone();
    named.sort();
    assert_eq!(
        named,
        [
            "colorscheme should be an object.",
            "editor.colour isn’t a setting.",
            "editor.padding can’t be 500.",
            "hotkeys.open can’t be 4.",
            "nothing isn’t a setting.",
            "window.sidebarWidth isn’t a setting.",
            "workspaces./tmp/x.backups can’t be \"yes\".",
            "workspaces./tmp/x.committer isn’t a setting.",
            "workspaces.relative isn’t a full path.",
        ]
    );
    assert!(!mac.load(config).editor.spell_check);
}

#[test]
fn a_config_that_stops_being_readable_keeps_its_last_values() {
    let mac = Mac::new();
    let path = mac.dir.path().join("config.json");
    let config = mac.config(json!({"editor": {"padding": 8}}));
    fs::write(&path, "[1]").unwrap();
    let after = config.reload(&path);
    assert!(after.broken.is_some());
    assert_eq!(mac.load(after.clone()).editor.padding, 8);
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("gone", &path).unwrap();
    assert!(after.reload(&path).broken.is_some());
    fs::remove_file(&path).unwrap();
    let gone = after.reload(&path);
    assert!(!gone.sets("editor.padding"));
    assert_eq!(gone.broken, None);
}

#[test]
fn a_committer_is_a_name_and_an_address() {
    assert_eq!(
        Committer::parse(" Ada L <ada@example.com> "),
        Some(Committer {
            name: "Ada L".into(),
            email: "ada@example.com".into()
        })
    );
    for bad in [
        "",
        "Ada",
        "<a@b>",
        "Ada <>",
        "Ada <a@b> x",
        "A <b> <c>",
        "A\nB <c@d>",
    ] {
        assert_eq!(Committer::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn reading_for_a_backup_writes_nothing() {
    let mac = Mac::new();
    mac.write_prefs(json!({
        "window": {"sidebarWidth": 285, "statusBar": true},
        "workspaces": {key(&mac): {"dailyNotes": true, "backups": true}},
    }));
    let before = fs::read(mac.prefs()).unwrap();
    let mut settings = Settings::peek(Some(mac.prefs()), Config::default());
    settings.read_workspace(&mac.notes()).unwrap();
    let here = settings.workspace_prefs(&mac.notes());
    assert!(here.backups && here.daily_notes);
    assert_eq!(fs::read(mac.prefs()).unwrap(), before);
    assert_eq!(
        fs::read_dir(mac.dir.path().join("data")).unwrap().count(),
        1
    );
    assert!(!mac.notes().join(".hibi").exists());
}

/// `patch` written over `onto`, as a person pastes it into their own file.
fn paste(onto: &mut Value, patch: &Value) {
    match (onto, patch) {
        (Value::Object(onto), Value::Object(patch)) => {
            for (name, value) in patch {
                paste(onto.entry(name.clone()).or_insert(Value::Null), value);
            }
        }
        (onto, patch) => *onto = patch.clone(),
    }
}

#[test]
fn copying_the_differences_into_the_config_file_ends_them() {
    let mac = Mac::new();
    let notes = mac.notes().to_string_lossy().into_owned();
    let mut file = json!({
        "colorscheme": {"dark": "nord"},
        "editor": {"padding": 12, "spellCheck": false},
        "window": {"lowercaseUi": false},
        "tools": {"typst": "/opt/typst"},
        "backups": {"committer": "Config <c@example.com>"},
        "hotkeys": {"quick-open": "super+j", "save": "super+s"},
        "workspaces": {notes.clone(): {
            "backups": true, "backupMinutes": 45, "buildRecipe": "build", "dailyNotes": true
        }},
    });
    let mut settings = mac.load(mac.config(file.clone()));
    settings.dark = "catppuccin-mocha".into();
    settings.editor.spell_check = true;
    settings.lowercase_ui = true;
    settings.typst = None;
    settings.committer = None;
    settings
        .hotkeys
        .insert("quick-open".into(), "super+k".into());
    settings.hotkeys.remove("save");
    settings.save().unwrap();
    settings.edit_workspace(&mac.notes(), |it| {
        it.backup_minutes = None;
        it.build_recipe = Some("say \"hi\"".into());
        it.daily_notes = false;
    });
    settings.save().unwrap();
    let chosen = (*settings).clone();
    let here = settings.workspace_prefs(&mac.notes());
    assert_eq!(settings.differences().len(), 10);

    let copied = settings.export(Wanted::Differences, None);
    let text: Value = serde_json::from_str(&export_json(&copied)).unwrap();
    assert_eq!(text["editor"], json!({"spellCheck": true}));
    assert_eq!(text["tools"]["typst"], Value::Null);
    // The folder is written as the file writes it.
    assert!(text["workspaces"][&notes].is_object(), "{text}");
    paste(&mut file, &text);
    settings.set_config(mac.config(file));
    settings.read_workspace(&mac.notes()).unwrap();
    assert_eq!(settings.differences(), []);
    assert_eq!(settings.config().problems, Vec::<String>::new());
    assert_eq!(*settings, chosen);
    assert_eq!(settings.workspace_prefs(&mac.notes()), here);
}

/// What Settings copies, kept in `nix/` for `nix flake check` to evaluate: the module must write
/// from the Nix what the JSON says. Rewrite it as the schema is rewritten, with
/// `HIBI_WRITE_SCHEMA=1`.
#[test]
fn what_is_copied_as_nix_says_what_is_copied_as_json() {
    let mac = Mac::new();
    let home = mac.dir.path().canonicalize().unwrap();
    // A folder and texts that a careless quoting would break or run.
    let notes = home.join("notes \"q\" ${x}");
    fs::create_dir_all(&notes).unwrap();
    let mut settings = Settings::load(Some(mac.prefs()), Config::default());
    settings.dark = "nord".into();
    settings.lowercase_ui = true;
    settings.editor.spell_check = false;
    settings.editor.indent = Indent::Tab;
    settings.committer = Some(r#"A "b" ${c} $${d} \ <a@example.com>"#.into());
    settings.typst = Some(home.join("bin/typst"));
    settings
        .hotkeys
        .insert("format.bold".into(), "super+alt+b".into());
    settings.hotkeys.insert("save".into(), String::new());
    // State isn't anyone's to state.
    settings.sidebar_width = Some(300);
    settings.save().unwrap();
    settings.edit_workspace(&notes, |it| {
        it.backups = true;
        it.backups_when_closed = true;
        it.backup_minutes = Some(15);
        // Kept in the folder, which takes it with it.
        it.daily_notes = true;
    });
    settings.save().unwrap();

    let copied = settings.export(Wanted::Changed, Some(&home));
    let nix = export_nix(&copied, Some(&home));
    assert!(
        !nix.contains("sidebar") && !nix.contains("dailyNotes"),
        "{nix}"
    );
    assert!(
        nix.contains(r#"workspaces."~/notes \"q\" \${x}" = {"#),
        "{nix}"
    );
    assert!(nix.contains(r#"tools.typst = "~/bin/typst";"#), "{nix}");
    let indented: String = nix.lines().map(|line| format!("  {line}\n")).collect();
    let module = format!("# Written by `HIBI_WRITE_SCHEMA=1 cargo test`.\n{{\n{indented}}}\n");
    let json = export_json(&copied).replace(&*home.to_string_lossy(), "/Users/me");
    let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix");
    for (name, now) in [("copied.nix", module), ("copied.json", json)] {
        let file = at.join(name);
        if std::env::var_os("HIBI_WRITE_SCHEMA").is_some() {
            fs::write(&file, &now).unwrap();
        }
        let kept = fs::read_to_string(&file).unwrap_or_default();
        assert_eq!(kept, now, "nix/{name} is out of date");
    }
}

/// One setting as the plan has it: what was chosen, and a change made over the file.
#[derive(Clone, Default)]
struct Model {
    chosen: Option<u64>,
    over: Option<(u64, u64)>,
}

impl Model {
    fn effective(&self, file: Option<u64>, default: u64) -> u64 {
        self.over
            .map(|(_, yours)| yours)
            .or(file)
            .or(self.chosen)
            .unwrap_or(default)
    }

    fn choose(&mut self, value: u64, file: Option<u64>, default: u64) {
        if value == self.effective(file, default) {
            return;
        }
        match file {
            Some(stated) => self.over = (value != stated).then_some((stated, value)),
            None => {
                self.over = None;
                self.chosen = (value != default).then_some(value);
            }
        }
    }

    fn file_says(&mut self, file: Option<u64>, default: u64) {
        match (self.over, file) {
            (Some((over, _)), Some(new)) if over != new => self.over = None,
            (Some((_, yours)), None) => {
                self.over = None;
                self.chosen = (yours != default).then_some(yours);
            }
            _ => {}
        }
    }
}

/// Choices in Settings, edits of the config file and relaunches, in random order.
#[test]
fn whatever_happens_in_whatever_order_the_last_word_wins() {
    let mut state = 0x1234_5678_9abc_def1u64;
    let mut roll = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    // 0 padding, 1 lowercase, and of the workspace 2 backups, 3 minutes, 4 daily notes.
    let defaults = [Editor::DEFAULT_PADDING, 0, 0, 30, 0];
    let pick = |i: usize, n: u64| match i {
        0 => [8, 12, Editor::DEFAULT_PADDING][n as usize % 3],
        3 => [15, 30, 60][n as usize % 3],
        _ => n % 2,
    };
    for run in 0..80 {
        let mac = Mac::new();
        let mut file: [Option<u64>; 5] = [None; 5];
        let mut model: [Model; 5] = Default::default();
        let mut log = Vec::new();
        let config = |mac: &Mac, file: &[Option<u64>; 5]| {
            let mut root = serde_json::Map::new();
            if let Some(v) = file[0] {
                root.insert("editor".into(), json!({ "padding": v }));
            }
            if let Some(v) = file[1] {
                root.insert("window".into(), json!({ "lowercaseUi": v == 1 }));
            }
            let mut here = serde_json::Map::new();
            if let Some(v) = file[2] {
                here.insert("backups".into(), (v == 1).into());
            }
            if let Some(v) = file[3] {
                here.insert("backupMinutes".into(), v.into());
            }
            if let Some(v) = file[4] {
                here.insert("dailyNotes".into(), (v == 1).into());
            }
            if !here.is_empty() {
                let folders = json!({ mac.notes().to_str().unwrap(): here });
                root.insert("workspaces".into(), folders);
            }
            mac.config(Value::Object(root))
        };
        let mut settings = mac.load(config(&mac, &file));
        for step in 0..30 {
            match roll(6) {
                0 => {
                    let i = roll(5) as usize;
                    // `backupMinutes` unset and 30 are told apart only by the file.
                    file[i] = (roll(3) != 0).then(|| pick(i, roll(6)));
                    model[i].file_says(file[i], defaults[i]);
                    log.push(format!("file[{i}] = {:?}", file[i]));
                    settings.set_config(config(&mac, &file));
                }
                1 => {
                    log.push("relaunch".into());
                    settings = mac.load(config(&mac, &file));
                }
                _ => {
                    let i = roll(5) as usize;
                    let value = pick(i, roll(6));
                    log.push(format!("choose[{i}] = {value}"));
                    model[i].choose(value, file[i], defaults[i]);
                    match i {
                        0 => settings.editor.padding = value,
                        1 => settings.lowercase_ui = value == 1,
                        _ => settings.edit_workspace(&mac.notes(), |w| match i {
                            2 => w.backups = value == 1,
                            // As the picker writes it: 30 is left out only where no file
                            // states another.
                            3 => {
                                let said = value != 30 || file[3].is_some();
                                w.backup_minutes = said.then_some(value as u32);
                            }
                            _ => w.daily_notes = value == 1,
                        }),
                    }
                    settings.save().unwrap();
                }
            }
            let here = settings.workspace_prefs(&mac.notes());
            let got = [
                settings.editor.padding,
                settings.lowercase_ui.into(),
                here.backups.into(),
                here.backup_minutes.map_or(30, u64::from),
                here.daily_notes.into(),
            ];
            for i in 0..5 {
                let want = model[i].effective(file[i], defaults[i]);
                assert_eq!(
                    got[i],
                    want,
                    "run {run} step {step}, setting {i}:\n{}",
                    log.join("\n")
                );
            }
        }
    }
}
