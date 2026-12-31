//! GitHub's own program, `gh`, for making a repository. Only two things are asked of it:
//! whether someone is signed in, and to make a private repository. It is never given a token
//! and nothing it prints is kept.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use super::address::redacted;
use super::process::{self, Scratch};
use super::{Cancel, repo};

const LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhState {
    SignedIn,
    /// Not signed in, or what it holds is no longer accepted.
    SignedOut,
    Offline,
    /// It couldn't be run or didn't answer.
    Broken,
}

/// Why no repository was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateFailure {
    /// The name isn't one GitHub takes.
    BadName,
    /// The account or organisation already has one of that name.
    Taken,
    /// There is no such organisation, or it doesn't let this account create there.
    NotAllowed(String),
    SignedOut,
    Offline,
    TimedOut,
    Cancelled,
    Other(String),
}

/// A repository name for a folder called `folder`, as GitHub would write it.
pub fn suggested_name(folder: &str) -> String {
    let mut name = String::new();
    for c in folder.chars() {
        if c.is_ascii_alphanumeric() || "_.".contains(c) {
            name.push(c);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name.trim_matches(['-', '.']);
    if name.is_empty() {
        "notes".to_owned()
    } else {
        name.chars().take(100).collect()
    }
}

/// `name` or `organisation/name`.
fn is_name(name: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && !part.starts_with('-')
            && part != "."
            && part != ".."
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    let parts: Vec<&str> = name.split('/').collect();
    matches!(parts.len(), 1 | 2) && parts.iter().all(|p| part(p))
}

/// The `gh` at a path, with the variables a test adds.
#[derive(Clone, Debug)]
pub struct Gh {
    program: PathBuf,
    env: Vec<(OsString, OsString)>,
}

impl Gh {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            env: Vec::new(),
        }
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// What it printed, if it succeeded, and otherwise what it said.
    fn run(&self, args: &[&str], cancel: &Cancel) -> Result<String, CreateFailure> {
        let other = |err: std::io::Error| CreateFailure::Other(err.to_string());
        let scratch = Scratch::new().map_err(other)?;
        let mut command = Command::new(&self.program);
        repo::quiet_env(&mut command);
        command
            // Outside any repository, so none says which account or host is meant.
            .current_dir(std::env::temp_dir())
            .env("GH_HOST", "github.com")
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .args(args);
        let out = process::run(command, None, LIMIT, Some(cancel), &scratch).map_err(other)?;
        if out.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        if out.cancelled {
            return Err(CreateFailure::Cancelled);
        }
        if out.timed_out() {
            return Err(CreateFailure::TimedOut);
        }
        Err(CreateFailure::Other(format!(
            "{}\n{}",
            out.stderr.trim(),
            String::from_utf8_lossy(&out.stdout).trim()
        )))
    }

    pub fn state(&self, cancel: &Cancel) -> GhState {
        match self.run(&["auth", "status", "--hostname", "github.com"], cancel) {
            Ok(_) => GhState::SignedIn,
            Err(CreateFailure::Other(said)) if offline(&said) => GhState::Offline,
            Err(CreateFailure::Other(said)) if signed_out(&said) => GhState::SignedOut,
            Err(_) => GhState::Broken,
        }
    }

    /// Makes a private repository and returns its web address.
    pub fn create(&self, name: &str, cancel: &Cancel) -> Result<String, CreateFailure> {
        let name = name.trim();
        if !is_name(name) {
            return Err(CreateFailure::BadName);
        }
        let said = match self.run(&["repo", "create", name, "--private"], cancel) {
            Ok(said) => said,
            Err(CreateFailure::Other(said)) => return Err(failure(&said, name)),
            Err(why) => return Err(why),
        };
        said.split_whitespace()
            .find(|word| word.starts_with("https://github.com/"))
            .map(str::to_owned)
            .ok_or_else(|| CreateFailure::Other("gh didn’t say where it is.".to_owned()))
    }
}

fn offline(said: &str) -> bool {
    let lower = said.to_lowercase();
    [
        "error connecting",
        "could not resolve",
        "no such host",
        "dial tcp",
        "network is unreachable",
        "connection refused",
        "timeout",
        "check your internet",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn signed_out(said: &str) -> bool {
    let lower = said.to_lowercase();
    [
        "not logged in",
        "gh auth login",
        "gh auth refresh",
        "http 401",
        "bad credentials",
        "token in",
        "failed to log in",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn failure(said: &str, name: &str) -> CreateFailure {
    let lower = said.to_lowercase();
    let owner = name.split_once('/').map(|(owner, _)| owner.to_owned());
    if lower.contains("already exists") {
        CreateFailure::Taken
    } else if offline(said) {
        CreateFailure::Offline
    } else if signed_out(said) {
        CreateFailure::SignedOut
    } else if let Some(owner) = owner.filter(|_| {
        [
            "permission",
            "could not resolve to",
            "not a member",
            "http 404",
            "http 403",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    }) {
        CreateFailure::NotAllowed(owner)
    } else {
        let line = said.lines().map(str::trim).find(|line| !line.is_empty());
        let line = redacted(line.unwrap_or("gh failed."));
        CreateFailure::Other(line.chars().take(200).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_failures() {
        assert_eq!(suggested_name("My Notes (2026)"), "My-Notes-2026");
        assert_eq!(suggested_name("日記"), "notes");
        assert!(is_name("notes") && is_name("org/notes.v2"));
        for bad in ["", "-x", "a/b/c", "a b", "..", "org/"] {
            assert!(!is_name(bad), "{bad}");
        }
        assert_eq!(
            failure(
                "GraphQL: Name already exists on this account (createRepository)",
                "n"
            ),
            CreateFailure::Taken
        );
        assert_eq!(
            failure("error connecting to api.github.com", "n"),
            CreateFailure::Offline
        );
        assert_eq!(
            failure(
                "GraphQL: you do not have the correct permissions to execute `CreateRepository`",
                "org/n"
            ),
            CreateFailure::NotAllowed("org".into())
        );
    }
}
