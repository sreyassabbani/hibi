//! `hibi-native open`: the tabs to start with, named on the command line by a person or an agent.
//! Every name is resolved before a window shows, so a mistake is an error and not a wrong note.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::links::Paths;
use crate::session::{State, Tab};

pub const USAGE: &str = "\
usage: hibi-native open [-w FOLDER] [--add] [--show NOTE] [--background] [--check] NOTE...

Opens the notes as tabs, in the Hibi that is running or in a new one.

  NOTE           a path, or a note's name as its tab shows it (\"Reading list\", \"2026/12/22\")
  -w, --workspace FOLDER   the workspace to open them in (default: the last one)
  --add          keep the tabs already there, instead of showing only these
  --show NOTE    which of them to show (default: the first)
  --background   don't bring Hibi forward
  --check        print the files the names stand for, and don't open anything";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub workspace: Option<PathBuf>,
    pub names: Vec<String>,
    pub show: Option<String>,
    pub add: bool,
    pub check: bool,
    pub background: bool,
}

/// The files a request stands for, and which to show.
#[derive(Debug, PartialEq, Eq)]
pub struct Resolved {
    pub paths: Vec<PathBuf>,
    pub show: usize,
}

/// Reads the arguments after the program's name. `None` if they don't ask to open anything.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<Request>, String> {
    let mut args = args.into_iter();
    if args.next().is_none_or(|first| first != "open") {
        return Ok(None);
    }
    let mut request = Request::default();
    let text = |arg: OsString| {
        arg.into_string()
            .map_err(|arg| format!("{arg:?} is not valid UTF-8"))
    };
    while let Some(arg) = args.next() {
        let arg = text(arg)?;
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            // The rest belongs to the app's own flags, such as --snap.
            "--" => break,
            "-w" | "--workspace" => request.workspace = Some(value()?.into()),
            "--show" => request.show = Some(text(value()?)?),
            "--add" => request.add = true,
            "--check" => request.check = true,
            "--background" => request.background = true,
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag}")),
            _ => request.names.push(arg),
        }
    }
    if request.names.is_empty() {
        return Err("name at least one note".into());
    }
    Ok(Some(request))
}

/// The file `name` stands for: in the workspace by path, then from `cwd`, then by its name.
fn find(
    root: Option<&Path>,
    files: &Paths,
    listed: &[String],
    name: &str,
    cwd: &Path,
) -> Result<PathBuf, String> {
    let with_md = format!("{name}.md");
    let direct = root
        .into_iter()
        .flat_map(|root| [root.join(name), root.join(&with_md)])
        .chain([cwd.join(name)])
        .find(|path| path.is_file());
    let named = || {
        root.zip(files.wiki("", name).filter(|rel| !rel.is_empty()))
            .map(|(root, rel)| root.join(rel))
    };
    if let Some(path) = direct.or_else(named) {
        return path.canonicalize().map_err(|err| format!("{name}: {err}"));
    }
    let leaf = |path: &str| {
        let leaf = path.rsplit('/').next().unwrap_or(path).to_lowercase();
        leaf.strip_suffix(".md").map_or(leaf.clone(), str::to_owned)
    };
    let wanted = leaf(name);
    let alike: Vec<&str> = listed
        .iter()
        .filter(|rel| leaf(rel) == wanted)
        .map(String::as_str)
        .collect();
    Err(match alike.as_slice() {
        [] => format!("{name}: no such note"),
        many => format!("{name}: could be any of {}", many.join(", ")),
    })
}

/// Every file of `request`, or every name that doesn't stand for one.
pub fn resolve(s: &State, request: &Request, cwd: &Path) -> Result<Resolved, String> {
    let root = s.workspace.as_ref().map(|ws| ws.root.as_path());
    resolve_in(root, &s.listed_files(), request, cwd)
}

/// The same for a folder that needn't be the one open, given the files it lists.
pub fn resolve_in(
    root: Option<&Path>,
    listed: &[String],
    request: &Request,
    cwd: &Path,
) -> Result<Resolved, String> {
    let files = Paths::new(listed.to_vec());
    let (mut paths, mut wrong) = (Vec::new(), Vec::new());
    for name in &request.names {
        match find(root, &files, listed, name, cwd) {
            Ok(path) if !paths.contains(&path) => paths.push(path),
            Ok(_) => {}
            Err(err) => wrong.push(err),
        }
    }
    let mut show = 0;
    if let Some(name) = &request.show {
        match find(root, &files, listed, name, cwd) {
            Ok(path) => match paths.iter().position(|other| *other == path) {
                Some(at) => show = at,
                None => wrong.push(format!("--show {name}: not one of the notes to open")),
            },
            Err(err) => wrong.push(err),
        }
    }
    if wrong.is_empty() {
        Ok(Resolved { paths, show })
    } else {
        Err(wrong.join("\n"))
    }
}

impl State {
    /// Puts the tabs of a request on screen, before the window shows. Without `add`, the other
    /// tabs make way as one close, so Reopen Closed Tab brings back what was there.
    pub fn check_limit(&self, resolved: &Resolved) -> Result<(), String> {
        let limit = self.ui.prefs.editor.tab_limit as usize;
        if limit > 0 && resolved.paths.len() > limit {
            return Err(format!(
                "{} notes are more than your tab limit of {limit}",
                resolved.paths.len()
            ));
        }
        Ok(())
    }

    pub fn open_request(&mut self, resolved: &Resolved, add: bool) -> Result<(), String> {
        self.check_limit(resolved)?;
        let (opened, failed) = self.open_together(&resolved.paths);
        if !failed.is_empty() {
            return Err(failed.join("\n"));
        }
        let shown = resolved.paths.get(resolved.show);
        let shown = opened
            .iter()
            .copied()
            .find(|&tab| self.tab_path(tab).as_ref() == shown);
        if !add {
            let mut others = self.others_than(&opened);
            // A new tab holds nothing.
            others.extend(self.tabs.iter().filter(|t| matches!(t, Tab::Blank(_))));
            self.take_tabs(&others);
        }
        self.active = shown.or(opened.first().copied());
        if let Some(tab) = self.active {
            self.touch_tab(tab);
        }
        self.settle_split();
        self.trim_tabs();
        self.open_tabs.focus = self.active_note().is_some();
        self.open_tabs.as_left = self.open_tabs.focus;
        Ok(())
    }
}
