//! Optional per-workspace `justfile` detection and recipe runner.
//!
//! `typst watch` handles live previews of unsaved buffers. A workspace's `justfile` covers
//! project-level actions (building all homeworks, exporting final PDFs, cleaning artifacts) without
//! altering the repository.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use hibi_workspace::tools;
use rune::Waker;

use crate::prefs::WorkspacePrefs;
use crate::session::{Origin, State};

const NAMES: [&str; 3] = ["justfile", "Justfile", ".justfile"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Build,
    Export,
    Clean,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Export => "Export PDF",
            Self::Clean => "Clean",
        }
    }

    /// The recipe chosen for this action, or else the one named after it.
    pub fn settled(self, prefs: &WorkspacePrefs, recipes: &[String]) -> Option<String> {
        let name = match self {
            Self::Build => "build",
            Self::Export => "export",
            Self::Clean => "clean",
        };
        self.recipe(prefs)
            .map(str::to_owned)
            .or_else(|| recipes.iter().find(|r| *r == name).cloned())
    }

    pub fn recipe(self, prefs: &WorkspacePrefs) -> Option<&str> {
        match self {
            Self::Build => prefs.build_recipe.as_deref(),
            Self::Export => prefs.export_recipe.as_deref(),
            Self::Clean => prefs.clean_recipe.as_deref(),
        }
    }
}

/// Finds a `justfile` at the root of `workspace`.
pub fn find(root: &Path) -> Option<PathBuf> {
    NAMES
        .iter()
        .map(|name| root.join(name))
        .find(|path| path.is_file())
}

/// Reads recipe names from `root`'s `justfile` without executing anything.
pub fn recipes(root: &Path) -> Vec<String> {
    let Some(path) = find(root) else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_recipes(&text)
}

/// Lightweight parser for top-level justfile recipe headers (`name [args...]:`).
pub fn parse_recipes(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with([' ', '\t', '#']) {
            continue;
        }
        // Skip variable assignments (`foo := ...`), settings (`set ...`), aliases, exports, imports.
        let Some((head, _)) = line.trim_start_matches('@').split_once(':') else {
            continue;
        };
        if head.contains('=') || line.contains(":=") {
            continue;
        }
        let Some(name) = head.split_whitespace().next() else {
            continue;
        };
        if matches!(
            name,
            "set" | "alias" | "export" | "import" | "mod" | "default"
        ) {
            continue;
        }
        let valid = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
        if valid && !out.iter().any(|existing| existing == name) {
            out.push(name.to_owned());
        }
    }
    out
}

/// Whether `recipe` accepts at least one positional argument (such as `typc source:`).
pub fn takes_arg(root: &Path, recipe: &str) -> bool {
    let Some(path) = find(root) else {
        return false;
    };
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    text.lines().any(|line| {
        if line.starts_with([' ', '\t', '#']) {
            return false;
        }
        let Some((head, _)) = line.trim_start_matches('@').split_once(':') else {
            return false;
        };
        let mut parts = head.split_whitespace();
        parts.next() == Some(recipe) && parts.next().is_some()
    })
}

/// Result of a background `just` command.
pub struct Outcome {
    pub recipe: String,
    pub result: Result<String, String>,
}

#[derive(Default)]
pub struct Runner {
    pub running: Option<String>,
    pub last: Option<(String, Result<String, String>)>,
    receiver: Option<Receiver<Outcome>>,
    waker: Option<Waker>,
}

impl Runner {
    pub fn attach_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.receiver else {
            return false;
        };
        let Ok(outcome) = rx.try_recv() else {
            return false;
        };
        self.running = None;
        self.receiver = None;
        self.last = Some((outcome.recipe, outcome.result));
        true
    }
}

/// Runs a configured `justfile` recipe for `action` on the active workspace in the background.
pub fn run(s: &mut State, action: Action, tx: &mut rune::Tx) {
    let Some(root) = s.workspace.as_ref().map(|ws| ws.root.clone()) else {
        s.error = Some("Open a workspace first to run a justfile recipe.".into());
        return;
    };
    let prefs = s.ui.prefs.workspace_prefs(&root);
    if !prefs.justfile_enabled || find(&root).is_none() {
        s.error = Some("No justfile is configured for this workspace.".into());
        return;
    }
    // Ask where the person already is, instead of sending them to Settings.
    let Some(recipe) = action.settled(&prefs, &recipes(&root)) else {
        crate::palette::open(s, crate::palette::Mode::Recipe(action), tx);
        return;
    };
    run_recipe(s, root, recipe);
}

pub fn run_recipe(s: &mut State, root: PathBuf, recipe: String) {
    if s.just.running.is_some() {
        s.error = Some("A workspace recipe is already running.".into());
        return;
    }
    let Some(justfile) = find(&root).filter(|_| recipes(&root).contains(&recipe)) else {
        s.error = Some("The configured recipe is no longer in this workspace’s justfile.".into());
        return;
    };
    let arg = takes_arg(&root, &recipe)
        .then(|| {
            s.active_note().and_then(|i| match &s.notes[i].origin {
                Origin::File(path) => path
                    .parent()
                    .and_then(|dir| dir.strip_prefix(&root).ok())
                    .map(|rel| rel.to_string_lossy().into_owned())
                    .filter(|rel| !rel.is_empty()),
                _ => None,
            })
        })
        .flatten();

    let Some(tool) = tools::find("just", None, Some(&root), Some(&root)) else {
        s.error = Some("Couldn’t find `just` on this computer.".into());
        return;
    };
    let (tx, rx) = mpsc::channel();
    let waker = s.just.waker.clone();
    let name = recipe.clone();
    s.just.running = Some(recipe.clone());
    s.just.last = None;
    s.just.receiver = Some(rx);
    std::thread::spawn(move || {
        let mut cmd = Command::new(tool.path);
        cmd.arg("--justfile").arg(justfile).arg("--").arg(&name);
        if let Some(arg) = arg {
            cmd.arg(arg);
        }
        let result = (|| {
            let (mut reader, writer) = std::io::pipe()?;
            cmd.current_dir(&root)
                .stdin(Stdio::null())
                .stdout(Stdio::from(writer.try_clone()?))
                .stderr(Stdio::from(writer));
            let child = cmd.spawn();
            drop(cmd);
            let mut child = child?;
            let mut output = Vec::new();
            let _ = reader.by_ref().take(8192).read_to_end(&mut output);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
            Ok::<_, std::io::Error>((child.wait()?, output))
        })()
        .map_err(|err| format!("Couldn’t run just {name}. {err}"))
        .and_then(|(status, output)| {
            let text = String::from_utf8_lossy(&output).trim().to_owned();
            if status.success() {
                Ok(text)
            } else {
                Err(if text.is_empty() {
                    format!("just {name} exited with {status}.")
                } else {
                    text
                })
            }
        });
        let _ = tx.send(Outcome {
            recipe: name,
            result,
        });
        if let Some(wake) = waker {
            wake();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_math_3012_style_justfile_recipes() {
        let sample = r#"
set shell := ["bash", "-cu"]

project_root := `git rev-parse --show-toplevel`

default:
    @just --list

# Compile a Typst source once.
typc source:
    typst compile "{{ source }}/main.typ"

# Compile every homework source in the repository.
build:
    echo build

clean:
    echo clean
"#;
        assert_eq!(parse_recipes(sample), vec!["typc", "build", "clean"]);
    }
}
