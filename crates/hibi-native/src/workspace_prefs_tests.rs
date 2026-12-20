use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::prefs::Prefs;

/// A preferences file and a workspace folder, both temporary.
struct Fixture {
    dir: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("notes");
        fs::create_dir(&root).unwrap();
        Self { dir, root }
    }

    fn prefs_path(&self) -> PathBuf {
        self.dir.path().join("preferences.json")
    }

    fn load(&self) -> Prefs {
        Prefs::load(Some(self.prefs_path()))
    }

    fn file(&self) -> PathBuf {
        self.root.join(".hibi/workspace.json")
    }

    fn write(&self, text: &str) {
        fs::create_dir_all(self.file().parent().unwrap()).unwrap();
        fs::write(self.file(), text).unwrap();
    }

    fn json(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.file()).unwrap()).unwrap()
    }

    /// The preferences entry for the workspace.
    fn kept(&self) -> Value {
        let text = fs::read_to_string(self.prefs_path()).unwrap();
        let prefs: Value = serde_json::from_str(&text).unwrap();
        prefs["workspaces"][self.root.to_str().unwrap()].clone()
    }

    /// Preferences as they were before settings moved into the workspace.
    fn older(&self, entry: &str) {
        let key = self.root.to_str().unwrap();
        let text = format!(r#"{{"workspaces":{{{key:?}:{entry}}}}}"#);
        fs::write(self.prefs_path(), text).unwrap();
    }

    fn edit(&self, prefs: &mut Prefs, f: impl FnOnce(&mut WorkspacePrefs)) -> io::Result<()> {
        prefs.edit_workspace(&self.root, f);
        prefs.save()
    }
}

const OLDER: &str = r#"{"keybindings":"vim","displayMath":"typst","typst":"/opt/typst","justfileEnabled":false,"buildRecipe":"build"}"#;

#[test]
fn settings_go_into_the_workspace_and_compilers_stay_on_this_mac() {
    let f = Fixture::new();
    let mut prefs = f.load();
    f.edit(&mut prefs, |w| {
        w.keys = Some(Keybindings::Helix);
        w.build_recipe = Some("site".into());
        w.typst = Some("/opt/typst".into());
    })
    .unwrap();
    assert_eq!(
        fs::read_to_string(f.file()).unwrap(),
        "{\n  \"buildRecipe\": \"site\",\n  \"keybindings\": \"helix\"\n}\n"
    );
    assert_eq!(f.kept(), serde_json::json!({"typst": "/opt/typst"}));

    let mut again = f.load();
    again.read_workspace(&f.root).unwrap();
    assert_eq!(
        again.workspace_prefs(&f.root),
        prefs.workspace_prefs(&f.root)
    );
}

#[test]
fn a_compiler_alone_makes_no_folder() {
    let f = Fixture::new();
    let mut prefs = f.load();
    f.edit(&mut prefs, |w| w.tectonic = Some("/opt/tectonic".into()))
        .unwrap();
    assert!(!f.root.join(".hibi").exists());
    assert_eq!(f.kept(), serde_json::json!({"tectonic": "/opt/tectonic"}));
}

#[test]
fn all_defaults_remove_the_file_and_the_folder_only_when_nothing_else_is_there() {
    let f = Fixture::new();
    let mut prefs = f.load();
    f.edit(&mut prefs, |w| w.justfile_enabled = false).unwrap();
    f.edit(&mut prefs, |w| w.justfile_enabled = true).unwrap();
    assert!(!f.root.join(".hibi").exists());

    f.edit(&mut prefs, |w| w.typst_display_math = true).unwrap();
    fs::write(f.root.join(".hibi/other"), "x").unwrap();
    f.edit(&mut prefs, |w| w.typst_display_math = false)
        .unwrap();
    assert!(!f.file().exists() && f.root.join(".hibi/other").exists());
}

