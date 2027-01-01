//! `hibi-native open` against the Hibi that is already running. The app listens on a socket in
//! its data folder, the command sends it its arguments and prints the answer, and a bar says what
//! arrived and puts the old tabs back. The socket takes `open` and nothing else.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use hibi_theme::{Colors, metrics};
use rune::{Cx, Edge, El, Spring, Transition, Tx, WakeKey, row, text};
use rune_headless::toast::Toast;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, ToastRegion, ToastTimer};
use serde_json::{Value, json};

use crate::session::{State, Tab};
use crate::sidebar::resize::{self, Side};
use crate::ui::{toast_kit, tool};
use crate::{UI, icons, launch};

const SOCKET: &str = "hibi.sock";
const REQUEST_LIMIT: u64 = 64 * 1024;
/// How long a command waits out a restart to update.
const RESTART_PATIENCE: Duration = Duration::from_secs(120);
/// How long a command waits for an app that is busy or still starting.
const PATIENCE: Duration = Duration::from_secs(20);
/// Keys pressed this recently mean the person is mid-sentence, so tabs wait for a pause.
const TYPING_PAUSE: f64 = 1.0;
/// Seconds the bar stays, counted only while the window is in front.
const BAR_SECS: f64 = 10.0;
const WAKE: WakeKey = WakeKey::new(0x4849_424f);
const BAR_WAKE: WakeKey = WakeKey::new(0x4849_4250);

struct Asked {
    args: Vec<OsString>,
    cwd: PathBuf,
    answer: SyncSender<Result<String, String>>,
}

/// The strip as it was before tabs arrived.
struct Strip {
    tabs: Vec<Tab>,
    active: Option<Tab>,
    split: Option<crate::panes::Split>,
    pinned: Vec<Tab>,
    groups: Vec<crate::tab_groups::Group>,
}

struct Arrival {
    label: String,
    /// The strip that arrived. Once it changes, the person has moved on and the bar goes.
    tabs: Vec<Tab>,
    before: Strip,
    /// The workspace that was open, if the request changed it.
    from: Option<PathBuf>,
    /// How many closes Reopen Closed Tab held before this one.
    closes: usize,
    timer: ToastTimer,
    hovered: bool,
}

#[derive(Default)]
pub struct Remote {
    /// Where the socket goes. Unset in tests and captures, which then listen to nothing.
    pub folder: Option<PathBuf>,
    inbox: Option<Receiver<Asked>>,
    waiting: Option<Asked>,
    /// Asked of the Hibi that restarted into this one, and not done by it.
    pub replay: VecDeque<(Vec<String>, PathBuf)>,
    /// When the last edit was made, by the app's clock.
    pub typed_at: Option<f64>,
    arrival: Option<Arrival>,
    now: f64,
}

/// Listens in `folder`, unless another Hibi already does. `wake` runs after each request.
fn listen(folder: &Path, wake: impl Fn() + Send + 'static) -> std::io::Result<Receiver<Asked>> {
    let path = folder.join(SOCKET);
    std::fs::create_dir_all(folder)?;
    if UnixStream::connect(&path).is_ok() {
        return Err(std::io::Error::other("another Hibi is already listening"));
    }
    // What is left of a Hibi that didn't get to remove it.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // A request that makes no sense gets no answer.
            let _ = serve(stream, &send, &wake);
        }
    });
    Ok(receive)
}

