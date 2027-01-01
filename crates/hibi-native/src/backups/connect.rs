//! Connecting a workspace to a remote: one dialog, opened from the panel or the folder's
//! settings. The looking and the writing are `hibi_workspace::backup`; this words them and runs
//! them off the UI thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use hibi_theme::{Colors, metrics, type_scale};
use hibi_workspace::backup::{
    BadAddress, Cancel, Checked, CreateFailure, Gh, GhState, Question, Refusal, Step, Summary,
    Transport, parse_address, suggested_name,
};
use rune::{El, TextEdit, TextStyle, Tx, Waker, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, TextInput};

use crate::session::State;
use crate::workspace::folder_name;
use crate::{SANS, color, ui};

pub const ADDRESS: &str = "remote-address";
pub(super) const LEFT_OUT: &str = "The password in that address was left out.";
const NAME: &str = "remote-name";
/// Where `Make one on GitHub` goes.
const NEW: &str = "https://github.com/new?visibility=private&name=";

/// Where `gh` comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GhFrom {
    /// Nowhere, as in tests and captures.
    #[default]
    Nowhere,
    /// Wherever it is installed.
    System,
    /// A stand-in.
    #[cfg_attr(not(test), allow(dead_code))]
    At(PathBuf),
}

enum Message {
    Gh(GhState),
    Step(Step),
    Created(Result<String, CreateFailure>),
    Checked(Result<Checked, Refusal>),
    /// Carries what was connected to, for a person.
    Connected(Result<String, Refusal>),
    Switched(Result<Transport, Refusal>),
}

