//! Captures of backups for `--snap`. What they show is made up, so nothing is read or run.

use std::sync::mpsc::channel;

use hibi_workspace::agent::{AgentError, Covers, Other};
use hibi_workspace::backup::{
    Cancel, Change, ChangeKind, Checked, GhState, Gone, HIBI, Identity, LastBackup, LeftOut, Link,
    Overview, Question, Status, StatusResult, Summary, Transport, now,
};
use rune::TextEdit;

use super::closed::{Host, Unavailable};
use super::connect::{Connect, Stage};
use super::{Running, SUGGESTED_IDENTITY};
use crate::session::State;
use crate::sidebar::View;

fn change(path: &str, kind: ChangeKind, lines: Option<(u64, u64)>) -> Change {
    Change {
        path: path.to_owned(),
        old_path: None,
        kind,
        lines,
        left_out: None,
        tracked_secret: false,
    }
}

fn changes() -> Vec<Change> {
    use ChangeKind::{Changed, Deleted, New, Renamed};
    let mut all = vec![
        change("2026/12/29.md", New, Some((14, 0))),
        change("Lab report.md", Changed, Some((12, 3))),
        change("Reading list.md", Changed, Some((2, 2))),
        change(
            "Roadmap for the spring term and everything after it.md",
            Renamed,
            None,
        ),
        change("attachments/whiteboard.png", New, None),
        change("courses/math-3012/Index.md", Changed, Some((1, 0))),
        change("courses/cs-2200/Index.md", Changed, Some((4, 1))),
        change("Old plan.md", Deleted, Some((0, 31))),
    ];
    let mut secret = change("scripts/.env", New, None);
    secret.left_out = Some(LeftOut::Secret);
    all.push(secret);
    all
}

fn status(result: StatusResult, reason: Option<&str>) -> Status {
    Status {
        version: 1,
        by: HIBI.to_owned(),
        interval: 1800,
        started: now() - 18 * 60,
        finished: now() - 18 * 60,
        next: Some(now() + 12 * 60),
        result: Some(result),
        reason: reason.map(str::to_owned),
        message: String::new(),
    }
}

/// The Backups view over a workspace with `set` applied to what it last found.
fn view(s: &mut State, set: impl FnOnce(&mut Overview)) {
    let dir = std::env::temp_dir()
        .join("hibi-native-scene-backups")
        .join("Notes");
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in [
        ("2026/12/29.md", "# Tuesday\n"),
        (
            "Lab report.md",
            "The titration ran twice. The second run agrees with the first to \
             within a drop.\n",
        ),
        ("Reading list.md", "# Reading list\n"),
        ("courses/math-3012/Index.md", "# Math\n"),
        ("courses/cs-2200/Index.md", "# Systems\n"),
    ] {
        let file = dir.join(path);
        let _ = std::fs::create_dir_all(file.parent().expect("parent"));
        let _ = std::fs::write(file, text);
    }
    if let Err(err) = s.open_workspace(&dir) {
        s.error = Some(err.to_string());
        return;
    }
    let root = dir.canonicalize().unwrap_or(dir);
    if let Some(ws) = &mut s.workspace {
        ws.name = "Notes".into();
    }
    let _ = s.open_file(&root.join("Lab report.md"));
    s.ui.prefs.edit_workspace(&root, |w| w.backups = true);
    s.backups.frozen = true;
    s.view = View::Backups;
    let changes = changes();
    let mut overview = Overview {
        git_dir: root.join(".git"),
        blocker: None,
        branch: Some("main".into()),
        upstream: Some("origin/main".into()),
        link: Default::default(),
        unpushed: Some(0),
        last: Some(LastBackup {
            time: now() - 18 * 60,
            subject: "vault backup".into(),
        }),
        total: changes.len(),
        left_out: changes.iter().filter(|c| c.left_out.is_some()).count(),
        changes,
        gone: None,
        status: Some(status(StatusResult::Ok, None)),
        identity: Some(Identity {
            name: SUGGESTED_IDENTITY.0.into(),
            email: SUGGESTED_IDENTITY.1.into(),
        }),
        error: None,
    };
    set(&mut overview);
    let known = s.backups.known_mut(&root);
    known.status.clone_from(&overview.status);
    known.summary = Some(Summary::Repository(Box::new(overview)));
}

