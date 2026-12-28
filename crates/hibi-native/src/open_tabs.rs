//! Each workspace's open tabs, kept so that opening it again brings them back.
//!
//! They are saved in app data, one file per workspace, not in the workspace's `.hibi` folder:
//! what one person has open changes all the time and means nothing on another computer, so it
//! would only make noise in a synced or committed folder. A downloaded folder also can't choose
//! which files open. The cost is that renaming a workspace folder starts it afresh.
//!
//! The file is written when the tabs, their order, the one shown, splits or views change, and
//! again on quitting and on leaving the workspace. Expanded folders are saved along with those.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::panes::{Side, Split, View};
use crate::prefs::workspace_key;
use crate::session::{Origin, State, Tab};
use crate::tab_groups::Tint;

const VERSION: u64 = 1;
/// Past this much the file isn't one Hibi wrote.
const MAX_SIZE: u64 = 1024 * 1024;

/// What is compared to tell whether there is something new to write.
#[derive(Clone, PartialEq, Eq)]
struct Layout {
    root: PathBuf,
    /// Tabs that show a file, so new tabs and unsaved notes are left out.
    tabs: Vec<PathBuf>,
    active: Option<usize>,
    pinned: Vec<usize>,
    /// Positions in `tabs` in the order they were last used, the latest last.
    used: Vec<usize>,
    /// Pairs shown side by side, as positions in `tabs`, and the side in use.
    splits: Vec<([usize; 2], Side, u16)>,
    /// Each group's name, colour, whether it is folded, and the positions of its tabs.
    groups: Vec<(String, Tint, bool, Vec<usize>)>,
    views: [View; 2],
}

#[derive(Default)]
pub struct OpenTabs {
    /// Where the files are kept. Unset in tests and captures, which then keep nothing.
    folder: Option<PathBuf>,
    written: Option<Layout>,
    /// Restored tabs are waiting for the keyboard: at launch there is no window to give it in.
    pub focus: bool,
    /// Set from a restore until the tab changes: taking the keyboard doesn't scroll to the caret.
    pub as_left: bool,
    pub writer: crate::disk::Writer,
}

fn file_for(folder: &Path, root: &Path) -> PathBuf {
    let hash = Sha256::digest(workspace_key(root).as_bytes());
    let name: String = hash[..12].iter().map(|b| format!("{b:02x}")).collect();
    folder.join(format!("{name}.json"))
}

/// The most of a line kept to find it again.
const LINE: usize = 80;

/// `at`, moved back to a place in `text` that can hold a caret.
fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The start of the line `at` is on.
fn line_at(text: &str, at: usize) -> &str {
    let at = floor(text, at);
    let from = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let to = text[from..].find('\n').map_or(text.len(), |i| from + i);
    &text[from..floor(text, to.min(from + LINE))]
}

/// The start of the line beginning with `line` that is nearest to `near`.
fn find_line(text: &str, line: &str, near: usize) -> Option<usize> {
    text.match_indices(line)
        .map(|(at, _)| at)
        .filter(|&at| at == 0 || text.as_bytes()[at - 1] == b'\n')
        .min_by_key(|&at| at.abs_diff(near))
}

fn read(path: &Path) -> Option<Value> {
    let size = fs::metadata(path).ok()?.len();
    let text = (size <= MAX_SIZE).then(|| fs::read_to_string(path).ok())??;
    let value: Value = serde_json::from_str(&text).ok()?;
    (value["version"].as_u64() == Some(VERSION)).then_some(value)
}

impl State {
    pub fn use_open_tabs(&mut self, folder: PathBuf) {
        self.open_tabs.folder = Some(folder);
    }

    fn layout(&self) -> Option<Layout> {
        let root = self.workspace.as_ref()?.root.clone();
        let shown: Vec<(Tab, PathBuf)> = self
            .tabs
            .iter()
            .filter_map(|&tab| Some((tab, self.tab_path(tab)?)))
            .collect();
        let position = |tab: Tab| shown.iter().position(|(other, _)| *other == tab);
        let splits = self
            .panes
            .splits()
            .filter_map(|split| {
                let [left, right] = split.tabs;
                Some(([position(left)?, position(right)?], split.side, split.ratio))
            })
            .collect();
        let used = self
            .use_order()
            .iter()
            .filter_map(|&tab| shown.iter().position(|(other, _)| *other == tab))
            .collect();
        let pinned = shown
            .iter()
            .enumerate()
            .filter_map(|(i, (tab, _))| self.is_pinned(*tab).then_some(i))
            .collect();
        let groups = self
            .tab_groups()
            .into_iter()
            .map(|group| {
                let tabs = group.tabs.iter().filter_map(|&tab| position(tab)).collect();
                let look = &group.look;
                (look.name.clone(), look.tint, look.collapsed, tabs)
            })
            .filter(|(_, _, _, tabs): &(_, _, _, Vec<usize>)| !tabs.is_empty())
            .collect();
        Some(Layout {
            pinned,
            groups,
            active: self.active.and_then(position),
            tabs: shown.into_iter().map(|(_, path)| path).collect(),
            used,
            splits,
            views: self.panes.views(),
            root,
        })
    }

