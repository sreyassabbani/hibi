//! Restart to update. The app bundle may be replaced while Hibi runs, by
//! `tools/install-native`, by Nix or by hand. A thread watches it without polling and offers a
//! restart once it holds another whole build. Nothing is downloaded and no version is compared.
//!
//! A restart happens in this order, and each step that fails leaves this Hibi running:
//!
//! 1. The new build is verified again and made to open the current notes and draw one frame,
//!    with no window and nothing of the person's written (`--snap`).
//! 2. Once typing pauses, notes that can be saved are, and every other unsaved note is written
//!    to its recovery copy and read back.
//! 3. The session (tabs, splits, carets, window place, undo) is written to `restart/<pid>/`.
//! 4. A small shell process is started that waits for this one to be gone ([`helper.sh`]).
//! 5. The socket is let go of and Hibi quits as usual, letting a backup commit finish.
//! 6. The helper starts the new build, which takes the session up ([`handover`]). If it doesn't
//!    come up, it is tried without the session, then the old build if it is still on disk, and
//!    then the person is told. Unsaved text stays in its recovery copies throughout.

pub mod bundle;
pub mod handover;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use hibi_theme::metrics;
use rune::{El, Tx, WakeKey, Waker, WindowPlacement};
use rune_kit::{Kit, shell::SidebarRow};

use crate::session::{Origin, State};
use crate::{icons, ui};
use bundle::Look;

/// The app's bundle id, as `nix/Info.plist` has it.
const IDENTIFIER: &str = "is.sreyas.hibi-native";
const SCRIPT: &str = include_str!("helper.sh");
const WAKE: WakeKey = WakeKey::new(0x4849_5550);
/// The offer waits for this long without typing before it first shows, and a restart before
/// it quits.
const TYPING_PAUSE: f64 = 1.0;
/// Reads of a bundle that isn't whole yet, each twice as long after the last.
const RETRIES: u32 = 6;
/// The variables a Hibi started by the helper needs to be the same Hibi. Launch Services
/// passes on none of this process's own.
const PASSED_ON: [&str; 6] = [
    "HIBI_NATIVE_DATA_DIR",
    "HIBI_PREFS",
    "HIBI_CONFIG",
    "HIBI_THEME",
    "XDG_CONFIG_HOME",
    "GNUPGHOME",
];

/// What a restart is made with. Tests put stand-ins here.
#[derive(Clone)]
pub struct Host {
    /// The paths the running bundle is known by.
    pub bundles: Vec<PathBuf>,
    /// The running build.
    pub running: String,
    /// This process, which the helper waits for.
    pub pid: u32,
    /// The app's data folder.
    pub folder: PathBuf,
    /// `/usr/bin/open`.
    pub open: PathBuf,
    /// `/usr/bin/osascript`, for the one thing said when nothing would start.
    pub notify: PathBuf,
    /// How long the new build may take to show it works, and the helper to wait at each step.
    pub patience: Duration,
}

impl Host {
    /// This app as it runs for the person. `None` outside an app, as under `cargo run`.
    pub fn of_this_app(folder: &Path) -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let home = std::env::home_dir()?;
        let user = std::env::var("USER").unwrap_or_default();
        let bundles = bundle::origins(&exe, &home, &user);
        if bundles.is_empty() {
            return None;
        }
        Some(Self {
            bundles,
            running: bundle::running()?,
            pid: std::process::id(),
            folder: folder.to_owned(),
            open: "/usr/bin/open".into(),
            notify: "/usr/bin/osascript".into(),
            patience: Duration::from_secs(60),
        })
    }
}

/// A bundle holding a build to restart into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub bundle: PathBuf,
    pub build: String,
}

enum Phase {
    /// The new build is being tried.
    Trying(Offer, Receiver<Result<(), String>>),
    /// It works, and the restart waits for a pause.
    Going(Offer),
    /// Quitting. Nothing else is started.
    Leaving,
}

#[derive(Default)]
pub struct Update {
    pub host: Option<Host>,
    seen: Option<Receiver<Option<Offer>>>,
    /// Closing this end stops the watching thread.
    _stop: Option<UnixStream>,
    waker: Option<Waker>,
    /// What the watcher last found, and what is on screen: an offer first shows in a pause.
    found: Option<Offer>,
    offer: Option<Offer>,
    phase: Option<Phase>,
    /// Where the window is, and where to put it after a restart.
    pub placement: Option<WindowPlacement>,
    /// The folder of the restart this Hibi came from, until it has said it is up.
    pub arrived: Option<(PathBuf, u32)>,
}

