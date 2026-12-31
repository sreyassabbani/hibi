//! What the panel says: one line for each thing to know, and times a person reads.

use hibi_workspace::backup::{
    Blocker, End, Failure, HIBI, Overview, PushProblem, Status, StatusResult, now,
};

use crate::history_timeline::{month, system_zone, time_of_day};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Muted,
    Warn,
    Danger,
}

/// One thing to say, in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub key: &'static str,
    pub level: Level,
    pub text: String,
    /// What to do about it, or why.
    pub detail: String,
}

impl Line {
    fn new(
        key: &'static str,
        level: Level,
        text: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            key,
            level,
            text: text.into(),
            detail: detail.into(),
        }
    }

    pub(super) fn muted(key: &'static str, text: impl Into<String>) -> Self {
        Self::new(key, Level::Muted, text, "")
    }

    pub(super) fn warn(
        key: &'static str,
        text: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self::new(key, Level::Warn, text, detail)
    }

    pub(super) fn danger(
        key: &'static str,
        text: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self::new(key, Level::Danger, text, detail)
    }
}

fn why(problem: &str) -> &'static str {
    match problem {
        "offline" => "The remote couldn’t be reached.",
        "sign-in" => "The remote needs you to sign in.",
        "missing" => "The remote repository is gone.",
        "rejected" => "The remote rejected the push.",
        "timed-out" => "The remote took too long.",
        "local-changes" => "Merging would overwrite local changes.",
        "cancelled" => "Hibi quit before pushing.",
        _ => "The push failed.",
    }
}

fn counted_backups(count: Option<u64>) -> String {
    match count {
        Some(1) => "1 backup not pushed".to_owned(),
        Some(count) if count > 1 => format!("{count} backups not pushed"),
        _ => "Not pushed".to_owned(),
    }
}

fn conflict() -> Line {
    Line::danger(
        "backup-conflict",
        "Changed here and on the remote.",
        "Nothing was merged. Merge with Git, then back up.",
    )
}

/// Why a run ended badly, when the status file doesn't say it.
pub(super) fn problem(end: &End, said: bool) -> Option<Line> {
    if *end == End::Busy {
        return Some(Line::muted("backup-busy", "Another backup is running."));
    }
    if said {
        return None;
    }
    let failed = |detail: &str| Some(Line::danger("backup-problem", "The backup failed.", detail));
    match end {
        End::Failed(Failure::ProgramNotFound(name)) => failed(&format!("{name} wasn’t found.")),
        End::Failed(Failure::Command(said) | Failure::Other(said)) => failed(said),
        End::Failed(Failure::Commit(said) | Failure::Signing(said)) => failed(said),
        End::Failed(Failure::TimedOut) => failed("It took too long."),
        End::NotPushed(problem) => {
            let reason = match problem {
                PushProblem::Offline => "offline",
                PushProblem::SignIn => "sign-in",
                PushProblem::Missing => "missing",
                PushProblem::Rejected(_) => "rejected",
                PushProblem::TimedOut => "timed-out",
                PushProblem::LocalChanges(_) => "local-changes",
                PushProblem::Cancelled => "cancelled",
                PushProblem::Other(_) => "other",
            };
            Some(Line::warn("backup-unpushed", "Not pushed", why(reason)))
        }
        End::Conflict(_) => Some(conflict()),
        _ => None,
    }
}

/// What stops the repository from being backed up, and what to do about it.
pub(super) fn blocked(blocker: &Blocker, by_command: bool) -> Option<Line> {
    let under_way = |what: &str| {
        Some(Line::danger(
            "backup-blocked",
            format!("A {what} is under way."),
            "Finish it with Git, then back up.",
        ))
    };
    match blocker {
        Blocker::Merging => under_way("merge"),
        Blocker::Rebasing => under_way("rebase"),
        Blocker::CherryPicking => under_way("cherry-pick"),
        Blocker::Reverting => under_way("revert"),
        Blocker::Bisecting => under_way("bisect"),
        Blocker::DetachedHead => Some(Line::danger(
            "backup-blocked",
            "No branch is checked out.",
            "Check one out with Git, then back up.",
        )),
        Blocker::IndexLocked(_) => Some(Line::danger(
            "backup-blocked",
            "Git is locked.",
            "If no Git is running, delete index.lock.",
        )),
        Blocker::Conflicted => Some(Line::danger(
            "backup-blocked",
            "Files have conflicts.",
            "Resolve them with Git, then back up.",
        )),
        // A command brings its own name.
        Blocker::NoIdentity if !by_command => Some(Line::warn(
            "backup-identity",
            "Backups need a name and email.",
            "",
        )),
        // The panel says these in place of everything else.
        Blocker::NoIdentity | Blocker::GitMissing | Blocker::NotARepository => None,
    }
}

