//! What one Hibi leaves for the next across a restart to update: everything on screen that
//! quitting wouldn't bring back by itself. Unsaved text is not in it: that is in the recovery
//! copies, which this only points to by what they hold.
//!
//! It lives in `restart/<pid of the old Hibi>/` in the data folder, readable by the person
//! alone, and goes once the new Hibi is up.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rune::{Tx, WakeKey, WindowPlacement};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::panes::{Side, Split, View};
use crate::session::{Conflict, Origin, State, Tab};
use crate::settings::Section;
use crate::sidebar;
use crate::tab_groups::Tint;
use crate::undo_history;

/// Set for a copy of Hibi made to try a new build: the notes to open, as a JSON list.
pub const TRY: &str = "HIBI_PREFLIGHT";
/// Set for the Hibi the helper starts: the folder of the session to take up.
pub const RESUME: &str = "HIBI_HANDOVER";
/// The helper's pid, in that folder.
pub const HELPER: &str = "helper";
const SESSION: &str = "session.json";
const CLAIM: &str = "claim";
const READY: &str = "ready";
/// Made by the helper to have the new Hibi start without the session.
const PLAIN: &str = "plain";
const UNDO: &str = "undo";
const VERSION: u64 = 1;
/// A session left longer than this is old news: the unsaved text is still in recovery.
const STALE: Duration = Duration::from_secs(60 * 60);
const WAKE: WakeKey = WakeKey::new(0x4849_5552);

pub fn folder(data: &Path, pid: u32) -> PathBuf {
    data.join("restart").join(pid.to_string())
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    i32::try_from(pid).is_ok_and(|pid| {
        // One that may not be signalled is there all the same.
        pid > 0
            && (unsafe { libc::kill(pid, 0) } == 0
                || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
    })
}

fn pid_in(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn restarts(data: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(data.join("restart"))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
}

/// Whether a restart is under way, so a command should wait for Hibi and not start one.
pub fn under_way(data: &Path) -> bool {
    restarts(data)
        .any(|dir| !dir.join(READY).exists() && pid_in(&dir.join(HELPER)).is_some_and(alive))
}

// ---- Writing ------------------------------------------------------------------------------

fn placement(place: WindowPlacement) -> Value {
    json!({
        "position": place.position,
        "content": place.content_position,
        "size": place.content_size,
        "scale": place.scale,
        "maximized": place.maximized,
        "fullScreen": place.full_screen,
    })
}

fn placement_from(value: &Value) -> Option<WindowPlacement> {
    let pair = |key: &str| {
        let pair = value[key].as_array()?;
        Some((pair.first()?.as_i64()?, pair.get(1)?.as_i64()?))
    };
    let point =
        |key| pair(key).and_then(|(x, y)| Some((i32::try_from(x).ok()?, i32::try_from(y).ok()?)));
    let size = pair("size")?;
    Some(WindowPlacement {
        position: point("position")?,
        content_position: point("content")?,
        content_size: (u32::try_from(size.0).ok()?, u32::try_from(size.1).ok()?),
        scale: value["scale"].as_f64()?,
        maximized: value["maximized"].as_bool()?,
        full_screen: value["fullScreen"].as_bool()?,
        ..Default::default()
    })
}

fn side_name(view: View) -> &'static str {
    view.id()
}

/// Writes the session of `s` into `dir`, with the command line's requests not yet done.
pub fn write(s: &mut State, dir: &Path, requests: &[(Vec<String>, PathBuf)]) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let keep_undo = s.ui.prefs.editor.keep_undo;
    let now = s.history.now();
    let undo = dir.join(UNDO);
    let mut sizes = Default::default();
    let mut notes = Vec::new();
    for (i, note) in s.notes.iter_mut().enumerate() {
        let path = match &note.origin {
            Origin::File(path) => Some(path.clone()),
            _ => None,
        };
        let changed = note.changed();
        // A note with no file, or whose file went, has its text nowhere else.
        let held = !changed && (path.is_none() || note.conflict.is_some());
        if keep_undo {
            note.tree.observe(&note.edit, now);
            undo_history::save(&undo, Path::new(&i.to_string()), &note.tree, &mut sizes)?;
        }
        notes.push(json!({
            "title": note.title,
            "path": path.as_ref().and_then(|p| p.to_str()),
            "kind": match note.origin {
                Origin::File(_) => "file",
                Origin::Sample => "sample",
                Origin::Draft => "draft",
            },
            "unsaved": changed.then(|| hash(&note.edit.text)),
            "text": held.then(|| note.edit.text.clone()),
            "conflict": note.conflict.map(|c| match c {
                Conflict::Changed => "changed",
                Conflict::Missing => "missing",
            }),
            "saveFailed": note.save_failed,
            "caret": [note.edit.anchor, note.edit.focus],
            "scroll": note.scroll,
        }));
    }
    let position = |tab: Tab| s.tabs.iter().position(|&other| other == tab);
    let tabs: Vec<Value> = s
        .tabs
        .iter()
        .map(|&tab| match tab {
            Tab::Note(i) => json!({ "note": i }),
            Tab::Other(i) => json!({ "other": s.others[i].to_str() }),
            Tab::Blank(_) => json!("blank"),
        })
        .collect();
    let splits: Vec<Value> = s
        .panes
        .splits()
        .filter_map(|split| {
            let [left, right] = split.tabs;
            Some(json!({
                "tabs": [position(left)?, position(right)?],
                "onRight": split.side == Side::Right,
                "ratio": split.ratio,
            }))
        })
        .collect();
    let pinned: Vec<usize> = s
        .tabs
        .iter()
        .enumerate()
        .filter_map(|(i, &tab)| s.is_pinned(tab).then_some(i))
        .collect();
    let used: Vec<usize> = s.use_order().iter().filter_map(|&t| position(t)).collect();
    let groups: Vec<Value> = s
        .tab_groups()
        .into_iter()
        .map(|group| {
            let tabs: Vec<usize> = group.tabs.iter().filter_map(|&t| position(t)).collect();
            let look = &group.look;
            json!({
                "name": look.name,
                "color": look.tint.id(),
                "collapsed": look.collapsed,
                "tabs": tabs,
            })
        })
        .collect();
    let session = json!({
        "version": VERSION,
        "pid": s.update.pid(),
        "workspace": s.workspace.as_ref().and_then(|ws| ws.root.to_str()),
        "notes": notes,
        "tabs": tabs,
        "active": s.active.and_then(position),
        "splits": splits,
        "pinned": pinned,
        "used": used,
        "groups": groups,
        "views": s.panes.views().map(side_name),
        "folders": s.expanded_folders(),
        "sidebar": s.sidebar,
        "rightSidebar": s.right_sidebar,
        "view": s.view.key(),
        "rightView": s.right_view.map(sidebar::View::key),
        "zen": s.zen,
        "settings": s.ui.open.then(|| Section::ALL.iter().position(|&x| x == s.ui.section)),
        "window": s.update.placement.map(placement),
        "requests": requests
            .iter()
            .map(|(args, cwd)| json!({"args": args, "cwd": cwd.to_str()}))
            .collect::<Vec<_>>(),
    });
    hibi_workspace::write_atomic_bytes(&dir.join(SESSION), session.to_string().as_bytes())
}

