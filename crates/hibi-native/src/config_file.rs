//! Keeps up with `config.json`: a thread watches it, links and all, and reads it when it changes.
//! Also the one notice when it can't be read.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use hibi_theme::Colors;
use rune::{El, Tx, WakeKey, Waker};
use rune_kit::{Kit, Toast, ToastRegion};

use crate::prefs::{Config, read_config};
use crate::session::State;
use crate::ui;

const WAKE: WakeKey = WakeKey::new(0x4849_4346);
const SECONDS: f64 = 10.0;
/// An editor or a link swap makes several events. Reading waits for them to stop.
const SETTLE: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct ConfigFile {
    pub path: Option<PathBuf>,
    changes: Option<Receiver<Config>>,
    /// Closing this end stops the thread.
    _stop: Option<UnixStream>,
    /// The notice showing, and when it goes away.
    notice: Option<(String, Option<f64>)>,
    /// What was last said, so one fault is said once.
    told: Option<String>,
}

impl ConfigFile {
    /// Starts watching. `last` is what was read at launch.
    pub fn watch(&mut self, last: Config, waker: Waker) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let (sender, receiver) = channel();
        let Ok((stop, stopped)) = UnixStream::pair() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("config".into())
            .spawn(move || {
                let mut last = last;
                let result = follow(
                    || leads_to(&path),
                    &stopped,
                    || {
                        let next = read_config(Some(&path), Some(&last));
                        if next != last {
                            last = next.clone();
                            if sender.send(next).is_ok() {
                                waker();
                            }
                        }
                        None
                    },
                );
                if let Err(err) = result {
                    eprintln!("Hibi: Couldn’t watch the config file. {err}");
                }
            });
        if spawned.is_ok() {
            self.changes = Some(receiver);
            self._stop = Some(stop);
        }
    }
}

/// Calls `read` now and after every change to what `places` names, until `stopped` closes.
/// `read` may ask to be called again after a while without a change.
pub(crate) fn follow(
    places: impl Fn() -> BTreeSet<PathBuf>,
    stopped: &UnixStream,
    mut read: impl FnMut() -> Option<Duration>,
) -> io::Result<()> {
    // SAFETY: `kqueue` takes nothing, and the descriptor it returns is owned here alone.
    let queue = unsafe { libc::kqueue() };
    if queue < 0 {
        return Err(io::Error::last_os_error());
    }
    let queue = unsafe { OwnedFd::from_raw_fd(queue) };
    register(&queue, stopped.as_raw_fd(), libc::EVFILT_READ, 0)?;
    loop {
        // Watch first and read second, so nothing slips between. Closing a descriptor
        // takes its watch with it, and the links may lead elsewhere now.
        let mut watched = Vec::new();
        for place in places() {
            if let Some(fd) = open_to_watch(&place) {
                let changes = libc::NOTE_WRITE
                    | libc::NOTE_EXTEND
                    | libc::NOTE_DELETE
                    | libc::NOTE_RENAME
                    | libc::NOTE_ATTRIB;
                register(&queue, fd.as_raw_fd(), libc::EVFILT_VNODE, changes)?;
                watched.push(fd);
            }
        }
        let again = read();
        if wait(&queue, again)?.contains(&stopped.as_raw_fd()) {
            return Ok(());
        }
        while !wait(&queue, Some(SETTLE))?.is_empty() {
            let mut gone = [0u8; 1];
            // SAFETY: a one byte buffer of the length given, peeked without blocking.
            let closed = unsafe {
                libc::recv(
                    stopped.as_raw_fd(),
                    gone.as_mut_ptr().cast(),
                    1,
                    libc::MSG_PEEK | libc::MSG_DONTWAIT,
                )
            };
            if closed == 0 {
                return Ok(());
            }
        }
    }
}

