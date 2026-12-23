//! Tabs as links. A set of tabs saves as an ordinary note that links to each, so a set is
//! something you can name, edit, sync and read anywhere, and any note of links opens as a set.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::export::Chosen;
use crate::note_index::{Reference, descendants, find, references};
use crate::session::{Origin, State, Tab};
use crate::workspace::relative;

/// The most notes one note opens, so an index of everything doesn't open everything.
const OPEN_LIMIT: usize = 50;
const SET_NAME: &str = "Tab set.md";

fn unlinked(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("Left out 1 tab with no file in this workspace.".into()),
        n => Some(format!("Left out {n} tabs with no file in this workspace.")),
    }
}

fn without_md(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        name.rsplit_once('.').map_or(name, |(stem, _)| stem)
    } else {
        name
    }
}

fn markdown_link(rel: &str) -> String {
    let name = without_md(file_name(rel))
        .replace('[', "\\[")
        .replace(']', "\\]");
    let path = rel
        .replace('%', "%25")
        .replace('#', "%23")
        .replace('?', "%3F")
        .replace('<', "%3C")
        .replace('>', "%3E");
    format!("[{name}](</{path}>)")
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// A file's name as a wikilink compares it, whatever its case.
fn link_name(rel: &str) -> String {
    without_md(file_name(rel)).to_ascii_lowercase()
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

    /// `[[name]]` for a file of the workspace, with its folders when the name alone is shared. A
    /// name that a wikilink would cut short is written as a Markdown link.
    /// `shared` counts the workspace's files by [`link_name`].
    fn wikilink(&self, rel: &str, shared: &HashMap<String, usize>) -> String {
        if rel.contains(['#', '|', '[', ']']) {
            return markdown_link(rel);
        }
        let name = without_md(file_name(rel));
        let shared = shared.get(&link_name(rel)).is_some_and(|&files| files > 1);
        format!("[[{}]]", if shared { without_md(rel) } else { name })
    }

    /// How many workspace files have each of the names that `rels` have. One pass over the
    /// files, however many links are asked for.
    fn shared_names<'a>(&self, rels: impl Iterator<Item = &'a str>) -> HashMap<String, usize> {
        let mut names: HashMap<String, usize> = rels.map(|rel| (link_name(rel), 0)).collect();
        for file in self.listed_files() {
            if let Some(count) = names.get_mut(&link_name(&file)) {
                *count += 1;
            }
        }
        names
    }

    /// The links to `tabs`, and how many of them can't be linked: a file outside the workspace,
    /// or a note never saved. Without a workspace, notes are linked by their titles.
    fn links_to(&self, tabs: &[Tab]) -> (Vec<String>, usize) {
        let root = self.workspace.as_ref().map(|ws| ws.root.as_path());
        let targets: Vec<(Tab, Option<String>)> = tabs
            .iter()
            .filter(|tab| !matches!(tab, Tab::Blank(_)))
            .map(|&tab| {
                let path = self.tab_path(tab);
                (tab, path.zip(root).and_then(|(p, root)| relative(root, &p)))
            })
            .collect();
        let shared = self.shared_names(targets.iter().filter_map(|(_, rel)| rel.as_deref()));
        let mut left_out = 0;
        let links = targets
            .into_iter()
            .filter_map(|(tab, rel)| {
                let link = match (rel, tab) {
                    (Some(rel), _) => Some(self.wikilink(&rel, &shared)),
                    (None, Tab::Note(i)) if root.is_none() && self.tab_path(tab).is_none() => {
                        Some(format!("[[{}]]", without_md(&self.notes[i].title)))
                    }
                    _ => None,
                };
                left_out += usize::from(link.is_none());
                link
            })
            .collect();
        (links, left_out)
    }

    /// What Copy as wikilinks puts on the clipboard: one link bare, several as a list.
    pub fn wikilinks(&self, tabs: &[Tab]) -> Option<String> {
        match self.links_to(tabs).0.as_slice() {
            [] => None,
            [link] => Some(link.clone()),
            links => Some(links.iter().map(|link| format!("- {link}\n")).collect()),
        }
    }

    pub fn entry_wikilinks(&self, entries: &[String]) -> Option<String> {
        let entries: Vec<&String> = entries.iter().filter(|rel| !self.is_folder(rel)).collect();
        let shared = self.shared_names(entries.iter().map(|rel| rel.as_str()));
        let links: Vec<String> = entries
            .iter()
            .map(|rel| self.wikilink(rel, &shared))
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
            Some(text) => {
                tx.copy(text);
                self.error = unlinked(self.links_to(&tabs).1);
            }
            None => self.error = Some("There is nothing to link to.".into()),
        }
    }

    /// Writes links to the selected tabs, or all of them, as a new note, and asks for its name.
    pub fn save_tabs_as_note(&mut self, tx: &mut rune::Tx) {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            self.error = Some("Open a workspace to save tabs as a note.".into());
            return;
        };
        let (links, left_out) = self.links_to(&self.tabs_to_link());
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
                if self.error.is_none() {
                    self.error = unlinked(left_out);
                }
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
        let Some(paths) = self.listed_paths() else {
            return Vec::new();
        };
        // A picture shown in the note is part of it, not somewhere it links to.
        let pictures: Vec<&str> = nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.kind == "WikiEmbed")
            .filter_map(|(i, _)| {
                let target = find(descendants(&nodes, i), "WikiTarget")?;
                paths.wiki(from, &source[target.from..target.to])
            })
            .filter(|rel| !hibi_workspace::is_document_name(rel))
            .collect::<Vec<_>>();
        let mut found: Vec<String> = Vec::new();
        for reference in references(source, &nodes) {
            let rel = match &reference {
                Reference::Wiki(target) => paths.wiki(from, target.split('|').next().unwrap_or("")),
                Reference::Local(href) => paths.local(from, href),
                Reference::Day(_) => None,
            };
            let new = |rel: &&str| {
                *rel != from && !pictures.contains(rel) && !found.iter().any(|f| f == rel)
            };
            if let Some(rel) = rel.filter(new) {
                found.push(rel.to_owned());
            }
        }
        found
    }

    /// Opens `paths` as tabs, together and in their order, after the tabs already there. Returns
    /// them, and what couldn't be opened.
    pub fn open_together(&mut self, paths: &[PathBuf]) -> (Vec<Tab>, Vec<String>) {
        let before = self.active;
        let (mut opened, mut failed) = (Vec::new(), Vec::new());
        for path in paths {
            // Nothing on screen, so a new tab isn't taken over.
            self.active = None;
            match self.open_file(path) {
                Ok(()) => opened.extend(self.active.filter(|tab| !opened.contains(tab))),
                Err(err) => failed.push(format!("Couldn’t open {}. {err}", path.display())),
            }
        }
        self.active = before;
        self.tabs.retain(|tab| !opened.contains(tab));
        self.tabs.extend(&opened);
        self.order_pinned();
        (opened, failed)
    }

    /// The tabs that make way for `wanted`. Pinned tabs and unsaved text stay.
    pub fn others_than(&self, wanted: &[Tab]) -> Vec<Tab> {
        self.unpinned(&self.tabs)
            .into_iter()
            .filter(|tab| !wanted.contains(tab))
            .filter(|&tab| !matches!(tab, Tab::Note(i) if self.notes[i].changed()))
            .collect()
    }

    /// The most files one request opens: no more than the tab limit would keep.
    pub fn open_limit(&self) -> usize {
        match self.ui.prefs.editor.tab_limit as usize {
            0 => OPEN_LIMIT,
            limit => limit.min(OPEN_LIMIT),
        }
    }

    /// Opens the set of files a note links to. With `instead`, the other tabs make way, and
    /// Reopen Closed Tab brings them back.
    pub fn open_linked(&mut self, mut files: Vec<String>, instead: bool, tx: &mut rune::Tx) {
        let Some(root) = self.workspace.as_ref().map(|ws| ws.root.clone()) else {
            self.error = Some("Open a workspace to open a note’s links.".into());
            return;
        };
        if files.is_empty() {
            self.error = Some("No notes are linked here.".into());
            return;
        }
        let limit = self.open_limit();
        let more = files.len().saturating_sub(limit);
        files.truncate(limit);
        let paths: Vec<PathBuf> = files.iter().map(|rel| root.join(rel)).collect();
        let (opened, mut failed) = self.open_together(&paths);
        // With nothing to show for it, the tabs that are there stay.
        if let Some(&first) = opened.first() {
            self.active = Some(first);
            if instead {
                self.close_tabs(&self.others_than(&opened), tx);
            }
            self.focus_active(tx);
        }
        if more > 0 {
            failed.push(format!("Opened the first {limit}. {more} more are linked."));
        }
        if !failed.is_empty() {
            self.error = Some(failed.join(" "));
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