// ---- Arriving -----------------------------------------------------------------------------

/// A session this launch has taken up.
pub struct Session {
    dir: PathBuf,
    value: Value,
}

/// What a launch finds waiting.
pub enum Arrival {
    /// Nothing: an ordinary launch.
    None,
    /// Another Hibi already has the session the helper started this one for.
    Duplicate,
    /// A restart to take up, with its session unless that is being left out.
    Restart(PathBuf, Option<Session>),
}

fn read(dir: &Path) -> Option<Value> {
    let value: Value = serde_json::from_slice(&fs::read(dir.join(SESSION)).ok()?).ok()?;
    (value["version"].as_u64() == Some(VERSION)).then_some(value)
}

/// Takes the session in `dir` for this process, unless a living one has it.
fn claim(dir: &Path) -> bool {
    use std::io::Write;
    let path = dir.join(CLAIM);
    let pid = std::process::id().to_string();
    loop {
        match fs::File::options().write(true).create_new(true).open(&path) {
            Ok(mut file) => return file.write_all(pid.as_bytes()).is_ok(),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                // One being written right now reads as empty, and is somebody's.
                let Some(owner) = pid_in(&path) else {
                    return false;
                };
                if owner == std::process::id() {
                    return true;
                }
                if alive(owner) || fs::remove_file(&path).is_err() {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
}

/// Finds and takes the restart this launch belongs to: the one the helper named, or one the
/// person beat it to by opening Hibi themselves. Old and finished ones are cleared away.
pub fn arrive(data: &Path, named: Option<PathBuf>) -> Arrival {
    for dir in restarts(data) {
        let age = fs::metadata(&dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok());
        let helped = pid_in(&dir.join(HELPER)).is_some_and(alive);
        if !helped && (dir.join(READY).exists() || age.is_some_and(|age| age > STALE)) {
            let _ = fs::remove_dir_all(&dir);
        }
    }
    let resumed = named.is_some();
    let dir = named.or_else(|| {
        restarts(data).find(|dir| {
            // Its Hibi has to be gone, with its locks.
            !dir.join(READY).exists()
                && !dir.join(PLAIN).exists()
                && read(dir)
                    .and_then(|v| v["pid"].as_u64())
                    .and_then(|pid| u32::try_from(pid).ok())
                    .is_some_and(|pid| !alive(pid))
        })
    });
    let Some(dir) = dir.filter(|dir| dir.is_dir()) else {
        return Arrival::None;
    };
    if !claim(&dir) {
        return if resumed {
            Arrival::Duplicate
        } else {
            Arrival::None
        };
    }
    let session = (!dir.join(PLAIN).exists())
        .then(|| read(&dir))
        .flatten()
        .map(|value| Session {
            dir: dir.clone(),
            value,
        });
    Arrival::Restart(dir, session)
}

impl Session {
    fn workspace(&self) -> Option<PathBuf> {
        self.value["workspace"].as_str().map(PathBuf::from)
    }

    fn placement(&self) -> Option<WindowPlacement> {
        placement_from(&self.value["window"])
    }

    fn requests(&self) -> Vec<(Vec<String>, PathBuf)> {
        let list = self.value["requests"].as_array().cloned();
        list.unwrap_or_default()
            .iter()
            .filter_map(|request| {
                let args = request["args"]
                    .as_array()?
                    .iter()
                    .map(|arg| arg.as_str().map(str::to_owned))
                    .collect::<Option<_>>()?;
                Some((args, request["cwd"].as_str()?.into()))
            })
            .collect()
    }
}

impl State {
    /// Puts note `i` of the old session back, and returns where it is now.
    fn resume_note(&mut self, saved: &Value) -> Option<usize> {
        let title = saved["title"].as_str()?.to_owned();
        let path = saved["path"].as_str().map(PathBuf::from);
        let conflict = match saved["conflict"].as_str() {
            Some("changed") => Some(Conflict::Changed),
            Some("missing") => Some(Conflict::Missing),
            _ => None,
        };
        let text = saved["text"].as_str();
        let origin = || match (saved["kind"].as_str(), &path) {
            (Some("file"), Some(path)) => Origin::File(path.clone()),
            (Some("sample"), _) => Origin::Sample,
            _ => Origin::Draft,
        };
        if let Some(unsaved) = saved["unsaved"].as_str() {
            let index = match (conflict, &path) {
                // The buffer stays over its file, marked as it was.
                (Some(conflict), Some(path)) => {
                    self.resume_conflict(unsaved, path, &title, conflict)
                }
                _ => self.recover(unsaved),
            };
            if index.is_some() {
                return index;
            }
            self.error = Some(format!(
                "Couldn’t find the unsaved text of {title}. Check Hibi’s recovery copies."
            ));
        }
        if let Some(text) = text {
            self.add(title, origin(), text.to_owned());
            let index = self.notes.len() - 1;
            self.notes[index].conflict = conflict;
            return Some(index);
        }
        let path = path?;
        let before = self.notes.len();
        self.open_file(&path).ok()?;
        (self.notes.len() > before).then_some(before)
    }

    /// Takes up what the old Hibi had open. Unsaved notes come from their recovery copies,
    /// whatever the setting about opening them at launch says.
    fn resume(&mut self, session: &Session) {
        let saved = &session.value;
        let list = |key: &str| saved[key].as_array().cloned().unwrap_or_default();
        self.tabs.clear();
        self.active = None;
        let mut notes = Vec::new();
        for (i, note) in list("notes").iter().enumerate() {
            let index = self.resume_note(note);
            notes.push(index);
            let Some(index) = index else { continue };
            let note_state = &mut self.notes[index];
            if self.ui.prefs.editor.keep_undo {
                let dir =
                    undo_history::directory(&session.dir.join(UNDO), Path::new(&i.to_string()));
                undo_history::load(&dir, &mut note_state.edit, &mut note_state.tree);
            }
            let text_len = note_state.edit.text.len();
            let offset = |n: usize| {
                let mut at = note["caret"][n].as_u64().unwrap_or(0).min(text_len as u64) as usize;
                while !note_state.edit.text.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            let (anchor, focus) = (offset(0), offset(1));
            note_state.edit.set_selection(anchor, focus);
            note_state.scroll =
                [0, 1].map(|n| note["scroll"][n].as_f64().unwrap_or(0.0).max(0.0) as f32);
            note_state.save_failed = note["saveFailed"].as_bool().unwrap_or(false);
            note_state.reparse(&self.parser);
        }
        // Opening the notes made tabs and groups of its own, which the old strip replaces.
        self.tabs.clear();
        self.restore_groups(Vec::new());
        let tabs: Vec<Option<Tab>> = list("tabs")
            .iter()
            .map(|tab| {
                if let Some(i) = tab["note"].as_u64() {
                    notes.get(i as usize).copied().flatten().map(Tab::Note)
                } else if let Some(path) = tab["other"].as_str() {
                    self.open_file(Path::new(path)).ok()?;
                    self.active
                } else {
                    Some(self.blank_tab())
                }
            })
            .collect();
        self.tabs = tabs.iter().copied().flatten().collect();
        let at = |value: &Value| {
            let position = usize::try_from(value.as_u64()?).ok()?;
            tabs.get(position).copied().flatten()
        };
        let at_all = |value: &Value| -> Vec<Tab> {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(at)
                .collect()
        };
        self.set_pins(at_all(&saved["pinned"]));
        for group in list("groups") {
            let members = at_all(&group["tabs"]);
            let name = group["name"].as_str().unwrap_or_default().to_owned();
            let tint = group["color"].as_str().and_then(Tint::from_id);
            let collapsed = group["collapsed"].as_bool().unwrap_or(false);
            self.add_group(name, tint.unwrap_or_default(), collapsed, &members);
        }
        self.restore_use_order(&at_all(&saved["used"]));
        let splits: Vec<Split> = list("splits")
            .iter()
            .filter_map(|split| {
                Some(Split {
                    tabs: [at(&split["tabs"][0])?, at(&split["tabs"][1])?],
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
            })
            .collect();
        let views = [0, 1].map(|i| saved["views"][i].as_str().and_then(View::from_id));
        self.panes.restore(views, splits);
        self.active = at(&saved["active"]).or_else(|| self.tabs.first().copied());
        self.settle_split();
        if let Some(ws) = &mut self.workspace {
            for folder in list("folders").iter().filter_map(Value::as_str) {
                if ws.tree.contains(folder) {
                    ws.tree.set_expanded(folder, true);
                }
            }
        }
        let view = |key: &str| {
            let wanted = saved[key].as_str()?;
            sidebar::View::ALL
                .into_iter()
                .chain([sidebar::View::Tags])
                .find(|view| view.key() == wanted)
        };
        self.sidebar = saved["sidebar"].as_bool().unwrap_or(true);
        self.right_sidebar = saved["rightSidebar"].as_bool().unwrap_or(false);
        self.view = view("view").unwrap_or_default();
        self.right_view = view("rightView");
        self.zen = saved["zen"].as_bool().unwrap_or(false);
        if let Some(section) = saved["settings"]
            .as_u64()
            .and_then(|i| Section::ALL.get(i as usize))
        {
            self.ui.open = true;
            self.ui.section = *section;
        }
        self.open_tabs.focus = self.active_note().is_some();
        self.open_tabs.as_left = self.open_tabs.focus;
        self.remote.replay = session.requests().into();
    }
}

/// The startup of a Hibi taking up `session`, in place of reopening the last workspace.
pub fn take_up(s: &mut State, session: &Session, recovery: Option<PathBuf>, tabs: Option<PathBuf>) {
    if let Some(root) = session.workspace()
        && let Err(err) = s.open_workspace(&root)
    {
        s.error = Some(format!("Couldn’t open {}. {err}", root.display()));
    }
    s.update.placement = session.placement();
    // Unsaved text first, since it is what the tabs are put back over.
    let journal = recovery.is_some_and(|folder| s.open_journal(folder));
    s.resume(session);
    if let Some(folder) = tabs {
        s.use_open_tabs(folder);
    }
    if journal {
        s.offer_recovered();
    }
}

/// Says this Hibi is up once its window has drawn, which ends the helper's wait.
pub fn announce(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    match &mut s.update.arrived {
        Some((_, frames)) if *frames == 0 => {
            *frames = 1;
            tx.wake_at_key(WAKE, now + 0.05);
        }
        Some((dir, _)) => {
            if let Err(err) = fs::write(dir.join(READY), "") {
                eprintln!("Hibi: Couldn’t finish the restart. {err}");
            }
            // Somebody who opened Hibi themselves has no helper to clear up after.
            if !pid_in(&dir.join(HELPER)).is_some_and(alive) {
                let _ = fs::remove_dir_all(dir);
            }
            s.update.arrived = None;
        }
        None => {}
    }
    false
}