fn nothing_left(overview: &mut Overview) {
    overview.changes.clear();
    overview.total = 0;
    overview.left_out = 0;
}

pub fn changes_scene(s: &mut State) {
    view(s, |_| {});
}

pub fn running_scene(s: &mut State) {
    view(s, |_| {});
    let Some(root) = super::root(s) else { return };
    let (send, done) = channel();
    // Kept, so the run never ends.
    std::mem::forget(send);
    s.backups.running = Some(Running {
        root,
        by_hand: true,
        cancel: Cancel::default(),
        done,
        sent: None,
    });
}

pub fn nothing_scene(s: &mut State) {
    view(s, nothing_left);
}

pub fn not_pushed_scene(s: &mut State) {
    view(s, |overview| {
        nothing_left(overview);
        overview.unpushed = Some(3);
        overview.status = Some(status(StatusResult::NotPushed, Some("offline")));
    });
}

pub fn conflict_scene(s: &mut State) {
    view(s, |overview| {
        overview.changes.truncate(2);
        overview.total = 2;
        overview.unpushed = Some(1);
        overview.status = Some(status(StatusResult::Conflict, Some("conflict")));
    });
}

pub fn held_scene(s: &mut State) {
    view(s, |overview| {
        overview.changes = (1..=142)
            .map(|i| {
                change(
                    &format!("archive/Meeting {i}.md"),
                    ChangeKind::Deleted,
                    Some((0, 12)),
                )
            })
            .collect();
        overview.total = 142;
        overview.gone = Some(Gone {
            count: 142,
            notes: true,
        });
        overview.status = Some(status(StatusResult::Failed, Some("held")));
    });
}

pub fn confirm_scene(s: &mut State) {
    held_scene(s);
    if let Some(root) = super::root(s) {
        s.backups.confirm = Some((root, 142));
    }
}

pub fn message_scene(s: &mut State) {
    view(s, |_| {});
    let Some(root) = super::root(s) else { return };
    s.backups.known_mut(&root).message = TextEdit::new("Before the rewrite");
    s.backups.popover = true;
}

pub fn no_upstream_scene(s: &mut State) {
    view(s, |overview| {
        nothing_left(overview);
        overview.upstream = None;
        overview.unpushed = None;
    });
}

pub fn no_identity_scene(s: &mut State) {
    view(s, |overview| {
        overview.identity = None;
        overview.blocker = Some(hibi_workspace::backup::Blocker::NoIdentity);
        overview.status = None;
        overview.last = None;
        overview.upstream = None;
        overview.unpushed = None;
    });
}

pub fn no_repository_scene(s: &mut State) {
    view(s, |_| {});
    let Some(root) = super::root(s) else { return };
    let known = s.backups.known_mut(&root);
    known.summary = Some(Summary::NotARepository);
    known.status = None;
}

/// The workspace's settings, with backups on.
pub fn settings_scene(s: &mut State) {
    view(s, |_| {});
    let Some(root) = super::root(s) else { return };
    s.recent = vec![root.clone()];
    s.ui.open = true;
    s.ui.section = crate::settings::Section::Workspace;
    s.ui.selected_workspace = Some(root);
}

/// The dialog over a workspace with nowhere to push to, with `set` applied to it.
fn dialog(s: &mut State, set: impl FnOnce(&mut Connect)) {
    no_upstream_scene(s);
    let Some(root) = super::root(s) else { return };
    let mut connect = Connect::new(root, "");
    set(&mut connect);
    s.backups.remote = Some(connect);
}

fn failed(s: &mut State, address: &str, why: &str) {
    dialog(s, |connect| {
        connect.address = TextEdit::new(address);
        connect.failed = Some(why.to_owned());
    });
}

