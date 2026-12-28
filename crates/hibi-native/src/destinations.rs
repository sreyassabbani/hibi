//! Following note links, including jumps inside a note. The tab strip owns the animation.
use std::path::{Path, PathBuf};

use rune::Tx;

use crate::links::{self, WikiError, fold};
use crate::session::{Note, Origin, State, Tab};
use crate::{menus, note_index, tab_motion};

pub struct Link {
    source: Option<Tab>,
    target: Target,
    heading: String,
}

enum Target {
    Workspace(String),
    Session(usize),
}

impl State {
    pub fn open_link(&mut self, raw: &str, tx: &mut Tx) {
        let raw = raw.split('|').next().unwrap_or_default().trim();
        let (name, heading) = raw.split_once('#').unwrap_or((raw, ""));
        let name = name.trim();
        let from = self.active_relative().unwrap_or_default();
        let target = if name.is_empty() {
            let Some(i) = self.active_note() else { return };
            Target::Session(i)
        } else {
            match self
                .document_paths()
                .map(|paths| paths.resolve_wiki(&from, name))
            {
                Some(Ok(path)) => Target::Workspace(path.to_owned()),
                Some(Err(WikiError::Ambiguous)) => {
                    self.error = Some(format!(
                        "Several notes match “{name}”. Include the folder name."
                    ));
                    return;
                }
                Some(Err(WikiError::Invalid)) => {
                    self.error = Some("Choose a note inside this workspace.".into());
                    return;
                }
                _ => match self.session_target(name) {
                    Some(i) => Target::Session(i),
                    None => {
                        if let Some(ws) = &self.workspace {
                            match NewNote::new(
                                &ws.root,
                                &from,
                                name,
                                self.motion.click == Some(true),
                            ) {
                                Ok(request) => menus::ask_create_link(self, request, tx),
                                Err(message) => self.error = Some(message.into()),
                            }
                        } else {
                            self.error = Some(format!("No open note named “{name}”."));
                        }
                        return;
                    }
                },
            }
        };
        self.follow_target(target, heading, tx);
    }

    // Drafts and sample notes have no folders. A workspace file that failed path
    // resolution must never get a second chance by virtue of having an open tab.
    fn session_target(&self, name: &str) -> Option<usize> {
        let title = |name: &str| {
            let lower = fold(name);
            lower.strip_suffix(".md").unwrap_or(&lower).to_owned()
        };
        let wanted = title(name.rsplit('/').next()?);
        self.notes.iter().position(|note| {
            !matches!(&note.origin, Origin::File(path) if self.workspace.as_ref().is_some_and(|ws| path.starts_with(&ws.root)))
                && title(&note.title) == wanted
        })
    }

    /// Ordinary Markdown links use exact relative paths, never wiki basename fallback.
    pub fn open_local_link(&mut self, url: &str, tx: &mut Tx) -> bool {
        let heading = url.split_once('#').map_or("", |(_, h)| h);
        let target = if url.starts_with('#') {
            let Some(i) = self.active_note() else {
                return false;
            };
            Target::Session(i)
        } else {
            let from = self.active_relative().unwrap_or_default();
            let Some(rel) = self.document_paths().and_then(|p| p.local(&from, url)) else {
                return false;
            };
            Target::Workspace(rel.to_owned())
        };
        self.follow_target(
            target,
            &links::decode_percent(heading).unwrap_or_else(|| heading.to_owned()),
            tx,
        );
        true
    }

    fn follow_target(&mut self, target: Target, heading: &str, tx: &mut Tx) {
        let link = Link {
            source: self.active,
            target,
            heading: heading.trim().to_owned(),
        };
        tab_motion::open_link(self, link, tx);
    }
}

