//! Tabs as links. A set of tabs saves as an ordinary note that links to each, so a set is
//! something you can name, edit, sync and read anywhere, and any note of links opens as a set.

use std::path::{Path, PathBuf};

use crate::export::Chosen;
use crate::links::Paths;
use crate::note_index::{Reference, references};
use crate::session::{Origin, State, Tab};
use crate::workspace::relative;

/// The most notes one note opens, so an index of everything doesn't open everything.
const OPEN_LIMIT: usize = 50;
const SET_NAME: &str = "Tab set.md";

fn without_md(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        name.rsplit_once('.').map_or(name, |(stem, _)| stem)
    } else {
        name
    }
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

impl State {
    /// The selection, or every tab without one.
    pub fn tabs_to_link(&self) -> Vec<Tab> {
        let picked = self.picked_tabs();
        if picked.is_empty() {
            self.tabs.clone()
        } else {
            picked
        }
    }

    /// `[[name]]` for a file of the workspace, with its folders when the name alone is shared.
    fn wikilink(&self, rel: &str, files: &[String]) -> String {
        let name = without_md(file_name(rel));
        let shared = files
            .iter()
            .filter(|other| without_md(file_name(other)).eq_ignore_ascii_case(name))
            .nth(1)
            .is_some();
        format!("[[{}]]", if shared { without_md(rel) } else { name })
    }

    /// The links to `tabs`, one a line. A file outside the workspace has none, and a note that
    /// has no file is linked by its title.
    fn links_to(&self, tabs: &[Tab]) -> Vec<String> {
        let files = self.listed_files();
        let root = self.workspace.as_ref().map(|ws| ws.root.as_path());
        tabs.iter()
            .filter_map(|&tab| match self.tab_path(tab) {
                Some(path) => Some(self.wikilink(&relative(root?, &path)?, &files)),
                None => match tab {
                    Tab::Note(i) => Some(format!("[[{}]]", without_md(&self.notes[i].title))),
                    Tab::Blank(_) | Tab::Other(_) => None,
                },
            })
            .collect()
    }

    /// What Copy as wikilinks puts on the clipboard: one link bare, several as a list.
    pub fn wikilinks(&self, tabs: &[Tab]) -> Option<String> {
        match self.links_to(tabs).as_slice() {
            [] => None,
            [link] => Some(link.clone()),
            links => Some(links.iter().map(|link| format!("- {link}\n")).collect()),
        }
    }

    pub fn entry_wikilinks(&self, entries: &[String]) -> Option<String> {
        let files = self.listed_files();
        let links: Vec<String> = entries
            .iter()
            .filter(|rel| !self.is_folder(rel))
            .map(|rel| self.wikilink(rel, &files))
            .collect();
        match links.as_slice() {
            [] => None,
            [link] => Some(link.clone()),
            links => Some(links.iter().map(|link| format!("- {link}\n")).collect()),
        }
    }

    pub fn copy_wikilinks(&mut self, tx: &mut rune::Tx) {
        let mut tabs = self.picked_tabs();
        if tabs.is_empty() {
            tabs.extend(self.active);
        }
        match self.wikilinks(&tabs) {
            Some(text) => tx.copy(text),
            None => self.error = Some("There is nothing to link to.".into()),
        }
    }