pub fn connect_form(s: &mut State) {
    dialog(s, |_| {});
}

pub fn connect_gh(s: &mut State) {
    dialog(s, |connect| connect.gh = Some(GhState::SignedIn));
}

pub fn connect_checking(s: &mut State) {
    dialog(s, |connect| {
        connect.stage = Stage::Working("Checking SSH…".to_owned());
    });
}

/// The words of each refusal, as the engine's would be said.
fn refusal(s: &mut State, address: &str, why: hibi_workspace::backup::Refusal) {
    failed(s, address, &super::connect::refused(&why, true));
}

pub fn connect_no_key(s: &mut State) {
    use hibi_workspace::backup::Refusal;
    refusal(s, "you/notes", Refusal::NoAccess("github.com".to_owned()));
}

pub fn connect_unknown_host(s: &mut State) {
    use hibi_workspace::backup::Refusal;
    refusal(
        s,
        "git@git.example.com:you/notes",
        Refusal::UnknownHost("git.example.com".to_owned()),
    );
}

pub fn connect_no_permission(s: &mut State) {
    use hibi_workspace::backup::Refusal;
    refusal(
        s,
        "someone/notes",
        Refusal::NoPermission("github.com".to_owned()),
    );
}

pub fn connect_not_found(s: &mut State) {
    refusal(s, "you/ntoes", hibi_workspace::backup::Refusal::NotFound);
}

pub fn connect_offline(s: &mut State) {
    use hibi_workspace::backup::Refusal;
    refusal(s, "you/notes", Refusal::Offline("github.com".to_owned()));
}

pub fn connect_unrelated(s: &mut State) {
    refusal(
        s,
        "you/old-notes",
        hibi_workspace::backup::Refusal::Unrelated,
    );
}

pub fn connect_starter(s: &mut State) {
    use hibi_workspace::backup::Refusal;
    refusal(
        s,
        "you/notes",
        Refusal::HasStarter(vec!["README.md".to_owned(), "LICENSE".to_owned()]),
    );
}

pub fn connect_taken(s: &mut State) {
    dialog(s, |connect| {
        connect.gh = Some(GhState::SignedIn);
        connect.create_failed = Some(super::connect::not_made(
            &hibi_workspace::backup::CreateFailure::Taken,
            "notes",
        ));
    });
}

pub fn connect_password(s: &mut State) {
    dialog(s, |connect| {
        connect.address = TextEdit::new("https://github.com/you/notes.git");
        connect.note = Some(super::connect::LEFT_OUT);
    });
}

pub fn connect_public(s: &mut State) {
    dialog(s, |connect| {
        connect.stage = Stage::Ask(Box::new(Checked::made_up(
            "github.com/you/notes",
            vec![Question::Public],
        )));
    });
}

pub fn connect_replace(s: &mut State) {
    let questions = vec![
        Question::ReplaceOrigin("git@github.com:you/old-notes.git".to_owned()),
        Question::Whole(std::env::temp_dir().join("workflow")),
        Question::MaybePublic,
    ];
    dialog(s, |connect| {
        connect.stage = Stage::Ask(Box::new(Checked::made_up(
            "github.com/you/notes",
            questions,
        )));
    });
}

fn link() -> Link {
    Link {
        origin: Some("git@github.com:you/notes.git".to_owned()),
        to: Some(("github.com/you/notes".to_owned(), Transport::Ssh)),
        other: Some(Transport::Https),
    }
}

pub fn connected_panel(s: &mut State) {
    view(s, |overview| {
        nothing_left(overview);
        overview.link = link();
    });
}

pub fn connect_done(s: &mut State) {
    connected_panel(s);
    let Some(root) = super::root(s) else { return };
    let mut connect = Connect::new(root, "");
    connect.stage = Stage::Done("github.com/you/notes".to_owned());
    s.backups.remote = Some(connect);
}