struct Job {
    cancel: Cancel,
    from: Receiver<Message>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub enum Stage {
    Form,
    Working(String),
    /// Looked at, and waiting for a person to agree.
    Ask(Box<Checked>),
    /// Connected. Holds what it is connected to, for a person.
    Done(String),
}

/// The dialog.
pub struct Connect {
    pub root: PathBuf,
    pub address: TextEdit,
    pub name: TextEdit,
    /// Whether `gh` can make a repository. `None` without `gh`, signed out, or not yet known.
    pub gh: Option<GhState>,
    pub stage: Stage,
    /// Why the address, or the new repository, didn't work.
    pub failed: Option<String>,
    pub create_failed: Option<String>,
    /// Said once beside the address.
    pub note: Option<&'static str>,
    gh_job: Option<Job>,
    job: Option<Job>,
}

/// Changing how a connected repository is reached.
pub struct Switching {
    pub root: PathBuf,
    pub doing: Option<String>,
    pub failed: Option<String>,
    job: Option<Job>,
}

impl Connect {
    pub fn new(root: PathBuf, address: &str) -> Self {
        let name = suggested_name(&folder_name(&root));
        Self {
            root,
            address: TextEdit::new(address),
            name: TextEdit::new(&name),
            gh: None,
            stage: Stage::Form,
            failed: None,
            create_failed: None,
            note: None,
            gh_job: None,
            job: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some() || self.gh_job.is_some()
    }
}

impl Switching {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// Runs `work` on a thread of its own, which can say how far it has come.
fn spawn(s: &State, work: impl FnOnce(&Sender<Message>, &Cancel) + Send + 'static) -> Job {
    let (send, from) = channel();
    let cancel = Cancel::default();
    let stop = cancel.clone();
    let waker = s.backups.waker.clone();
    std::thread::spawn(move || {
        work(&send, &stop);
        if let Some(wake) = waker {
            wake();
        }
    });
    Job { cancel, from }
}

/// Sends a step and wakes the app to show it.
fn progress(send: &Sender<Message>, waker: Option<Waker>) -> impl Fn(Step) + use<> {
    let send = send.clone();
    move |step| {
        let _ = send.send(Message::Step(step));
        if let Some(wake) = &waker {
            wake();
        }
    }
}

fn gh(s: &State) -> Option<Gh> {
    let path = match &s.backups.gh {
        GhFrom::Nowhere => return None,
        GhFrom::At(path) => path.clone(),
        GhFrom::System => hibi_workspace::tools::find("gh", None, None, None)?.path,
    };
    let mut gh = Gh::new(path);
    for (key, value) in &s.backups.env {
        gh = gh.env(key.clone(), value.clone());
    }
    Some(gh)
}

/// Opens the dialog for `root`.
pub fn open(s: &mut State, root: PathBuf, tx: &mut Tx) {
    s.backups.popover = false;
    let known = s.backups.known(&root);
    let link = known.and_then(|known| match &known.summary {
        Some(Summary::Repository(overview)) => Some(overview.link.clone()),
        _ => None,
    });
    let origin = link.and_then(|link| link.origin).unwrap_or_default();
    let mut connect = Connect::new(root, &origin);
    if let Some(gh) = gh(s) {
        connect.gh_job = Some(spawn(s, move |send, cancel| {
            let _ = send.send(Message::Gh(gh.state(cancel)));
        }));
    }
    s.backups.remote = Some(connect);
    tx.focus_when_shown(ADDRESS, false);
}

/// Opens the dialog on what is connected: where to, how, and the way to switch.
pub fn show(s: &mut State, root: PathBuf, _: &mut Tx) {
    s.backups.popover = false;
    let Some(Summary::Repository(overview)) = s
        .backups
        .known(&root)
        .and_then(|known| known.summary.as_ref())
    else {
        return;
    };
    let Some((name, _)) = overview.link.to.clone() else {
        return;
    };
    let mut connect = Connect::new(root, "");
    connect.stage = Stage::Done(name);
    s.backups.remote = Some(connect);
}

/// Stops whatever is being done and puts the dialog away.
pub fn close(s: &mut State) {
    s.backups.remote = None;
    forget_switch(s);
}

/// Lets go of why the other way wasn't switched to, once the place that said it is left. Nothing
/// changed, so it isn't worth saying again.
pub(super) fn forget_switch(s: &mut State) {
    if !s.backups.switching.as_ref().is_some_and(Switching::busy) {
        s.backups.switching = None;
    }
}

/// Why the other way isn't used, and that the one that works still is.
fn not_switched(s: &State, root: &Path, why: &Refusal) -> String {
    let link = match s
        .backups
        .known(root)
        .and_then(|known| known.summary.as_ref())
    {
        Some(Summary::Repository(overview)) => overview.link.clone(),
        _ => return refused(why, false),
    };
    let now = link.to.and_then(|(_, how)| via(how));
    match (why, link.other.and_then(via), now) {
        (Refusal::NoAccess(_), Some(other), Some(now)) => {
            format!("{other} isn’t set up on this Mac, so backups still use {now}.")
        }
        (_, _, Some(now)) => format!("{} Backups still use {now}.", refused(why, false)),
        _ => refused(why, false),
    }
}

/// Words for a refusal. Code is between backticks.
pub(super) fn refused(refusal: &Refusal, gh: bool) -> String {
    let token = |host: &str| {
        if gh && host == "github.com" {
            " Running `gh auth setup-git` signs Git in."
        } else {
            ""
        }
    };
    match refusal {
        Refusal::Address(why) => match why {
            BadAddress::Empty => "Type an address.".to_owned(),
            BadAddress::Unsafe => "That isn’t a repository address.".to_owned(),
            BadAddress::Unsupported => "Use an SSH or HTTPS address, or a folder.".to_owned(),
            BadAddress::NotARepository => {
                "Write it as `you/notes`, or paste the repository’s link.".to_owned()
            }
            BadAddress::NotWhole => "Give the whole path, from `/` or `~/`.".to_owned(),
        },
        Refusal::GitMissing => "Git isn’t installed.".to_owned(),
        Refusal::NotARepository => "This folder isn’t a Git repository yet.".to_owned(),
        Refusal::Blocked(blocker) => super::words::blocked(blocker).map_or_else(
            || "The repository isn’t ready.".to_owned(),
            |line| format!("{} {}", line.text, line.detail),
        ),
        Refusal::NoAccess(host) => format!(
            "{host} didn’t accept this Mac. Add your SSH key there, or sign in for HTTPS.{}",
            token(host)
        ),
        Refusal::UnknownHost(host) => {
            format!("SSH doesn’t know {host} yet. Run `ssh -T git@{host}` once, then try again.")
        }
        Refusal::HostChanged(host) => {
            format!("The SSH key of {host} has changed. Find out why before connecting.")
        }
        Refusal::NoPermission(host) => {
            format!("You can’t push there. Ask for write access on {host}.")
        }
        Refusal::NotFound => {
            "No repository there, or you can’t see it. Check the address.".to_owned()
        }
        Refusal::Offline(host) if host.is_empty() => "Can’t reach that folder.".to_owned(),
        Refusal::Offline(host) => format!("Can’t reach {host}. Check the connection."),
        Refusal::TimedOut(host) => format!("{host} took too long. Try again."),
        Refusal::Unrelated => {
            "It has a history of its own. Use an empty repository instead.".to_owned()
        }
        Refusal::HasStarter(files) => format!(
            "It already has {}. Use an empty repository instead.",
            listed(files)
        ),
        Refusal::HasContent => {
            "It already has files. Clone it, or use an empty repository.".to_owned()
        }
        Refusal::InTheWay(files) => format!(
            "{} here would be overwritten. Move it, then try again.",
            listed(files)
        ),
        Refusal::Changed => "The repository changed meanwhile. Try again.".to_owned(),
        Refusal::Busy => "A backup is running. Try again in a moment.".to_owned(),
        Refusal::Cancelled => String::new(),
        Refusal::Other(said) => said.clone(),
    }
}

fn listed(files: &[String]) -> String {
    match files {
        [] => "files".to_owned(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, rest @ ..] => format!("{first} and {} more", rest.len()),
    }
}

pub(super) fn not_made(why: &CreateFailure, name: &str) -> String {
    match why {
        CreateFailure::BadName => "Use letters, numbers, dots and dashes.".to_owned(),
        CreateFailure::Taken => {
            format!("{name} already exists. Pick another name, or connect to it above.")
        }
        CreateFailure::NotAllowed(owner) => {
            format!("You can’t create repositories in {owner}. Pick another owner.")
        }
        CreateFailure::SignedOut => "Run `gh auth login`, then try again.".to_owned(),
        CreateFailure::Offline => "Can’t reach GitHub. Check the connection.".to_owned(),
        CreateFailure::TimedOut => "GitHub took too long. It may still have made it.".to_owned(),
        CreateFailure::Cancelled => String::new(),
        CreateFailure::Other(said) => said.clone(),
    }
}

pub(super) fn doing(step: &Step) -> String {
    match step {
        Step::Trying(Transport::Ssh, _) => "Checking SSH…",
        Step::Trying(Transport::Folder, _) => "Checking the folder…",
        Step::Trying(Transport::Https | Transport::Http, _) => "Checking HTTPS…",
        Step::Public => "Checking who can read it…",
        Step::Comparing => "Comparing what’s there…",
        Step::Connecting => "Connecting…",
    }
    .to_owned()
}

pub fn via(transport: Transport) -> Option<&'static str> {
    match transport {
        Transport::Ssh => Some("SSH"),
        Transport::Https => Some("HTTPS"),
        Transport::Http => Some("HTTP"),
        Transport::Folder => None,
    }
}

/// Looks at the address as typed.
fn submit(s: &mut State, _: &mut Tx) {
    let Some(connect) = &mut s.backups.remote else {
        return;
    };
    if connect.job.is_some() {
        return;
    }
    let typed = connect.address.text.trim().to_owned();
    if typed.is_empty() {
        return;
    }
    connect.failed = None;
    connect.create_failed = None;
    connect.note = None;
    let address = match parse_address(&typed) {
        Ok(address) => address,
        Err(why) => {
            connect.failed = Some(refused(&Refusal::Address(why), false));
            return;
        }
    };
    if address.secret {
        // Not left in the field, nor in what it can undo.
        let clean = address.forms.last().map(|form| form.url.clone());
        connect.address = TextEdit::new(&clean.unwrap_or_default());
        connect.note = Some(LEFT_OUT);
    }
    connect.stage = Stage::Working("Checking…".to_owned());
    let root = connect.root.clone();
    let engine = super::engine(s, &root);
    let waker = s.backups.waker.clone();
    let job = spawn(s, move |send, cancel| {
        let step = progress(send, waker);
        let _ = send.send(Message::Checked(engine.check(&address, cancel, &step)));
    });
    if let Some(connect) = &mut s.backups.remote {
        connect.job = Some(job);
    }
}

/// Makes a private repository with `gh`, then connects to it.
fn create(s: &mut State, _: &mut Tx) {
    let Some(gh) = gh(s) else { return };
    let Some(connect) = &mut s.backups.remote else {
        return;
    };
    if connect.job.is_some() {
        return;
    }
    connect.failed = None;
    connect.create_failed = None;
    connect.note = None;
    let name = connect.name.text.trim().to_owned();
    connect.stage = Stage::Working("Creating it on GitHub…".to_owned());
    let job = spawn(s, move |send, cancel| {
        let _ = send.send(Message::Created(gh.create(&name, cancel)));
    });
    if let Some(connect) = &mut s.backups.remote {
        connect.job = Some(job);
    }
}

/// Writes what was looked at, and backs up.
fn apply(s: &mut State, checked: Box<Checked>) {
    let Some(connect) = &mut s.backups.remote else {
        return;
    };
    connect.stage = Stage::Working("Connecting…".to_owned());
    let root = connect.root.clone();
    let engine = super::engine(s, &root);
    let job = spawn(s, move |send, cancel| {
        let result = engine.connect(&checked, cancel, &|_| {});
        let _ = send.send(Message::Connected(result.map(|()| checked.name)));
    });
    if let Some(connect) = &mut s.backups.remote {
        connect.job = Some(job);
    }
}

fn agree(s: &mut State, _: &mut Tx) {
    let Some(connect) = &mut s.backups.remote else {
        return;
    };
    if let Stage::Ask(_) = connect.stage
        && let Stage::Ask(checked) = std::mem::replace(&mut connect.stage, Stage::Form)
    {
        apply(s, checked);
    }
}

/// Back to the form, leaving what was typed.
fn back(s: &mut State, tx: &mut Tx) {
    if let Some(connect) = &mut s.backups.remote {
        connect.job = None;
        connect.stage = Stage::Form;
        tx.focus_when_shown(ADDRESS, false);
    }
}

/// Reaches the connected repository the other way, after seeing that it works.
pub fn switch(s: &mut State, root: PathBuf, _: &mut Tx) {
    if s.backups.switching.as_ref().is_some_and(Switching::busy) {
        return;
    }
    let engine = super::engine(s, &root);
    let waker = s.backups.waker.clone();
    let job = spawn(s, move |send, cancel| {
        let step = progress(send, waker);
        let _ = send.send(Message::Switched(engine.switch_transport(cancel, &step)));
    });
    s.backups.switching = Some(Switching {
        root,
        doing: Some("Checking…".to_owned()),
        failed: None,
        job: Some(job),
    });
}

/// Takes what the threads have said.
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let mut changed = false;
    // A question about one folder is withdrawn when another takes its place.
    if let Some(connect) = &s.backups.remote {
        let open = s
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.root == connect.root);
        let paged = s.ui.open && s.ui.selected_workspace.as_ref() == Some(&connect.root);
        if !(open && !s.ui.open || paged) || !super::enabled_for(s, &connect.root) {
            s.backups.remote = None;
            changed = true;
        }
    }
    if let Some(connect) = &mut s.backups.remote
        && let Some(job) = &connect.gh_job
    {
        match job.from.try_recv() {
            Ok(Message::Gh(state)) => {
                connect.gh = Some(state);
                connect.gh_job = None;
                changed = true;
            }
            Ok(_) | Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => connect.gh_job = None,
        }
    }
    while let Some(connect) = &mut s.backups.remote
        && let Some(job) = &connect.job
    {
        let message = match job.from.try_recv() {
            Ok(message) => message,
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                connect.job = None;
                break;
            }
        };
        changed = true;
        take(s, message, tx);
    }
    while let Some(switching) = &mut s.backups.switching
        && let Some(job) = &switching.job
    {
        match job.from.try_recv() {
            Ok(Message::Step(step)) => switching.doing = Some(doing(&step)),
            Ok(Message::Switched(result)) => {
                switching.job = None;
                switching.doing = None;
                let root = switching.root.clone();
                let failed = result.err().map(|why| not_switched(s, &root, &why));
                if let Some(switching) = &mut s.backups.switching {
                    switching.failed = failed;
                }
                s.backups.changed();
            }
            Ok(_) | Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                switching.job = None;
                switching.doing = None;
            }
        }
        changed = true;
    }
    changed
}

