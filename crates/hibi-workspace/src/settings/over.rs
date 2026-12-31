//! A change made in Settings over a value `config.json` states. The last word wins: the change
//! applies while the file still says what it said then. When the file says something else, it
//! has spoken since, and the change is dropped. When the file stops saying anything, the change
//! stays as an ordinary choice.
//!
//! Each is kept in `preferences.json` under `overConfig`, beside the file value it was made
//! over, so what was chosen before the file said anything stays underneath.

use serde_json::{Value, json};

/// The object of `preferences.json` that holds them.
pub(super) const OVER: &str = "overConfig";

/// What to remember of choosing `yours` while the file says `config`.
pub(super) fn record(config: &Value, yours: &Value) -> Value {
    json!({ "config": config, "yours": yours })
}

/// The chosen value, `Null` for the default, while `record` still applies over `config`.
pub(super) fn applies<'a>(record: Option<&'a Value>, config: Option<&Value>) -> Option<&'a Value> {
    let record = record?;
    let over = record.get("config")?;
    config
        .is_none_or(|config| config == over)
        .then(|| record.get("yours"))
        .flatten()
}

/// What is left to do with a record now that the file says `config`.
#[derive(Debug, PartialEq)]
pub(super) enum Fate {
    Stays,
    /// The file has spoken since.
    Dropped,
    /// The file no longer says anything, so this is an ordinary choice.
    Chosen(Value),
}

/// `doubtful` when the file wasn't understood whole, so its silence means nothing.
pub(super) fn fate(record: &Value, config: Option<&Value>, doubtful: bool) -> Fate {
    match config {
        Some(config) if record.get("config") == Some(config) => Fate::Stays,
        Some(_) => Fate::Dropped,
        None if doubtful => Fate::Stays,
        None => Fate::Chosen(record.get("yours").cloned().unwrap_or(Value::Null)),
    }
}

/// A setting where Settings and the config file differ.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// A general setting's key.
    General(&'static str),
    /// A command's id.
    Hotkey(String),
    /// A workspace's folder and the setting's name.
    Workspace(String, &'static str),
}

/// What Settings has and what the config file says. `Null` is the default, or for a shortcut
/// the command's default.
#[derive(Clone, Debug, PartialEq)]
pub struct Difference {
    pub place: Place,
    pub yours: Value,
    pub config: Value,
}