/// The workspace's settings, scrolled to the end by a taller capture.
fn folder_page(s: &mut State, link: Link, set: impl FnOnce(&mut State, &std::path::Path)) {
    view(s, |overview| {
        if link.to.is_none() {
            overview.upstream = None;
            overview.unpushed = None;
        }
        overview.link = link;
    });
    let Some(root) = super::root(s) else { return };
    s.recent = vec![root.clone()];
    s.ui.open = true;
    s.ui.section = crate::settings::Section::Workspace;
    s.ui.selected_workspace = Some(root.clone());
    set(s, &root);
}

pub fn connected_settings(s: &mut State) {
    folder_page(s, link(), |_, _| {});
}

fn closed(s: &mut State, on: bool, set: impl FnOnce(&mut State, &std::path::Path)) {
    folder_page(s, Link::default(), |s, root| {
        s.ui.prefs
            .edit_workspace(root, |w| w.backups_when_closed = on);
        s.backups.closed.host = Some(Host {
            launchd: None,
            program: Ok("/Applications/Hibi Native.app/Contents/MacOS/hibi-backup".into()),
            log: "/tmp/backup.log".into(),
            env: Default::default(),
        });
        set(s, root);
    });
}

pub fn closed_off(s: &mut State) {
    closed(s, false, |_, _| {});
}

pub fn closed_on(s: &mut State) {
    closed(s, true, |_, _| {});
}

pub fn closed_other(s: &mut State) {
    closed(s, false, |s, root| {
        s.backups.closed.others = vec![Other {
            label: "org.nix-community.home.hibi-backup".to_owned(),
            covers: Covers::Folder(root.to_owned()),
        }];
    });
}

pub fn closed_development(s: &mut State) {
    closed(s, false, |s, _| {
        if let Some(host) = &mut s.backups.closed.host {
            host.program = Err(Unavailable::Development);
        }
    });
}

pub fn closed_turned_off(s: &mut State) {
    closed(s, true, |s, _| {
        s.backups.closed.error = Some(AgentError::TurnedOffByPerson);
    });
}

/// A workspace's card with each group on or off.
fn card(s: &mut State, daily: bool, backups: bool, lower: bool) {
    closed(s, false, |s, root| {
        s.ui.prefs.lowercase_ui = lower;
        s.ui.prefs.edit_workspace(root, |w| {
            w.daily_notes = daily;
            w.daily_log = daily;
            w.backups = backups;
        });
    });
}

pub fn card_both(s: &mut State) {
    card(s, true, true, false);
}

pub fn card_neither(s: &mut State) {
    card(s, false, false, false);
}

pub fn card_daily(s: &mut State) {
    card(s, true, false, false);
}

pub fn card_backups(s: &mut State) {
    card(s, false, true, false);
}

pub fn card_lower(s: &mut State) {
    card(s, true, true, true);
}

/// Makes `root` look like a repository that backs up to GitHub, without asking Git.
pub(crate) fn fake_repository(s: &mut State, root: &std::path::Path) {
    s.backups.frozen = true;
    let overview = Overview {
        git_dir: root.join(".git"),
        blocker: None,
        branch: Some("main".into()),
        upstream: Some("origin/main".into()),
        link: Link {
            to: Some(("sreyassabbani/thoughts".into(), Transport::Ssh)),
            ..link()
        },
        unpushed: Some(0),
        last: None,
        changes: Vec::new(),
        total: 0,
        left_out: 0,
        gone: None,
        status: Some(status(StatusResult::Ok, None)),
        identity: Some(Identity {
            name: SUGGESTED_IDENTITY.0.into(),
            email: SUGGESTED_IDENTITY.1.into(),
        }),
        error: None,
    };
    let known = s.backups.known_mut(root);
    known.status.clone_from(&overview.status);
    known.summary = Some(Summary::Repository(Box::new(overview)));
    s.backups.closed.host = Some(Host {
        launchd: None,
        program: Ok("/Applications/Hibi.app/Contents/MacOS/hibi-backup".into()),
        log: "backup.log".into(),
        env: Default::default(),
    });
}