fn gh_here(from: &GhFrom) -> bool {
    *from != GhFrom::Nowhere
}

fn take(s: &mut State, message: Message, tx: &mut Tx) {
    let Some(connect) = &mut s.backups.remote else {
        return;
    };
    let has_gh = connect.gh.is_some();
    match message {
        Message::Step(step) => connect.stage = Stage::Working(doing(&step)),
        Message::Created(Ok(url)) => {
            connect.job = None;
            connect.stage = Stage::Form;
            connect.address = TextEdit::new(&url);
            submit(s, tx);
        }
        Message::Created(Err(why)) => {
            connect.job = None;
            connect.stage = Stage::Form;
            let line = not_made(&why, connect.name.text.trim());
            connect.create_failed = Some(line).filter(|line| !line.is_empty());
        }
        Message::Checked(Ok(checked)) => {
            connect.job = None;
            if checked.questions.is_empty() {
                apply(s, Box::new(checked));
            } else {
                connect.stage = Stage::Ask(Box::new(checked));
            }
        }
        Message::Checked(Err(why)) => {
            connect.job = None;
            connect.stage = Stage::Form;
            connect.failed = Some(refused(&why, has_gh)).filter(|line| !line.is_empty());
            tx.focus_when_shown(ADDRESS, false);
        }
        Message::Connected(result) => {
            connect.job = None;
            match result {
                Ok(name) => {
                    connect.stage = Stage::Done(name);
                    let root = connect.root.clone();
                    super::connected(s, root, tx);
                }
                Err(why) => {
                    connect.stage = Stage::Form;
                    connect.failed = Some(refused(&why, has_gh));
                }
            }
        }
        Message::Gh(_) | Message::Switched(_) => {}
    }
}

