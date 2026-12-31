//! `nix/options.json`: every setting `config.json` can state, for generating typed Nix options.
//! It is written from the settings table, so it can't fall behind. After changing a setting:
//!
//! ```sh
//! HIBI_WRITE_SCHEMA=1 cargo test --release -p hibi-native schema
//! ```

use std::path::Path;

use hibi_theme::{Appearance, colorscheme_groups};
use hibi_workspace::settings::{
    GENERAL, Kind, Setting, Values, WORKSPACE, WorkspacePrefs, table::HOTKEYS,
};
use serde_json::{Map, Value, json};

use crate::commands;

fn option(scope: &str, path: &[&str], setting: &Setting, default: Value) -> Value {
    let mut option = Map::from_iter([
        ("path".to_owned(), json!(path)),
        ("scope".to_owned(), scope.into()),
        ("default".to_owned(), default),
        ("description".to_owned(), setting.description.into()),
    ]);
    let mut put = |key: &str, value: Value| {
        option.insert(key.to_owned(), value);
    };
    match setting.kind {
        Kind::Bool => put("type", "bool".into()),
        Kind::Choice(values) => {
            put("type", "enum".into());
            put("values", json!(values));
        }
        Kind::OneOf(values) => {
            put("type", "enum".into());
            put("values", json!(values));
        }
        Kind::Range(low, high) => {
            put("type", "int".into());
            put("range", json!([low, high]));
        }
        Kind::Scheme(appearance) => {
            put("type", "enum".into());
            put("values", json!(schemes(appearance)));
        }
        Kind::Text => put("type", "str".into()),
        Kind::Path => put("type", "path".into()),
        Kind::Committer => {
            put("type", "str".into());
            put("format", "Name <email>".into());
        }
        Kind::Hotkeys => {
            put("type", "attrsOfStr".into());
            let ids: Vec<&str> = commands::all().iter().map(|command| command.id).collect();
            put("keys", json!(ids));
        }
    }
    Value::Object(option)
}

fn schemes(appearance: Appearance) -> Vec<&'static str> {
    colorscheme_groups(appearance)
        .into_iter()
        .flat_map(|(_, schemes)| schemes.into_iter().map(|scheme| scheme.id))
        .collect()
}

fn schema() -> String {
    let defaults = Values::default();
    let mut options: Vec<Value> = GENERAL
        .iter()
        // What Hibi remembers by itself isn't anyone's to state.
        .filter(|row| !row.setting.state)
        .map(|row| {
            let (group, name) = row.path();
            let default = row.write(&defaults);
            option("general", &[group, name], &row.setting, default)
        })
        .collect();
    options.push(option("general", &["hotkeys"], &HOTKEYS, json!({})));
    let unset = WorkspacePrefs::default().encode();
    for setting in WORKSPACE {
        let default = unset.iter().find(|(name, _)| *name == setting.key);
        let default = default.map_or(Value::Null, |(_, value)| value.clone());
        options.push(option("workspace", &[setting.key], setting, default));
    }
    let schema = json!({
        "about": "Written by `HIBI_WRITE_SCHEMA=1 cargo test --release -p hibi-native schema`. \
                  General options are at path in config.json; workspace options are under \
                  workspaces.<folder>. A null default means unset.",
        "options": options,
    });
    let mut text = serde_json::to_string_pretty(&schema).unwrap();
    text.push('\n');
    text
}

#[test]
fn the_schema_nix_options_come_from_is_current() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix/options.json");
    let now = schema();
    if std::env::var_os("HIBI_WRITE_SCHEMA").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &now).unwrap();
    }
    let kept = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(
        kept == now,
        "nix/options.json is out of date. Run \
         `HIBI_WRITE_SCHEMA=1 cargo test --release -p hibi-native schema`."
    );
}

#[test]
fn everything_in_the_schema_is_accepted_by_the_config_file() {
    let mut config = Map::new();
    for row in GENERAL.iter().filter(|row| !row.setting.state) {
        let (group, name) = row.path();
        let value = row.write(&Values::default());
        if value.is_null() {
            continue;
        }
        let group = config.entry(group).or_insert_with(|| json!({}));
        group[name] = value;
    }
    let path = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(path.path(), Value::Object(config).to_string()).unwrap();
    let read = crate::prefs::read_config(Some(path.path()), None);
    assert_eq!((read.broken, read.problems), (None, Vec::new()));
}