impl Link {
    pub fn follow(self, s: &mut State, behind: bool, tx: &mut Tx) {
        // A click waits for the next frame. Don't apply it to a different source.
        if s.active != self.source {
            return;
        }
        let same = match &self.target {
            Target::Workspace(rel) => s.active_relative().as_ref() == Some(rel),
            Target::Session(i) => s.active_note() == Some(*i),
        };
        if same && (behind || self.heading.is_empty()) {
            return;
        }
        let mut error = None;
        let mut go = |s: &mut State, tx: &mut Tx| {
            if !same {
                let mut open = |s: &mut State| match &self.target {
                    Target::Workspace(rel) => s.open_workspace_file(rel, tx),
                    Target::Session(i) => {
                        s.open_note(*i);
                        s.focus_active(tx);
                    }
                };
                if self.heading.is_empty() {
                    open(s);
                } else {
                    s.jump(open);
                }
                if s.active == self.source {
                    error = s.error.take();
                    return;
                }
            }
            let Some(i) = s.active_note() else { return };
            if self.heading.is_empty() {
                return;
            }
            let Some(offset) = heading_offset(&s.notes[i], &self.heading) else {
                error = Some(format!(
                    "Heading “{}” wasn’t found in {}.",
                    self.heading, s.notes[i].title
                ));
                return;
            };
            if same && s.notes[i].edit.range() != (offset, offset) {
                s.mark_location();
            }
            s.notes[i].edit.set_caret(offset);
            if behind {
                s.notes[i].to_caret = true;
            } else {
                tx.focus_when_shown(s.editor(), false);
                s.reveal_destination(offset, tx);
            }
        };
        if behind {
            s.quietly(tx, go);
        } else {
            go(s, tx);
        }
        if error.is_some() {
            s.error = error;
        }
    }
}

fn heading_offset(note: &Note, heading: &str) -> Option<usize> {
    let headings = note
        .headings
        .get_or_init(|| note_index::headings(&note.edit.text, note.nodes()));
    let key = |label: &str| fold(&label.split_whitespace().collect::<Vec<_>>().join(" "));
    let wanted = key(heading);
    headings
        .iter()
        .find(|h| key(&h.label) == wanted)
        .or_else(|| {
            headings
                .iter()
                .find(|h| key(&h.label).replace(' ', "-") == wanted)
        })
        .map(|h| h.offset)
}

/// The proposed filename stays fixed from the question to the exclusive create.
pub struct NewNote {
    root: PathBuf,
    from: String,
    name: String,
    pub rel: String,
    behind: bool,
}

impl NewNote {
    pub fn new(root: &Path, from: &str, name: &str, behind: bool) -> Result<Self, &'static str> {
        const INVALID: &str = "Choose a valid note name and an existing workspace folder.";
        let mut rel = if name.starts_with("./") {
            if name.split('/').any(|part| part == "..") {
                return Err(INVALID);
            }
            links::local_path(from, name).ok_or(INVALID)?
        } else {
            name.to_owned()
        };
        if rel
            .split('/')
            .any(|part| hibi_workspace::ops::validate_name(part).is_err())
        {
            return Err(INVALID);
        }
        if !rel.to_ascii_lowercase().ends_with(".md") {
            rel.push_str(".md");
        }
        let path = root.join(&rel);
        let folder = path.parent().ok_or(INVALID)?;
        if folder.canonicalize().as_deref().ok() != Some(folder)
            || !folder.is_dir()
            || hibi_workspace::ops::validate_name(rel.rsplit('/').next().unwrap()).is_err()
        {
            return Err(INVALID);
        }
        Ok(Self {
            root: root.to_owned(),
            from: from.to_owned(),
            name: name.to_owned(),
            rel,
            behind,
        })
    }

    pub fn create(self, s: &mut State, tx: &mut Tx) {
        s.focus_side(tx);
        if s.workspace.as_ref().map(|ws| &ws.root) != Some(&self.root) {
            return;
        }
        s.rescan();
        if !s
            .document_paths()
            .is_some_and(|p| p.resolve_wiki(&self.from, &self.name) == Err(WikiError::Missing))
            || Self::new(&self.root, &self.from, &self.name, self.behind).is_err()
        {
            s.error = Some("The folder changed. Follow the link again.".into());
            return;
        }
        if let Err(err) = std::fs::File::create_new(self.root.join(&self.rel)) {
            s.error = Some(format!("Couldn’t create {}. {err}", self.rel));
            return;
        }
        s.rescan();
        let link = Link {
            source: s.active,
            target: Target::Workspace(self.rel),
            heading: String::new(),
        };
        tab_motion::open(s, link, self.behind, tx);
    }
}