#[test]
fn unknown_keys_and_values_survive_a_change() {
    let f = Fixture::new();
    f.write(r#"{"theme":{"a":1},"keybindings":"emacs","justfileEnabled":true}"#);
    let mut prefs = f.load();
    f.edit(&mut prefs, |w| w.build_recipe = Some("build".into()))
        .unwrap();
    assert_eq!(
        f.json(),
        serde_json::json!({"theme": {"a": 1}, "keybindings": "emacs", "buildRecipe": "build"})
    );
    f.edit(&mut prefs, |w| w.build_recipe = None).unwrap();
    assert_eq!(
        f.json(),
        serde_json::json!({"theme": {"a": 1}, "keybindings": "emacs"})
    );
}

#[test]
fn a_workspace_never_chooses_a_program() {
    let f = Fixture::new();
    f.write(r#"{"typst":"./run-me","tectonic":"/tmp/run-me","keybindings":"vim"}"#);
    let mut prefs = f.load();
    prefs.read_workspace(&f.root).unwrap();
    let read = prefs.workspace_prefs(&f.root);
    assert_eq!((read.typst, read.tectonic), (None, None));
    assert_eq!(read.keys, Some(Keybindings::Vim));

    f.edit(&mut prefs, |w| w.typst = Some("/opt/typst".into()))
        .unwrap();
    prefs.read_workspace(&f.root).unwrap();
    assert_eq!(
        prefs.workspace_prefs(&f.root).typst,
        Some("/opt/typst".into())
    );
    assert_eq!(f.json()["typst"], "./run-me", "left as it was");
}

#[test]
fn older_settings_move_into_the_workspace_when_first_read() {
    let f = Fixture::new();
    f.older(OLDER);
    let mut prefs = f.load();
    assert!(!f.file().exists(), "nothing is written before a read");
    prefs.read_workspace(&f.root).unwrap();
    assert_eq!(
        f.json(),
        serde_json::json!({"keybindings": "vim", "displayMath": "typst",
            "justfileEnabled": false, "buildRecipe": "build"})
    );
    assert_eq!(f.kept(), serde_json::json!({"typst": "/opt/typst"}));
    let read = prefs.workspace_prefs(&f.root);
    assert_eq!(read.keys, Some(Keybindings::Vim));
    assert_eq!(read.typst, Some("/opt/typst".into()));
    assert!(!read.justfile_enabled);
}

#[test]
fn an_existing_workspace_file_wins_over_older_settings() {
    let f = Fixture::new();
    f.older(OLDER);
    f.write(r#"{"keybindings":"helix","extra":true}"#);
    let mut prefs = f.load();
    prefs.read_workspace(&f.root).unwrap();
    assert_eq!(f.json()["keybindings"], "helix");
    assert_eq!(f.json()["buildRecipe"], "build");
    assert_eq!(f.json()["extra"], true);
    assert_eq!(f.kept(), serde_json::json!({"typst": "/opt/typst"}));
}

#[test]
fn older_settings_stay_while_the_folder_cannot_take_them() {
    for missing in [false, true] {
        let f = Fixture::new();
        f.older(OLDER);
        if missing {
            fs::remove_dir(&f.root).unwrap();
        } else {
            fs::set_permissions(&f.root, fs::Permissions::from_mode(0o555)).unwrap();
        }
        let mut prefs = f.load();
        prefs.read_workspace(&f.root).unwrap();
        assert_eq!(prefs.workspace_prefs(&f.root).keys, Some(Keybindings::Vim));
        prefs.save().unwrap();
        assert_eq!(f.kept()["keybindings"], "vim", "missing {missing}");
        assert_eq!(f.root.exists(), !missing);

        let err = f.edit(&mut prefs.clone(), |w| w.keys = None);
        assert!(err.is_err(), "a change that can't be written says so");
        assert_eq!(f.kept()["keybindings"], "vim");
        if !missing {
            fs::set_permissions(&f.root, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

#[test]
fn a_malformed_file_gives_defaults_and_is_never_written_over() {
    for text in ["{ not json", "[1]", "<<<<<<< HEAD\n{}\n"] {
        let f = Fixture::new();
        f.older(OLDER);
        f.write(text);
        let mut prefs = f.load();
        let err = prefs.read_workspace(&f.root).unwrap_err();
        assert!(err.contains("workspace.json"), "{err}");
        let read = prefs.workspace_prefs(&f.root);
        assert_eq!(read.keys, None);
        assert!(read.justfile_enabled);
        assert_eq!(read.typst, Some("/opt/typst".into()));

        let mut changed = prefs.clone();
        assert!(
            f.edit(&mut changed, |w| w.keys = Some(Keybindings::Vim))
                .is_err()
        );
        assert_eq!(fs::read_to_string(f.file()).unwrap(), text);

        // A compiler is kept on this Mac, so it can still be chosen.
        f.edit(&mut prefs, |w| w.typst = None).unwrap();
        assert_eq!(f.kept()["keybindings"], "vim", "still waiting to move");

        f.write("{}");
        prefs.read_workspace(&f.root).unwrap();
        assert_eq!(f.json()["keybindings"], "vim");
    }
}

#[test]
fn links_out_of_the_workspace_are_neither_read_nor_written() {
    let f = Fixture::new();
    let outside = f.dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("workspace.json"), r#"{"keybindings":"vim"}"#).unwrap();
    std::os::unix::fs::symlink(&outside, f.root.join(".hibi")).unwrap();
    let mut prefs = f.load();
    assert!(prefs.read_workspace(&f.root).is_err());
    assert_eq!(prefs.workspace_prefs(&f.root).keys, None);
    assert!(f.edit(&mut prefs, |w| w.justfile_enabled = false).is_err());
    assert_eq!(
        fs::read_to_string(outside.join("workspace.json")).unwrap(),
        r#"{"keybindings":"vim"}"#
    );
}

#[test]
fn views_read_the_cache_and_a_change_keeps_outside_edits() {
    let f = Fixture::new();
    f.write(r#"{"keybindings":"vim"}"#);
    let mut prefs = f.load();
    prefs.read_workspace(&f.root).unwrap();

    f.write(r#"{"keybindings":"helix","fromGit":1}"#);
    let cached = |prefs: &Prefs| prefs.canonical_workspace_prefs(&f.root).unwrap().keys;
    assert_eq!(cached(&prefs), Some(Keybindings::Vim));
    f.edit(&mut prefs, |w| w.typst_display_math = true).unwrap();
    assert_eq!(cached(&prefs), Some(Keybindings::Helix));
    assert_eq!(
        f.json(),
        serde_json::json!({"keybindings": "helix", "fromGit": 1, "displayMath": "typst"})
    );
}