fn small() -> TextStyle {
    TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(18.0)
}

/// A line of the dialog, with what is between backticks as code.
pub(super) fn line(key: &str, words: &str, ink: rune::Color, theme: &Colors) -> El {
    let mut parts = words.splitn(3, '`');
    let before = parts.next().unwrap_or_default();
    let code = parts.next();
    let after = parts.next().unwrap_or_default();
    let element = match code {
        Some(code) => {
            let line = text(format!("{before}{code}{after}"))
                .font(small())
                .color(ink)
                .wrap_anywhere();
            ui::code(line, before.len()..before.len() + code.len(), theme)
        }
        None => text(words.to_owned()).font(small()).color(ink).wrap(),
    };
    element.key(key.to_owned()).w_full()
}

fn heading(words: String, theme: &Colors) -> El {
    text(words)
        .font(TextStyle::new(type_scale::SM, 500.0).family(SANS).lh(18.0))
        .color(color(theme.ink))
}

fn field(
    edit: &TextEdit,
    key: &'static str,
    label: String,
    placeholder: &str,
    lens: fn(&mut Connect) -> &mut TextEdit,
    enter: fn(&mut State, &mut Tx),
    k: &Kit,
) -> El {
    TextInput::new(edit)
        .label(label)
        .placeholder(placeholder.to_owned())
        .width(None)
        .on_edit(rune::edit_access(move |s: &mut State| {
            // The dialog is there while its field is.
            lens(s.backups.remote.as_mut().expect("open"))
        }))
        .on_submit(move |s: &mut State, tx: &mut Tx| enter(s, tx))
        .build(k)
        .key(key)
}