/// What the last run left wrong, unless it has been put right since.
pub(super) fn left_wrong(status: &Status, overview: Option<&Overview>) -> Option<Line> {
    let unpushed = overview.and_then(|overview| overview.unpushed);
    let reason = status.reason.as_deref().unwrap_or_default();
    match status.result? {
        StatusResult::Ok | StatusResult::Nothing => None,
        _ if unpushed == Some(0) && status.result != Some(StatusResult::Failed) => None,
        StatusResult::NotPushed => {
            let line = Line::warn("backup-unpushed", counted_backups(unpushed), why(reason));
            // Quitting is no trouble: the next run pushes.
            Some(Line {
                level: if reason == "cancelled" {
                    Level::Muted
                } else {
                    line.level
                },
                ..line
            })
        }
        StatusResult::Conflict => Some(conflict()),
        StatusResult::Failed => {
            // What stops a run now is asked of Git, and deletions of the last look.
            let live = [
                "held",
                "cancelled",
                "merge",
                "rebase",
                "cherry-pick",
                "revert",
                "bisect",
                "detached",
                "index-locked",
                "conflicted",
                "identity",
                "no-git",
                "no-repository",
            ];
            let since = overview
                .and_then(|overview| overview.last.as_ref())
                .is_some_and(|last| last.time > status.finished);
            if live.contains(&reason) || since {
                return None;
            }
            let detail = match reason {
                "signing" => "The commit couldn’t be signed.",
                "timed-out" => "Git took too long.",
                _ => status.message.as_str(),
            };
            Some(Line::danger(
                "backup-failed",
                "The last backup failed.",
                detail,
            ))
        }
    }
}

/// Unpushed commits that no run has complained about.
pub(super) fn waiting(overview: &Overview) -> Option<Line> {
    let count = overview.unpushed.filter(|&count| count > 0)?;
    Some(Line::muted("backup-unpushed", counted_backups(Some(count))))
}

/// How long until the next run, such as `in 12 min`.
pub(super) fn until(status: Option<&Status>, by_command: bool, interval: u64) -> Option<String> {
    let status = status.filter(|status| !by_command || status.by != HIBI);
    let Some(status) = status else {
        // Never run: Hibi does at its next look. A command is on nobody's schedule.
        return (!by_command).then(|| "soon".to_owned());
    };
    let interval = if status.by == HIBI && !by_command {
        interval
    } else {
        status.interval
    };
    let now = now();
    let Some(next) = status.next else {
        return (!by_command).then(|| "soon".to_owned());
    };
    let left = next.saturating_sub(now);
    let minutes = left.div_ceil(60);
    Some(if left < 60 || left > interval.saturating_mul(2) {
        "soon".to_owned()
    } else if minutes < 100 {
        format!("in {minutes} min")
    } else if minutes < 48 * 60 {
        format!("in {} h", minutes / 60)
    } else {
        format!("in {} days", minutes / 60 / 24)
    })
}

/// A time on the local clock: `8:44 PM` today, and `Dec 18` before that.
pub(super) fn when(time: u64) -> String {
    let at = system_zone(time.saturating_mul(1000));
    let today = system_zone(now().saturating_mul(1000));
    if (at.year, at.month, at.day) == (today.year, today.month, today.day) {
        time_of_day(at)
    } else if at.year == today.year {
        format!("{} {}", month(at.month), at.day)
    } else {
        format!("{} {}, {}", month(at.month), at.day, at.year)
    }
}

/// `1,234`.
pub(super) fn number(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
