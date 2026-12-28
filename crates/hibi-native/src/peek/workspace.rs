//! Workspace search shares the sidebar's matcher. Results carry offsets so
//! Return works even before the selected note finishes loading for preview.
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
    mpsc::{self, Receiver, TryRecvError},
};

use rune::Tx;

use super::{CACHE_CAP, LINES, Line, Peek, Source, WAKE, choose, close, read_sources};
use crate::session::{Origin, State};
use crate::sidebar::search::{self, fold, match_range};

pub(super) struct Search {
    root: PathBuf,
    due: Option<f64>,
    job: Option<(Arc<AtomicBool>, Receiver<search::Results>)>,
    preview: Option<(usize, Receiver<Option<Source>>)>,
    loaded: Vec<usize>,
    pub unavailable: Vec<usize>,
}

impl Drop for Search {
    fn drop(&mut self) {
        if let Some((cancel, _)) = &self.job {
            cancel.store(true, Relaxed);
        }
    }
}

impl Search {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            due: None,
            job: None,
            preview: None,
            loaded: Vec::new(),
            unavailable: Vec::new(),
        }
    }

    pub fn start(&mut self, due: f64) {
        self.due = Some(due);
    }
}

pub(super) fn changed(peek: &mut Peek, tx: &mut Tx) {
    let Some(old) = &peek.search else { return };
    // Drop both receivers with their query so late replies can never replace new results.
    let mut search = Search::new(old.root.clone());
    peek.lines.clear();
    peek.matches.clear();
    peek.sources.clear();
    peek.cache.clear();
    peek.selected = 0;
    peek.excerpt = None;
    peek.incomplete = false;
    peek.found = peek.query.text.trim().is_empty();
    if !peek.found {
        let due = tx.clock() + search::DEBOUNCE;
        search.start(due);
        tx.wake_at_key(WAKE, due);
    }
    peek.search = Some(search);
    tx.scroll_to_instant(LINES, 0.0, 0.0);
}

fn install(peek: &mut Peek, results: search::Results) {
    peek.incomplete = results.incomplete;
    for file in results.files {
        let source = peek.sources.len();
        peek.sources.push(Source {
            path: file.path,
            text: String::new(),
            nodes: Vec::new(),
            refs: Vec::new(),
        });
        peek.lines.extend(file.lines.into_iter().map(|hit| Line {
            source,
            number: hit.line,
            range: hit.range,
            link: hit.absolute,
            label: hit.snippet,
        }));
    }
    peek.matches = (0..peek.lines.len()).collect();
    peek.found = true;
}

pub(super) fn request_preview(s: &mut State, index: usize, tx: &mut Tx) -> bool {
    let Some(search) = &mut s.peek.search else {
        return true;
    };
    if search.loaded.contains(&index) {
        return true;
    }
    if search.unavailable.contains(&index)
        || search.preview.as_ref().is_some_and(|(id, _)| *id == index)
    {
        return false;
    }
    let root = search.root.clone();
    let path = s.peek.sources[index].path.clone();
    let absolute = root.join(&path);
    let draft = s.notes.iter().find_map(|note| match &note.origin {
        Origin::File(file) if *file == absolute && note.changed() => Some(note.edit.text.clone()),
        _ => None,
    });
    let (send, recv) = mpsc::channel();
    let wake = s.waker.clone();
    std::thread::spawn(move || {
        let source = read_sources(&root, vec![(path, draft)]).pop();
        if send.send(source).is_ok()
            && let Some(wake) = wake
        {
            wake();
        }
    });
    search.preview = Some((index, recv));
    tx.wake_at_key(WAKE, tx.clock());
    false
}

fn receive_preview(peek: &mut Peek, index: usize, source: Option<Source>) {
    let search = peek.search.as_mut().unwrap();
    search.preview = None;
    // Verify byte ranges against the current version before slicing the preview.
    let needle = fold(peek.query.text.trim());
    let Some(source) = source.filter(|source| {
        peek.lines
            .iter()
            .filter(|line| line.source == index)
            .all(|line| {
                source.text.get(line.range.clone()).is_some()
                    && source.text.get(line.link.clone()).is_some_and(|text| {
                        match_range(text, &needle, &mut String::new()).is_some()
                    })
            })
    }) else {
        search.unavailable.push(index);
        return;
    };
    peek.sources[index] = source;
    search.loaded.push(index);
    if search.loaded.len() > CACHE_CAP {
        let old = search.loaded.remove(0);
        let source = &mut peek.sources[old];
        source.text = String::new();
        source.nodes = Vec::new();
        source.refs = Vec::new();
        peek.cache.retain(|e| e.source != old);
    }
}

pub(super) fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let search = s.peek.search.as_mut().unwrap();
    if s.workspace.as_ref().map(|w| &w.root) != Some(&search.root) {
        close(s, tx);
        return true;
    }
    if let Some((_, job)) = &search.job {
        match job.try_recv() {
            Err(TryRecvError::Empty) => {}
            result => {
                search.job = None;
                install(&mut s.peek, result.unwrap_or_default());
                choose(s, 0, tx);
                return true;
            }
        }
    }
    if let Some((index, job)) = &search.preview {
        let index = *index;
        match job.try_recv() {
            Err(TryRecvError::Empty) => {}
            result => {
                receive_preview(&mut s.peek, index, result.unwrap_or_default());
                if s.peek.chosen().is_some_and(|line| line.source == index) {
                    choose(s, s.peek.selected, tx);
                }
                return true;
            }
        }
    }
    if let Some(due) = search.due {
        if now < due {
            tx.wake_at_key(WAKE, due);
            return false;
        }
        search.due = None;
        let root = search.root.clone();
        let needle = fold(s.peek.query.text.trim());
        let files = s.workspace_files();
        let drafts = search::drafts(s, &root);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        let (send, recv) = mpsc::channel();
        let wake = s.waker.clone();
        std::thread::spawn(move || {
            let result = search::find(&root, files, drafts, &needle, &stop);
            if send.send(result).is_ok()
                && let Some(wake) = wake
            {
                wake();
            }
        });
        s.peek.search.as_mut().unwrap().job = Some((cancelled, recv));
    }
    false
}