fn form(s: &State, connect: &Connect, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let muted = color(theme.muted);
    let danger = color(theme.status_danger);
    let address = row()
        .w_full()
        .gap(metrics::SPACE_2)
        .center_y()
        .child(col().grow(1.0).min_w(0.0).child(field(
            &connect.address,
            ADDRESS,
            ui::case_names(low, "Repository address"),
            &ui::case_names(low, "you/notes, a link or an address"),
            |c| &mut c.address,
            submit,
            k,
        )))
        .child(
            Button::new(ui::case_names(low, "Connect"))
                .variant(ButtonVariant::Contrast)
                .disabled(connect.address.text.trim().is_empty())
                .on_press(submit)
                .build(k)
                .key("remote-connect"),
        );
    let mut body = col()
        .key("remote-form")
        .w_full()
        .gap(metrics::SPACE_2)
        .child(address)
        .children(
            connect
                .failed
                .as_ref()
                .map(|why| line("remote-failed", &ui::case_names(low, why), danger, theme)),
        )
        .children(
            connect
                .note
                .map(|note| line("remote-note", &ui::case_names(low, note), muted, theme)),
        );
    if connect.gh == Some(GhState::SignedIn) {
        let create_row = row()
            .w_full()
            .gap(metrics::SPACE_2)
            .center_y()
            .child(col().grow(1.0).min_w(0.0).child(field(
                &connect.name,
                NAME,
                ui::case_names(low, "Name of the new repository"),
                "notes",
                |c| &mut c.name,
                create,
                k,
            )))
            .child(
                Button::new(ui::case_names(low, "Create"))
                    .disabled(connect.name.text.trim().is_empty())
                    .on_press(create)
                    .build(k)
                    .key("remote-create"),
            );
        body = body
            .child(
                heading(
                    ui::case_names(low, "Or a new private repository on GitHub"),
                    theme,
                )
                .key("remote-new")
                .mt(metrics::SPACE_3),
            )
            .child(create_row)
            .children(connect.create_failed.as_ref().map(|why| {
                line(
                    "remote-create-failed",
                    &ui::case_names(low, why),
                    danger,
                    theme,
                )
            }));
    } else {
        let name = connect.name.text.clone();
        let make = text(ui::case_names(low, "Make one on GitHub"))
            .key("remote-on-github")
            .role("link")
            .focusable(true)
            .font(small())
            .color(color(theme.accent))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if let Err(err) = tx.open_url(&format!("{NEW}{name}")) {
                    s.error = Some(format!("Couldn’t open the browser. {err}"));
                }
            });
        body = body.child(row().child(make));
    }
    body
}