    /// Writes links to the selected tabs, or all of them, as a new note, and asks for its name.
    pub fn save_tabs_as_note(&mut self, tx: &mut rune::Tx) {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            self.error = Some("Open a workspace to save tabs as a note.".into());
            return;
        };
        let links = self.links_to(&self.tabs_to_link());
        if links.is_empty() {
            self.error = Some("There are no tabs to save.".into());
            return;
        }
        let text: String = links.iter().map(|link| format!("- {link}\n")).collect();
        let written = hibi_workspace::ops::create_file(&root, "", SET_NAME).and_then(|rel| {
            hibi_workspace::write_atomic(&root.join(&rel), &text)?;
            Ok(rel)
        });
        match written {
            Ok(rel) => {
                self.rescan();
                self.open_workspace_file(&rel, tx);
                self.begin_rename(&rel, tx);
            }
            Err(err) => self.error = Some(format!("Couldn’t save the tabs. {err}")),
        }
    }

    /// The workspace files note `i` links to, in the order it does. With text selected, only the
    /// links in it, so one note can hold a set under each heading.
    pub fn note_links(&self, i: usize) -> Vec<String> {
        let Some(ws) = &self.workspace else {
            return Vec::new();
        };
        let note = &self.notes[i];
        let from = match &note.origin {
            Origin::File(path) => relative(&ws.root, path).unwrap_or_default(),
            Origin::Sample | Origin::Draft => String::new(),
        };
        let selected = note.edit.anchor.min(note.edit.focus)..note.edit.anchor.max(note.edit.focus);
        let source = if selected.is_empty() {
            &note.edit.text
        } else {
            &note.edit.text[selected]
        };
        self.links_in(&from, source)
    }

    /// The same for a file in the tree, open or not.
    pub fn entry_links(&self, rel: &str) -> Vec<String> {
        let Some(path) = self.workspace.as_ref().map(|ws| ws.root.join(rel)) else {
            return Vec::new();
        };
        match self.loaded(&path) {
            Some(i) => self.links_in(rel, &self.notes[i].edit.text),
            None => std::fs::read_to_string(path)
                .map(|source| self.links_in(rel, &source))
                .unwrap_or_default(),
        }
    }

    fn loaded(&self, path: &Path) -> Option<usize> {
        self.notes
            .iter()
            .position(|note| matches!(&note.origin, Origin::File(p) if p == path))
    }

    fn links_in(&self, from: &str, source: &str) -> Vec<String> {
        let nodes = self.parser.parse(source).unwrap_or_default();
        let paths = Paths::new(self.listed_files());
        let mut found: Vec<String> = Vec::new();
        for reference in references(source, &nodes) {
            let rel = match &reference {
                Reference::Wiki(target) => paths.wiki(from, target.split('|').next().unwrap_or("")),
                Reference::Local(href) => paths.local(from, href),
                Reference::Day(_) => None,
            };
            if let Some(rel) = rel.filter(|&rel| rel != from && !found.iter().any(|f| f == rel)) {
                found.push(rel.to_owned());
            }
        }
        found
    }

    /// Opens the set of files a note links to. With `instead`, the other tabs make way: pinned ones and
    /// unsaved text stay, and Reopen Closed Tab brings the rest back.
    pub fn open_linked(&mut self, mut files: Vec<String>, instead: bool, tx: &mut rune::Tx) {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            self.error = Some("Open a workspace to open a note’s links.".into());
            return;
        };
        if files.is_empty() {
            self.error = Some("No notes are linked here.".into());
            return;
        }
        let more = files.len().saturating_sub(OPEN_LIMIT);
        files.truncate(OPEN_LIMIT);
        let paths: Vec<PathBuf> = files.iter().map(|rel| root.join(rel)).collect();
        if instead {
            let wanted = |path: &Path| paths.iter().any(|other| other == path);
            let others: Vec<Tab> = self
                .unpinned(&self.tabs)
                .into_iter()
                .filter(|&tab| !matches!(tab, Tab::Note(i) if self.notes[i].changed()))
                .filter(|&tab| !self.tab_path(tab).is_some_and(|path| wanted(&path)))
                .collect();
            self.close_tabs(&others, tx);
        }
        let mut opened = Vec::new();
        for path in &paths {
            self.active = None;
            if let Err(err) = self.open_file(path) {
                self.error = Some(format!("Couldn’t open {}. {err}", path.display()));
            } else if let Some(tab) = self.active {
                opened.push(tab);
            }
        }
        // Together and in the note's order, after what stayed.
        self.tabs.retain(|tab| !opened.contains(tab));
        self.tabs.extend(&opened);
        self.order_pinned();
        self.active = opened.first().or(self.tabs.first()).copied();
        self.focus_active(tx);
        if more > 0 {
            self.error = Some(format!(
                "Opened the first {OPEN_LIMIT}. {more} more are linked."
            ));
        }
    }

    pub fn chosen_tabs(&self, tabs: &[Tab]) -> Vec<Chosen> {
        tabs.iter()
            .filter_map(|&tab| match tab {
                Tab::Note(i) => Some(Chosen {
                    name: self.notes[i].title.clone(),
                    path: self.tab_path(tab),
                    open: Some(i),
                }),
                Tab::Other(_) => self.tab_path(tab).map(|path| self.chosen_file(path)),
                Tab::Blank(_) => None,
            })
            .collect()
    }

    pub fn chosen_entries(&self, entries: &[String]) -> Vec<Chosen> {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            return Vec::new();
        };
        entries
            .iter()
            .filter(|rel| !self.is_folder(rel))
            .map(|rel| self.chosen_file(root.join(rel)))
            .collect()
    }

    fn chosen_file(&self, path: PathBuf) -> Chosen {
        Chosen {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            open: self.loaded(&path),
            path: Some(path),
        }
    }
}