impl Update {
    /// The offer on screen.
    #[cfg(test)]
    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }

    pub(crate) fn pid(&self) -> u32 {
        self.host
            .as_ref()
            .map_or_else(std::process::id, |host| host.pid)
    }

    pub fn waiting(&self) -> bool {
        self.offer.is_some()
    }

    pub fn restarting(&self) -> bool {
        self.phase.is_some()
    }

    /// Quit has been asked for, to restart.
    #[cfg(test)]
    pub fn leaving(&self) -> bool {
        matches!(self.phase, Some(Phase::Leaving))
    }

    /// Starts watching the bundle.
    pub fn watch(&mut self, waker: Waker) {
        self.waker = Some(waker.clone());
        let Some(host) = &self.host else { return };
        let (bundles, running) = (host.bundles.clone(), host.running.clone());
        let (sender, receiver) = channel();
        let Ok((stop, stopped)) = UnixStream::pair() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("update".into())
            .spawn(move || {
                let mut watcher = Watcher::new(bundles.clone(), running);
                let places = || -> BTreeSet<PathBuf> {
                    bundles
                        .iter()
                        .flat_map(|bundle| bundle::inside(bundle))
                        .flat_map(|path| crate::config_file::leads_to(&path))
                        .collect()
                };
                let result = crate::config_file::follow(places, &stopped, || {
                    let (news, again) = watcher.read();
                    if let Some(found) = news
                        && sender.send(found).is_ok()
                    {
                        waker();
                    }
                    again
                });
                if let Err(err) = result {
                    eprintln!("Hibi: Couldn’t watch the app for a new build. {err}");
                }
            });
        if spawned.is_ok() {
            self.seen = Some(receiver);
            self._stop = Some(stop);
        }
    }
}

/// What the watching thread remembers between events.
struct Watcher {
    bundles: Vec<PathBuf>,
    running: String,
    stamps: Vec<Vec<(PathBuf, u64, u64, i64, i64)>>,
    looks: Vec<Look>,
    said: Option<Offer>,
    retries: u32,
}

impl Watcher {
    fn new(bundles: Vec<PathBuf>, running: String) -> Self {
        let count = bundles.len();
        Self {
            bundles,
            running,
            stamps: vec![Vec::new(); count],
            looks: vec![Look::Same; count],
            said: None,
            retries: 0,
        }
    }

    /// Looks at what changed. Returns the offer if it is another than last time, and when to
    /// look again without an event: a file written deep inside a bundle may make none.
    fn read(&mut self) -> (Option<Option<Offer>>, Option<Duration>) {
        for (i, path) in self.bundles.iter().enumerate() {
            let stamp = bundle::stamp(path);
            let changed = stamp != self.stamps[i];
            if changed {
                self.retries = 0;
            }
            if changed || self.looks[i] == Look::Unready {
                self.looks[i] = bundle::look(path, &self.running, IDENTIFIER);
                self.stamps[i] = stamp;
            }
        }
        let offer = self
            .bundles
            .iter()
            .zip(&self.looks)
            .find_map(|(path, look)| match look {
                Look::Other(build) => Some(Offer {
                    bundle: path.clone(),
                    build: build.clone(),
                }),
                _ => None,
            });
        let again = (self.looks.contains(&Look::Unready) && self.retries < RETRIES).then(|| {
            self.retries += 1;
            Duration::from_secs(1 << (self.retries - 1))
        });
        let news = (offer != self.said).then(|| {
            self.said.clone_from(&offer);
            offer
        });
        (news, again)
    }
}