fn questions(s: &State, checked: &Checked, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let warn = color(theme.status_warning);
    let ink = color(theme.ink);
    let mut lines = col()
        .key("remote-questions")
        .w_full()
        .gap(metrics::SPACE_2)
        .child(ui::path(
            text(checked.name.clone()).font(small()).wrap_anywhere(),
            0..checked.name.len(),
            theme,
        ));
    let mut public = false;
    for (i, question) in checked.questions.iter().enumerate() {
        let key = format!("remote-question-{i}");
        lines = lines.child(match question {
            Question::Public => {
                public = true;
                line(
                    &key,
                    &ui::case_names(low, "Anyone can read this repository."),
                    warn,
                    theme,
                )
            }
            Question::MaybePublic => {
                public = true;
                line(
                    &key,
                    &ui::case_names(low, "Hibi couldn’t check whether anyone can read it."),
                    warn,
                    theme,
                )
            }
            Question::ReplaceOrigin(url) => line(
                &key,
                &format!(
                    "`origin` {} {url}. {}",
                    ui::case_names(low, "is"),
                    ui::case_names(low, "It will point here instead.")
                ),
                ink,
                theme,
            ),
            Question::Whole(top) => line(
                &key,
                &format!(
                    "{} `{}`, {}",
                    ui::case_names(low, "This folder is part of"),
                    crate::settings::display_path(top),
                    ui::case_names(low, "and all of its history goes there.")
                ),
                ink,
                theme,
            ),
        });
    }
    let go = Button::new(ui::case_names(
        low,
        if public { "Connect anyway" } else { "Connect" },
    ))
    .variant(if public {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Contrast
    })
    .on_press(agree)
    .build(k)
    .key("remote-agree");
    lines.child(
        row()
            .w_full()
            .mt(metrics::SPACE_2)
            .gap(metrics::SPACE_2)
            .justify_end()
            .child(
                Button::new(ui::case_names(low, "Back"))
                    .on_press(back)
                    .build(k)
                    .key("remote-back"),
            )
            .child(go),
    )
}

