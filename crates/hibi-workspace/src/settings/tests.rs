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
    assert!(set.locked("editor.padding"));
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

    // Clearing every chosen one leaves the config's own, and what it covers, alone.
    settings.hotkeys.clear();
    settings.save().unwrap();
    assert_eq!(
        mac.json("preferences.json")["hotkeys"],
        json!({"save": "super+2"})
    );
    let left: Vec<_> = settings.hotkeys.keys().collect();
    assert_eq!(left, ["find", "save"]);
}

#[test]
fn only_what_is_not_a_default_is_written_and_nothing_the_config_sets() {
    let mac = Mac::new();
    let mut settings = mac.load(mac.config(json!({"editor": {"padding": 12}})));
    settings.editor.padding = 80;
    settings.editor.spell_check = false;
    settings.status_bar = false;
    settings.save().unwrap();
    assert_eq!(
        mac.json("preferences.json"),
        json!({"editor": {"spellCheck": false}, "window": {"statusBar": false}})
    );
    assert_eq!(settings.editor.padding, 12);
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
        "workspaces": {key(mac): {"typst": "/opt/typst", "backups": false}},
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