    /// Where each tab's note was left: the caret, the text of its line, and how far down each
    /// column was scrolled.
    fn places(&self) -> Vec<Value> {
        let shown = self
            .tabs
            .iter()
            .filter(|&&tab| self.tab_path(tab).is_some());
        shown
            .map(|&tab| match tab {
                Tab::Note(i) => {
                    let note = &self.notes[i];
                    let (anchor, focus) = (note.edit.anchor, note.edit.focus);
                    json!({
                        "caret": [anchor, focus],
                        "line": line_at(&note.edit.text, focus),
                        "scroll": note.scroll,
                    })
                }
                Tab::Blank(_) | Tab::Other(_) => Value::Null,
            })
            .collect()
    }

    /// Puts the caret and scroll of note `i` back. If the file changed elsewhere since, the caret
    /// follows its line.
    fn restore_place(&mut self, i: usize, place: &Value) {
        let note = &mut self.notes[i];
        let offset = |n: usize| place["caret"][n].as_u64().map(|at| at as usize);
        let (Some(anchor), Some(focus)) = (offset(0), offset(1)) else {
            return;
        };
        let text = &note.edit.text;
        let line = place["line"].as_str().unwrap_or("");
        let moved = !line.is_empty() && !line_at(text, focus).starts_with(line);
        let (anchor, focus) = match moved.then(|| find_line(text, line, focus)).flatten() {
            Some(found) => (found, found),
            None => (floor(text, anchor), floor(text, focus)),
        };
        note.edit.set_selection(anchor, focus);
        note.scroll = [0, 1].map(|n| place["scroll"][n].as_f64().unwrap_or(0.0).max(0.0) as f32);
    }

    /// Saves the open workspace's tabs if they changed, or whatever the case with `anyway`.
    pub fn remember_tabs(&mut self, anyway: bool) {
        if self.panes.resizing && self.panes.split.is_some() && !anyway {
            return;
        }
        let Some(folder) = &self.open_tabs.folder else {
            return;
        };
        let file = |root| file_for(folder, root);
        let Some(layout) = self.layout() else { return };
        if !anyway && self.open_tabs.written.as_ref() == Some(&layout) {
            return;
        }
        let path = file(&layout.root);
        let relative = |tab: &PathBuf| {
            let tab = tab.strip_prefix(&layout.root).unwrap_or(tab);
            tab.to_string_lossy().into_owned()
        };
        let splits: Vec<Value> = layout
            .splits
            .iter()
            .map(|&([left, right], side, ratio)| {
                json!({"left": left, "right": right, "onRight": side == Side::Right, "ratio": ratio})
            })
            .collect();
        let groups: Vec<Value> = layout
            .groups
            .iter()
            .map(|(name, tint, collapsed, tabs)| {
                json!({"name": name, "color": tint.id(), "collapsed": collapsed, "tabs": tabs})
            })
            .collect();
        let value = json!({
            "version": VERSION,
            "workspace": layout.root.to_string_lossy(),
            "tabs": layout.tabs.iter().map(relative).collect::<Vec<_>>(),
            "active": layout.active,
            "pinned": layout.pinned,
            "used": layout.used,
            "places": self.places(),
            "splits": splits,
            "groups": groups,
            "views": layout.views.map(View::id),
            "folders": self.expanded_folders(),
        });
        self.open_tabs.written = Some(layout);
        self.open_tabs
            .writer
            .run("Couldn’t remember the open tabs.".into(), move || {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                hibi_workspace::write_atomic(&path, &value.to_string())
            });
    }