/// Starts the new build on the side: no window, no settings or data of the person's, the open
/// notes on screen, one frame.
fn try_build(offer: &Offer, notes: Vec<PathBuf>, patience: Duration) -> Result<(), String> {
    let failed = "the new version didn’t start";
    if bundle::look(&offer.bundle, "", IDENTIFIER) != Look::Other(offer.build.clone()) {
        return Err("the new version isn’t all there yet".into());
    }
    let scratch = tempfile::tempdir().map_err(|err| err.to_string())?;
    let list = scratch.path().join("notes");
    let notes: Vec<String> = notes
        .iter()
        .filter_map(|path| path.to_str().map(str::to_owned))
        .collect();
    fs::write(&list, serde_json::json!(notes).to_string()).map_err(|err| err.to_string())?;
    let mut child = Command::new(offer.bundle.join("Contents/MacOS").join(bundle::EXECUTABLE))
        .arg("--snap")
        .arg(scratch.path().join("frame.png"))
        .args(["--scale", "1", "--at", "0"])
        .env(handover::TRY, &list)
        .env("HIBI_NATIVE_DATA_DIR", scratch.path().join("data"))
        .env_remove(handover::RESUME)
        .env_remove("HIBI_NOTE")
        .env_remove("HIBI_CONFIG")
        .env_remove("HIBI_PREFS")
        .current_dir(scratch.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed)?;
    let since = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return Err(failed.into()),
            Ok(None) if since.elapsed() < patience => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the new version took too long to start".into());
            }
        }
    }
    // It may have been replaced again while it ran.
    if bundle::look(&offer.bundle, "", IDENTIFIER) != Look::Other(offer.build.clone()) {
        return Err("the app changed while it was being checked".into());
    }
    Ok(())
}

/// Pressing the offer, or its command. A second press while one is under way does nothing.
pub fn restart(s: &mut State, tx: &mut Tx) {
    if s.update.phase.is_some() {
        return;
    }
    let (Some(offer), Some(host)) = (s.update.offer.clone(), &s.update.host) else {
        return;
    };
    let patience = host.patience;
    // The notes on screen first, then the other tabs: enough to show it can read them.
    let mut notes: Vec<PathBuf> = s
        .active
        .and_then(|tab| s.tab_path(tab))
        .into_iter()
        .collect();
    notes.extend(s.tabs.iter().filter_map(|&tab| s.tab_path(tab)));
    notes.dedup();
    notes.truncate(8);
    let (send, receive) = channel();
    let waker = s.update.waker.clone();
    let tried = offer.clone();
    std::thread::spawn(move || {
        let _ = send.send(try_build(&tried, notes, patience));
        if let Some(wake) = waker {
            wake();
        }
    });
    s.update.phase = Some(Phase::Trying(offer, receive));
    s.error = None;
    tx.wake_at_key(WAKE, 0.0);
}

fn refused(s: &mut State, why: &str) {
    s.update.phase = None;
    s.error = Some(format!("Didn’t restart: {why}."));
}

/// Writes every unsaved note somewhere the next Hibi will find it, saving the ones autosave
/// was about to. Nothing is changed if that can't be done.
fn keep_unsaved(s: &mut State) -> Result<(), String> {
    if s.ui.prefs.autosave.enabled {
        for i in 0..s.notes.len() {
            let note = &s.notes[i];
            if matches!(note.origin, Origin::File(_))
                && note.changed()
                && note.conflict.is_none()
                && !note.save_failed
            {
                s.save_now(i);
            }
        }
    }
    crate::recovery::keep_all(s)
}

/// Everything from the pause to quitting. See the top of this file for the order.
fn leave(s: &mut State, offer: &Offer, tx: &mut Tx) -> Result<(), String> {
    s.commit_typed_title(tx);
    keep_unsaved(s)?;
    s.flush_writes();
    let host = s
        .update
        .host
        .clone()
        .ok_or("this isn’t the installed app")?;
    if bundle::look(&offer.bundle, "", IDENTIFIER) != Look::Other(offer.build.clone()) {
        return Err("the app changed while it was being checked".into());
    }
    let dir = handover::folder(&host.folder, host.pid);
    let previous = previous_build(&offer.bundle, &host.running);
    let written = handover::write(s, &dir, &[]).and_then(|()| {
        let helper = helper(&host, &dir, &offer.bundle, previous.as_deref())?;
        // The command line waits for a Hibi while this one is alive.
        fs::write(dir.join(handover::HELPER), helper.to_string())
    });
    if let Err(err) = written {
        let _ = fs::remove_dir_all(&dir);
        return Err(format!("couldn’t write down what is open. {err}"));
    }
    // From here the helper is waiting, so this process goes whatever happens.
    let requests = s.stop_listening();
    if !requests.is_empty()
        && let Err(err) = handover::write(s, &dir, &requests)
    {
        eprintln!("Hibi: Couldn’t pass on what was asked for during the restart. {err}");
    }
    s.update.phase = Some(Phase::Leaving);
    tx.quit();
    Ok(())
}