fn serve(stream: UnixStream, send: &mpsc::Sender<Asked>, wake: &impl Fn()) -> Option<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut line = String::new();
    BufReader::new((&stream).take(REQUEST_LIMIT))
        .read_line(&mut line)
        .ok()?;
    let request: Value = serde_json::from_str(&line).ok()?;
    let args = request["args"]
        .as_array()?
        .iter()
        .map(|arg| arg.as_str().map(OsString::from))
        .collect::<Option<Vec<_>>>()?;
    let cwd = request["cwd"].as_str()?.into();
    let (answer, answered) = mpsc::sync_channel(1);
    send.send(Asked { args, cwd, answer }).ok()?;
    wake();
    let reply = match answered.recv_timeout(PATIENCE) {
        Ok(Ok(said)) => json!({"ok": true, "message": said}),
        Ok(Err(said)) => json!({"ok": false, "message": said}),
        Err(_) => json!({
            "ok": true,
            "message": "Hibi is waiting on you; the tabs will open when its dialog closes",
        }),
    };
    writeln!(&stream, "{reply}").ok()
}

fn ask(stream: UnixStream, args: &[String], cwd: &Path) -> std::io::Result<(bool, String)> {
    stream.set_read_timeout(Some(PATIENCE + Duration::from_secs(5)))?;
    writeln!(&stream, "{}", json!({"args": args, "cwd": cwd}))?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let reply: Value =
        serde_json::from_str(&line).map_err(|_| std::io::Error::other("Hibi gave no answer"))?;
    let message = reply["message"].as_str().unwrap_or_default().to_owned();
    Ok((reply["ok"].as_bool() == Some(true), message))
}

/// Sends `args` to the Hibi listening in `folder`, starting one with `start` if none is.
pub(crate) fn deliver(
    folder: &Path,
    args: &[String],
    cwd: &Path,
    start: impl FnOnce() -> std::io::Result<()>,
    wait: Duration,
) -> Result<(bool, String), String> {
    let path = folder.join(SOCKET);
    let stream = match UnixStream::connect(&path) {
        Ok(stream) => stream,
        Err(_) => {
            start().map_err(|err| format!("couldn’t start Hibi. {err}"))?;
            let since = Instant::now();
            loop {
                match UnixStream::connect(&path) {
                    Ok(stream) => break stream,
                    Err(_) if since.elapsed() < wait => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => {
                        return Err(
                            "Hibi isn’t listening. If an older Hibi is open, quit it and try again"
                                .into(),
                        );
                    }
                }
            }
        }
    };
    ask(stream, args, cwd).map_err(|err| err.to_string())
}

/// Whether this process is the one to open the tabs itself: `open -a … --args open` started it
/// as the app, and no other Hibi is there to hand them to.
pub fn is_the_app(folder: &Path) -> bool {
    std::os::unix::process::parent_id() == 1 && UnixStream::connect(folder.join(SOCKET)).is_err()
}

/// The bundle this program is part of, if it is installed as an app.
fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = exe.parent()?.parent()?.parent()?;
    app.extension()
        .is_some_and(|ext| ext == "app")
        .then(|| app.to_owned())
}