    /// Before `next` replaces the open workspace: saves this one's tabs and puts them away. Tabs
    /// with unsaved text, and files outside the workspace, stay open.
    pub fn leave_workspace_tabs(&mut self, next: &Path) {
        if self.open_tabs.folder.is_none() {
            return;
        }
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            return;
        };
        let inside = |path: &Path| path.starts_with(&root) && !path.starts_with(next);
        if self.ui.prefs.autosave.enabled {
            for i in 0..self.notes.len() {
                if matches!(&self.notes[i].origin, Origin::File(path) if inside(path)) {
                    self.save_now(i);
                }
            }
        }
        self.remember_tabs(true);
        let leaving: Vec<Tab> = self
            .tabs
            .iter()
            .copied()
            .filter(|&tab| match tab {
                Tab::Blank(_) => true,
                Tab::Note(i) if self.notes[i].changed() => false,
                _ => self.tab_path(tab).is_some_and(|path| inside(&path)),
            })
            .collect();
        self.tabs.retain(|tab| !leaving.contains(tab));
        self.forget_pins(&leaving);
        if self.active.is_some_and(|tab| leaving.contains(&tab)) {
            self.active = self.tabs.first().copied();
        }
        self.settle_split();
        self.clear_picked();
        self.forget_closed();
    }

    /// Opens what the workspace had open. Files that are gone are left out.
    pub fn restore_tabs(&mut self) {
        let Some(folder) = &self.open_tabs.folder else {
            return;
        };
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            return;
        };
        // A write from leaving this workspace a moment ago has to land first.
        self.open_tabs.writer.flush();
        let Some(saved) = read(&file_for(folder, &root)) else {
            return;
        };
        let before = self.active;
        // A note still open keeps the caret it has now.
        let already = self.notes.len();
        let list = |key: &str| saved[key].as_array().cloned().unwrap_or_default();
        // Positions in the saved list, so a missing file doesn't move the others' places.
        let opened: Vec<Option<Tab>> = list("tabs")
            .iter()
            .map(|path| {
                // An absolute path replaces the root.
                let path = root.join(path.as_str()?);
                if !path.is_file() {
                    return None;
                }
                self.active = None;
                match self.open_file(&path) {
                    Ok(()) => self.active,
                    Err(err) => {
                        eprintln!("Hibi: Couldn’t reopen {}. {err}", path.display());
                        None
                    }
                }
            })
            .collect();
        let at = |value: &Value| {
            let position = usize::try_from(value.as_u64()?).ok()?;
            opened.get(position).copied().flatten()
        };
        let pairs = list("splits");
        let splits = pairs.iter().filter_map(|split| {
            Some(Split {
                tabs: [at(&split["left"])?, at(&split["right"])?],
                ratio: split["ratio"]
                    .as_u64()
                    .filter(|v| (1..1000).contains(v))
                    .map_or(500, |v| v as u16),
                side: if split["onRight"].as_bool()? {
                    Side::Right
                } else {
                    Side::Left
                },
            })
        });
        let splits: Vec<Split> = splits.collect();
        for (tab, place) in opened.iter().zip(&list("places")) {
            if let Some(Tab::Note(i)) = *tab
                && i >= already
            {
                self.restore_place(i, place);
            }
        }
        let pinned: Vec<Tab> = list("pinned").iter().filter_map(at).collect();
        self.set_pinned(&pinned, true);
        for group in list("groups") {
            let tabs = group["tabs"].as_array().into_iter().flatten();
            let tabs: Vec<Tab> = tabs.filter_map(at).collect();
            let name = group["name"].as_str().unwrap_or_default().to_owned();
            let tint = group["color"].as_str().and_then(Tint::from_id);
            let collapsed = group["collapsed"].as_bool().unwrap_or(false);
            self.add_group(name, tint.unwrap_or_default(), collapsed, &tabs);
        }
        let used: Vec<Tab> = list("used").iter().filter_map(at).collect();
        self.restore_use_order(&used);
        let views = [0, 1].map(|i| saved["views"][i].as_str().and_then(View::from_id));
        self.panes.restore(views, splits);
        self.active = at(&saved["active"])
            .or_else(|| opened.iter().copied().flatten().next())
            .or(before)
            .or_else(|| self.tabs.first().copied());
        self.settle_split();
        if let Some(ws) = &mut self.workspace {
            for folder in list("folders").iter().filter_map(Value::as_str) {
                if ws.tree.contains(folder) {
                    ws.tree.set_expanded(folder, true);
                }
            }
        }
        self.open_tabs.written = self.layout();
        self.open_tabs.focus = self.active_note().is_some();
        self.open_tabs.as_left = self.open_tabs.focus;
    }
}
