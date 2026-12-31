//! Captures of backups for `--snap`. What they show is made up, so nothing is read or run.

use std::sync::mpsc::channel;

use hibi_workspace::backup::{
    Cancel, Change, ChangeKind, Gone, HIBI, Identity, LastBackup, LeftOut, Overview, Status,
    StatusResult, Summary, now,
};
use rune::TextEdit;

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

pub fn settings_command_scene(s: &mut State) {
    settings_scene(s);
    let Some(root) = super::root(s) else { return };
    s.ui.prefs.edit_workspace(&root, |w| {
        w.backup_by_command = true;
        w.backup_command = Some("weft sync".into());
    });
    s.backups.fields.folder = Some(root);
    s.backups.fields.command = TextEdit::new("weft sync");
}