fn done(s: &State, connect: &Connect, name: &str, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let muted = color(theme.muted);
    // The switch may have changed it since.
    let link = match s
        .backups
        .known(&connect.root)
        .and_then(|known| known.summary.as_ref())
    {
        Some(Summary::Repository(overview)) => Some(&overview.link),
        _ => None,
    };
    let how = link.and_then(|link| link.to.as_ref().map(|(_, how)| *how));
    let said = match how.and_then(via) {
        Some(how) => format!("{} {how}.", ui::case_names(low, "Connected, via")),
        None => ui::case_names(low, "Connected."),
    };
    let mut body = col()
        .key("remote-done")
        .w_full()
        .gap(metrics::SPACE_2)
        .child(ui::path(
            text(name.to_owned()).font(small()).wrap_anywhere(),
            0..name.len(),
            theme,
        ))
        .child(line("remote-connected", &said, color(theme.ink), theme));
    // What the first backup is coming to.
    let known = s.backups.known(&connect.root);
    let pushed = if s.backups.running(&connect.root) {
        Some((ui::case_names(low, "Pushing…"), muted))
    } else {
        known.and_then(|known| {
            let status = known.status.as_ref()?;
            let overview = match &known.summary {
                Some(Summary::Repository(overview)) => Some(&**overview),
                _ => None,
            };
            let wrong = known
                .problem
                .clone()
                .or_else(|| super::words::left_wrong(status, overview));
            Some(match wrong {
                Some(wrong) => (
                    format!(
                        "{} {}",
                        ui::case_names(low, wrong.text),
                        ui::case_names(low, wrong.detail)
                    ),
                    color(theme.status_warning),
                ),
                None => return None,
            })
        })
    };
    body = body.children(pushed.map(|(words, ink)| line("remote-pushed", &words, ink, theme)));
    let switch = switch_button(s, &connect.root, link.and_then(|link| link.other), k);
    body = body.children(
        s.backups
            .switching
            .as_ref()
            .filter(|w| w.root == connect.root)
            .and_then(|w| w.failed.as_ref())
            .map(|why| {
                line(
                    "remote-switch-failed",
                    &ui::case_names(low, why),
                    color(theme.status_warning),
                    theme,
                )
            }),
    );
    body.child(
        row()
            .w_full()
            .mt(metrics::SPACE_2)
            .gap(metrics::SPACE_2)
            .center_y()
            .children(switch)
            .child(spacer())
            .child(
                Button::new(ui::case_names(low, "Done"))
                    .on_press(|s: &mut State, _: &mut Tx| close(s))
                    .build(k)
                    .key("remote-close"),
            ),
    )
}

/// The quiet way to the other transport, or what it is doing.
pub(super) fn switch_button(
    s: &State,
    root: &Path,
    other: Option<Transport>,
    k: &Kit,
) -> Option<El> {
    let low = s.ui.prefs.lowercase_ui;
    let how = other.and_then(via)?;
    let doing = s
        .backups
        .switching
        .as_ref()
        .filter(|w| w.root == root)
        .and_then(|w| w.doing.clone());
    let busy = doing.is_some();
    let label = doing.map_or_else(
        || format!("{} {how}", ui::case_names(low, "Use")),
        |doing| ui::case_names(low, doing),
    );
    let target = root.to_path_buf();
    Some(
        Button::new(label)
            .disabled(busy)
            .on_press(move |s: &mut State, tx: &mut Tx| switch(s, target.clone(), tx))
            .build(k)
            .key("remote-switch"),
    )
}

/// The dialog itself.
pub fn overlay(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) {
    // Who commits is asked for from here and from Settings, so its dialog is drawn with this one.
    crate::settings::committer_dialog(s, theme, k, overlays);
    let Some(connect) = &s.backups.remote else {
        return;
    };
    let low = s.ui.prefs.lowercase_ui;
    let muted = color(theme.muted);
    let body = match &connect.stage {
        Stage::Form => form(s, connect, theme, k),
        Stage::Working(doing) => col()
            .key("remote-working")
            .w_full()
            .gap(metrics::SPACE_3)
            .child(line("remote-doing", &ui::case_names(low, doing), muted, theme).role("status"))
            .child(
                row().w_full().justify_end().child(
                    Button::new(ui::case_names(low, "Cancel"))
                        .on_press(back)
                        .build(k)
                        .key("remote-cancel"),
                ),
            ),
        Stage::Ask(checked) => questions(s, checked, theme, k),
        Stage::Done(name) => done(s, connect, name, theme, k),
    };
    let mut content = col()
        .key("remote-content")
        .w_full()
        .px(metrics::SPACE_4)
        .pb(metrics::SPACE_4)
        .gap(metrics::SPACE_3)
        .child(body);
    if matches!(connect.stage, Stage::Form | Stage::Working(_)) {
        content = content.child(line(
            "remote-once",
            &ui::case_names(low, "Hibi warns you if the repository is public."),
            muted,
            theme,
        ));
    }
    let mut dialog = Dialog::new("remote-dialog", ui::case_names(low, "Connect to a remote"));
    // Settings asks with a word of a sentence, which Rune can’t find for itself.
    if s.ui.open {
        dialog = dialog.focus_return("remote");
    }
    dialog
        .open(true)
        .width(420.0)
        .fit()
        .close_button(true)
        .on_close_tx(|s: &mut State, _: &mut Tx| close(s))
        .child(content)
        .build(k, overlays);
}