fn register(queue: &OwnedFd, fd: i32, filter: i16, notes: u32) -> io::Result<()> {
    let change = libc::kevent {
        ident: fd as usize,
        filter,
        flags: libc::EV_ADD | libc::EV_CLEAR,
        fflags: notes,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    // SAFETY: one change is read and no events are written.
    let done = unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            &change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    (done == 0)
        .then_some(())
        .ok_or_else(io::Error::last_os_error)
}

/// The descriptors with news, waiting for some unless `limit` passes first.
fn wait(queue: &OwnedFd, limit: Option<Duration>) -> io::Result<Vec<i32>> {
    let limit = limit.map(|limit| libc::timespec {
        tv_sec: limit.as_secs() as libc::time_t,
        tv_nsec: limit.subsec_nanos().into(),
    });
    let limit = limit.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: an event is plain data, for which zeros are a value.
    let mut events: [libc::kevent; 8] = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: at most as many events are written as the array holds.
        let count = unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                std::ptr::null(),
                0,
                events.as_mut_ptr(),
                events.len() as i32,
                limit,
            )
        };
        if count >= 0 {
            let found = &events[..count as usize];
            return Ok(found.iter().map(|event| event.ident as i32).collect());
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

fn open_to_watch(path: &Path) -> Option<OwnedFd> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: a C string that lives through the call; the descriptor is owned by the caller.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_EVTONLY | libc::O_CLOEXEC) };
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
}

/// What has to be watched to notice `path` changing: the folder of every link on the way, so a
/// swapped link shows, and the file at the end with its folder. Where a folder is missing, the
/// nearest one there is.
pub(crate) fn leads_to(path: &Path) -> BTreeSet<PathBuf> {
    let mut places = BTreeSet::new();
    let mut path = path.to_path_buf();
    'follow: for _ in 0..40 {
        let mut prefix = PathBuf::new();
        let parts: Vec<_> = path.components().collect();
        for (i, part) in parts.iter().enumerate() {
            prefix.push(part);
            let Ok(target) = fs::read_link(&prefix) else {
                continue;
            };
            let folder = prefix.parent().unwrap_or(Path::new("/")).to_path_buf();
            let mut next = folder.join(target);
            next.extend(&parts[i + 1..]);
            places.insert(folder);
            path = next;
            continue 'follow;
        }
        break;
    }
    if path.exists() {
        places.insert(path.clone());
    }
    if let Some(folder) = path.ancestors().skip(1).find(|folder| folder.is_dir()) {
        places.insert(folder.to_path_buf());
    }
    // Nothing in the Nix store ever changes: it is replaced by moving a link.
    places.retain(|place| !place.starts_with("/nix/store"));
    places
}

/// Takes up a changed file, and keeps the notice.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut latest = None;
    if let Some(changes) = &s.config_file.changes {
        latest = changes.try_iter().last();
    }
    let mut changed = false;
    if let Some(config) = latest {
        let before = s.ui.prefs.clone();
        let mut prefs = before.clone();
        prefs.set_config(config);
        s.ui.adopt(prefs);
        crate::settings::took_effect(s, &before, tx);
        changed = true;
    }
    let broken = s.ui.prefs.config().broken.clone();
    let file = &mut s.config_file;
    if file.told != broken {
        file.told.clone_from(&broken);
        file.notice = broken.map(|why| (why, None));
        changed = true;
    }
    match &mut file.notice {
        Some((_, due @ None)) => {
            *due = Some(now + SECONDS);
            tx.wake_at_key(WAKE, now + SECONDS);
        }
        Some((_, Some(due))) if now >= *due => {
            file.notice = None;
            changed = true;
        }
        _ => {}
    }
    changed
}

/// The notice that the file can't be read.
pub fn overlay(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    let Some((why, _)) = &s.config_file.notice else {
        return;
    };
    let low = s.ui.prefs.lowercase_ui;
    let k = ui::toast_kit(k, theme);
    let path = s.config_file.path.clone();
    let mut toast = Toast::new(
        "config-toast",
        ui::case(low, "Your config file can’t be read"),
    )
    .description(why.clone())
    .on_close(|s: &mut State| s.config_file.notice = None);
    if let Some(path) = path {
        toast = toast.action(
            &k,
            &ui::case(low, "Show in Finder"),
            true,
            move |s: &mut State, tx: &mut Tx| {
                s.config_file.notice = None;
                s.reveal(&path, tx);
            },
        );
    }
    overlays.push(ToastRegion::new().toast(toast.build(&k)).build(&k));
}

#[cfg(test)]
#[path = "config_file_tests.rs"]
mod tests;