/// [`deliver`], holding on while Hibi restarts to update: the one going stops answering and
/// the one coming isn't there yet, and a third must not be started between them.
pub(crate) fn deliver_past_restart(
    folder: &Path,
    args: &[String],
    cwd: &Path,
    start: impl Fn() -> std::io::Result<()>,
    wait: Duration,
) -> Result<(bool, String), String> {
    let since = Instant::now();
    loop {
        let restarting = crate::update::handover::under_way(folder);
        let started = deliver(
            folder,
            args,
            cwd,
            || {
                if restarting { Ok(()) } else { start() }
            },
            wait,
        );
        let again = started.is_err()
            && since.elapsed() < RESTART_PATIENCE
            && (restarting || crate::update::handover::under_way(folder));
        if !again {
            return started;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The command's side: hand the request over, say what happened, and bring Hibi forward.
pub fn command(folder: &Path, args: &[String], background: bool) -> ExitCode {
    let bundle = bundle();
    // A data folder of its own is for checks, which Launch Services wouldn't pass on.
    let launched = bundle
        .as_ref()
        .filter(|_| std::env::var_os("HIBI_NATIVE_DATA_DIR").is_none());
    let start = || match launched {
        Some(app) => Command::new("/usr/bin/open")
            .arg("-g")
            .arg(app)
            .status()
            .map(drop),
        None => Command::new(std::env::current_exe()?)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop),
    };
    let cwd = std::env::current_dir().unwrap_or_default();
    match deliver_past_restart(folder, args, &cwd, start, Duration::from_secs(15)) {
        Ok((true, message)) => {
            println!("{message}");
            if !background && let Some(app) = launched {
                let _ = Command::new("/usr/bin/open").arg(app).status();
            }
            ExitCode::SUCCESS
        }
        Ok((false, message)) | Err(message) => {
            eprintln!("Hibi: {message}");
            ExitCode::FAILURE
        }
    }
}

fn tabs_word(n: usize) -> String {
    if n == 1 {
        "1 tab".into()
    } else {
        format!("{n} tabs")
    }
}

impl State {
    /// Starts listening, once there is a window to wake.
    pub fn listen_for_commands(&mut self, wake: impl Fn() + Send + 'static) {
        let Some(folder) = &self.remote.folder else {
            return;
        };
        match listen(folder, wake) {
            Ok(inbox) => self.remote.inbox = Some(inbox),
            Err(err) => eprintln!("Hibi: Commands can’t reach this window: {err}"),
        }
    }

    pub fn poll_remote(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.remote.now = now;
        let mut changed = self.poll_bar(now, tx);
        if self.remote.waiting.is_none() {
            self.remote.waiting = self.replayed().or_else(|| {
                self.remote
                    .inbox
                    .as_ref()
                    .and_then(|inbox| inbox.try_recv().ok())
            });
        }
        if self.remote.waiting.is_none() || self.modal() {
            return changed;
        }
        let composing = self
            .active_note()
            .is_some_and(|i| self.notes[i].edit.is_composing());
        let quiet = self.remote.typed_at.map(|at| at + TYPING_PAUSE);
        if composing || quiet.is_some_and(|quiet| now < quiet) {
            tx.wake_at_key(WAKE, quiet.unwrap_or(now).max(now) + 0.1);
            return changed;
        }
        if let Some(asked) = self.remote.waiting.take() {
            let said = self.take_request(&asked.args, &asked.cwd, now, tx);
            let _ = asked.answer.send(said);
            changed = true;
            // Another may be queued behind it.
            tx.wake_at_key(WAKE, now + 0.05);
        }
        changed
    }

    fn replayed(&mut self) -> Option<Asked> {
        let (args, cwd) = self.remote.replay.pop_front()?;
        Some(Asked {
            args: args.into_iter().map(OsString::from).collect(),
            cwd,
            // Whoever asked has had their answer.
            answer: mpsc::sync_channel(1).0,
        })
    }

    /// Before a restart: lets go of the socket, tells whoever is still waiting, and returns
    /// what they asked for.
    pub fn stop_listening(&mut self) -> Vec<(Vec<String>, PathBuf)> {
        let mut left: Vec<(Vec<String>, PathBuf)> = self.remote.replay.drain(..).collect();
        let Some(inbox) = self.remote.inbox.take() else {
            return left;
        };
        if let Some(folder) = &self.remote.folder {
            let _ = std::fs::remove_file(folder.join(SOCKET));
        }
        for asked in self
            .remote
            .waiting
            .take()
            .into_iter()
            .chain(inbox.try_iter())
        {
            let args = asked.args.iter().filter_map(|arg| arg.to_str());
            left.push((args.map(str::to_owned).collect(), asked.cwd));
            let _ = asked.answer.send(Ok(
                "Hibi is restarting; the tabs will open when it’s back".into()
            ));
        }
        left
    }

    /// Does what `open` asked. Nothing changes if any of it can't be done.
    fn take_request(
        &mut self,
        args: &[OsString],
        cwd: &Path,
        now: f64,
        tx: &mut Tx,
    ) -> Result<String, String> {
        let request = launch::parse(args.iter().cloned())?.ok_or("only `open` is understood")?;
        self.commit_typed_title(tx);
        let open = self.workspace.as_ref().map(|ws| ws.root.clone());
        let wanted = match &request.workspace {
            Some(folder) => Some(
                cwd.join(folder)
                    .canonicalize()
                    .ok()
                    .filter(|folder| folder.is_dir())
                    .ok_or_else(|| format!("{}: no such folder", folder.display()))?,
            ),
            None => open.clone(),
        };
        let switching = wanted != open;
        // Every name is checked before anything moves, against the folder it will open in.
        let listed = match &wanted {
            Some(root) if switching => self.files_in(root)?,
            _ => self.listed_files(),
        };
        let resolved = launch::resolve_in(wanted.as_deref(), &listed, &request, cwd)?;
        self.check_limit(&resolved)?;
        if let Some(root) = wanted.as_ref().filter(|_| switching) {
            self.switch_workspace(root, tx);
            if self.workspace.as_ref().map(|ws| &ws.root) != Some(root) {
                return Err(self
                    .error
                    .clone()
                    .unwrap_or_else(|| "couldn’t open the folder".into()));
            }
        }
        let before = Strip {
            tabs: self.tabs.clone(),
            active: self.active,
            split: self.panes.split,
            pinned: self
                .tabs
                .iter()
                .copied()
                .filter(|&t| self.is_pinned(t))
                .collect(),
            groups: self.groups_snapshot(),
        };
        let closes = self.closes();
        self.open_request(&resolved, request.add)?;
        self.ui.open = false;
        self.focus_active(tx);
        let count = resolved.paths.len();
        let place = self
            .workspace
            .as_ref()
            .map(|ws| ws.root.display().to_string());
        let in_place = place.map_or_else(String::new, |place| format!(" in {place}"));
        if !switching && self.tabs == before.tabs && self.active == before.active {
            return Ok(format!("already showing {}{in_place}", tabs_word(count)));
        }
        let added = self
            .tabs
            .iter()
            .filter(|t| !before.tabs.contains(t))
            .count();
        let mut label = if request.add {
            format!("Added {}", tabs_word(added))
        } else {
            format!("Opened {}", tabs_word(count))
        };
        if switching && let Some(ws) = &self.workspace {
            label = format!("{label} in {}", ws.name);
        }
        self.remote.arrival = Some(Arrival {
            label,
            tabs: self.tabs.clone(),
            before,
            from: open.filter(|_| switching),
            closes,
            timer: ToastTimer::Paused { left: BAR_SECS },
            hovered: false,
        });
        self.poll_bar(now, tx);
        Ok(format!("opened {}{in_place}", tabs_word(count)))
    }

    /// Runs the bar's time down while it can be seen, and drops it once it is stale.
    fn poll_bar(&mut self, now: f64, tx: &mut Tx) -> bool {
        let focused = self.window_in_front();
        let Some(arrival) = &mut self.remote.arrival else {
            return false;
        };
        let held = arrival.hovered || !focused;
        arrival.timer = match arrival.timer {
            ToastTimer::Paused { left } if !held => ToastTimer::Running { due: now + left },
            ToastTimer::Running { due } if held => ToastTimer::Paused {
                left: (due - now).max(0.0),
            },
            timer => timer,
        };
        let over = matches!(arrival.timer, ToastTimer::Running { due } if now >= due);
        if over || arrival.tabs != self.tabs {
            self.remote.arrival = None;
            return true;
        }
        if let ToastTimer::Running { due } = arrival.timer {
            tx.wake_at_key(BAR_WAKE, due);
        }
        false
    }

    /// Puts back the tabs that were there before the request, and the workspace.
    pub fn undo_arrival(&mut self, tx: &mut Tx) {
        let Some(Arrival {
            before,
            from,
            closes,
            ..
        }) = self.remote.arrival.take()
        else {
            return;
        };
        self.forget_closes_after(closes);
        self.tabs = before.tabs;
        self.set_pins(before.pinned);
        self.restore_groups(before.groups);
        self.panes.split = before.split;
        self.active = before.active;
        self.focus_active(tx);
        if let Some(from) = from {
            self.switch_workspace(&from, tx);
        }
    }
}

/// The bar as it looks just after ten tabs arrive, part way through its time.
pub fn scene(s: &mut State) {
    s.remote.arrival = Some(Arrival {
        label: "Opened 10 tabs".into(),
        tabs: s.tabs.clone(),
        before: Strip {
            tabs: Vec::new(),
            active: None,
            split: None,
            pinned: Vec::new(),
            groups: Vec::new(),
        },
        from: None,
        closes: 0,
        timer: ToastTimer::Paused {
            left: BAR_SECS * 0.7,
        },
        hovered: false,
    });
}

/// What the bar says arrived, for tests.
#[cfg(test)]
pub fn bar_label(s: &State) -> Option<&str> {
    s.remote
        .arrival
        .as_ref()
        .map(|arrival| arrival.label.as_str())
}

/// The bar along the bottom after tabs arrive: what came and one way back, as wide as that
/// takes. It is Rune's toast underneath; Rune Kit's has a set width and its own close button.
pub fn overlay(s: &State, cx: &Cx<State>, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    let Some(arrival) = &s.remote.arrival else {
        return;
    };
    let k = &toast_kit(k, theme);
    let undo = Button::new("Undo")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Regular)
        .on_press(State::undo_arrival)
        .build(k)
        .key("remote-undo");
    let dismiss = tool("remote-dismiss", "Dismiss", &icons::CLOSE, false, k)
        .on_press(|s: &mut State| s.remote.arrival = None);
    // The message is one group and what to do about it another, so the wider gap is between.
    let message = row()
        .items_center()
        .gap(metrics::SPACE_2)
        .child(rune::icon(&icons::TERMINAL, metrics::ICON_SIZE).color(k.c.icon_muted))
        .child(
            text(arrival.label.clone())
                .font(UI)
                .color(k.c.text_base)
                .truncate(),
        );
    let actions = row()
        .items_center()
        .gap(metrics::SPACE_1)
        .child(undo)
        .child(dismiss);
    // The buttons sit the same distance from three edges, and the corners share their centres.
    let inset = metrics::SPACE_2 - 2.0;
    let surface = k.elevate(
        row()
            .items_center()
            .gap(metrics::SPACE_4)
            .py(inset)
            .pr(inset)
            .pl(metrics::SPACE_3)
            .max_w(420.0)
            .radius(metrics::RADIUS_CONTROL + inset)
            .fill(k.c.layer_01)
            .child(message)
            .child(actions),
        &k.elevation.floating,
    );
    let toast = Toast::new("remote-arrival")
        .content(surface)
        .label(arrival.label.clone())
        .on_hover_change(|s: &mut State, over, _| {
            if let Some(arrival) = &mut s.remote.arrival {
                arrival.hovered = over;
            }
        })
        .build()
        .transition(Transition::move_edge(Edge::Bottom))
        .motion(Spring::new(0.28, 0.0));
    overlays.push(under_page(s, cx, toast, k));
}

/// Puts a toast at the bottom, centred under the writing and not under the window.
pub fn under_page(s: &State, cx: &Cx<State>, toast: El, k: &Kit) -> El {
    let beside = |open: bool, side| {
        if open && !s.zen && !s.ui.open {
            resize::width(s, cx, side)
        } else {
            0.0
        }
    };
    ToastRegion::new()
        .pin(
            Some(beside(s.sidebar, Side::Left)),
            None,
            Some(beside(s.right_sidebar, Side::Right)),
            Some(metrics::SPACE_4 * 2.0),
        )
        .toast(row().w_full().justify_center().child(toast))
        .build(k)
}