/// The running build's own bundle, if it is still on disk somewhere other than `new`, as a
/// build in the Nix store is.
fn previous_build(new: &Path, running: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let old = bundle::of_program(&exe)?.canonicalize().ok()?;
    let new = new.canonicalize().ok()?;
    (old != new && old.starts_with("/nix/store") && bundle::build(&old).as_deref() == Some(running))
        .then_some(old)
}

/// Starts the shell process that outlives this one, and returns its pid.
fn helper(host: &Host, dir: &Path, new: &Path, previous: Option<&Path>) -> std::io::Result<u32> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(SCRIPT)
        .arg("hibi-restart")
        .arg(host.pid.to_string())
        .arg(dir)
        .arg(&host.open)
        .arg(new)
        .arg(previous.map(Path::as_os_str).unwrap_or_default())
        .arg(&host.notify)
        .arg(host.patience.as_secs().max(1).to_string());
    let mut resume = std::ffi::OsString::from(format!("{}=", handover::RESUME));
    resume.push(dir);
    command.arg(resume);
    for name in PASSED_ON {
        if let Some(value) = std::env::var_os(name) {
            let mut pair = std::ffi::OsString::from(format!("{name}="));
            pair.push(value);
            command.arg(pair);
        }
    }
    let log = File::create(dir.join("helper.log"))?;
    command
        .current_dir("/")
        .env_remove(handover::RESUME)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .process_group(0)
        .spawn()
        .map(|child| child.id())
}

/// Runs on every frame the app is awake.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = handover::announce(s, now, tx);
    let news = s
        .update
        .seen
        .as_ref()
        .and_then(|seen| seen.try_iter().last());
    if let Some(found) = news {
        // Withdrawn at once, and changed at once; it only appears in a pause.
        if s.update.offer.is_some() {
            s.update.offer.clone_from(&found);
            changed = true;
        }
        s.update.found = found;
    }
    let quiet = s.remote.typed_at.map(|at| at + TYPING_PAUSE);
    let composing = s
        .active_note()
        .is_some_and(|i| s.notes[i].edit.is_composing());
    let busy = composing || quiet.is_some_and(|quiet| now < quiet);
    let mut later = false;
    if s.update.offer.is_none() && s.update.found.is_some() {
        if busy {
            later = true;
        } else {
            s.update.offer.clone_from(&s.update.found);
            changed = true;
        }
    }
    match s.update.phase.take() {
        Some(Phase::Trying(offer, done)) => match done.try_recv() {
            Ok(Ok(())) => {
                s.update.phase = Some(Phase::Going(offer));
                tx.wake_at_key(WAKE, now);
            }
            Ok(Err(why)) => {
                refused(s, &why);
                changed = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                s.update.phase = Some(Phase::Trying(offer, done));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                refused(s, "the new version couldn’t be checked");
                changed = true;
            }
        },
        // A dialog may be asking something that a restart would answer for the person.
        Some(Phase::Going(offer)) if busy || s.modal() => {
            later = busy;
            s.update.phase = Some(Phase::Going(offer));
        }
        Some(Phase::Going(offer)) => {
            if let Err(why) = leave(s, &offer, tx) {
                refused(s, &why);
            }
            changed = true;
        }
        other => s.update.phase = other,
    }
    if later {
        let at = quiet.unwrap_or(now).max(now) + 0.1;
        tx.wake_at_key(WAKE, at);
    }
    changed
}

/// The words of the offer, while there is one to show.
pub fn label(s: &State) -> Option<String> {
    s.update.offer.as_ref()?;
    let words = if s.update.restarting() {
        "Restarting…"
    } else {
        "Restart to update"
    };
    Some(ui::case(s.ui.prefs.lowercase_ui, words))
}

/// The row at the foot of the sidebar.
pub fn row(s: &State, k: &Kit) -> Option<El> {
    let label = label(s)?;
    let mut row = SidebarRow::new(label)
        .height(metrics::SIDEBAR_ROW_HEIGHT)
        .icon(&icons::RESTART);
    if !s.update.restarting() {
        row = row.on_select(restart);
    }
    Some(
        row.build(k)
            .key("restart-to-update")
            .radius(0.0)
            .pl(metrics::SPACE_4)
            .pr(metrics::SPACE_3),
    )
}

/// A capture of the offer over a small workspace.
pub fn scene(s: &mut State) {
    s.update.offer = Some(Offer {
        bundle: PathBuf::new(),
        build: String::new(),
    });
    s.workspace_scene(false);
}
