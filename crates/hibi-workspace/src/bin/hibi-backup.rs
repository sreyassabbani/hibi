//! `hibi-backup`: the app's own backup, woken by launchd, cron or a person instead of by the app.
//! `docs/backups-plan.md` describes how they share a repository.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use hibi_workspace::backup::{
    Blocker, Cancel, End, Engine, Failure, HIBI_BACKUP, Identity, LeftOut, OpenNotes, PushProblem,
    Report, Request, StatusResult, Trigger, now, turned_off,
};
use hibi_workspace::daily::Zoned;
use hibi_workspace::settings::{Committer, Config, Settings, preferences_path};

const HELP: &str = "\
hibi-backup: back a folder up with Git, as Hibi does

Usage: hibi-backup [OPTIONS] [FOLDER]

Commits what changed in FOLDER (the current folder if none is given) and pushes it. It shares
Hibi's lock and schedule, so the two never run at once. It backs up what is on disk: it can't
see what is typed in an open Hibi and not yet saved. Where the folder keeps a daily log, the
change lists of finished days that have none are written first.

It reads ~/.config/hibi/config.json and Hibi's settings on this Mac, and writes neither. From
them come how often a backup is due, whether the folder keeps a daily log and who commits, and
with --due, a folder whose backups are off is left alone.

Options:
      --due              Do nothing, silently, unless a backup is due (for a timer)
      --closed           Every folder whose settings say to keep backing it up while Hibi
                         is closed, each as --due would (what Hibi's own launchd job runs).
                         With --pull, each now, whether or not it is due (for a login job)
      --log <FILE>       Add what a timer's run says to FILE, kept under a megabyte
  -m, --message <TEXT>   The commit's message
      --pull             Bring in the remote's commits first (for a login job)
      --allow-deletions  Back up although much of the folder is gone (not with --due)
      --committer <WHO>  Commit as WHO, written \"Name <email>\"
      --notify           Show a macOS notification when a new problem turns up
  -h, --help             Show this help
  -V, --version          Show the version

Exit codes:
  0    backed up, nothing to back up, or not due
  1    the backup failed, or the change lists couldn't be written
  2    the command line is wrong
  3    committed, but the remote couldn't be pushed to or pulled from
  4    changed both here and on the remote, so nothing was merged
  5    held: much of the folder is gone
  6    the folder can't be backed up as it is: not a repository, no Git, a merge under way
  7    another backup is running
  128+N  stopped by signal N (130 for Ctrl-C, 143 for SIGTERM) before it was done
";

#[derive(Default, Debug, PartialEq)]
struct Args {
    folder: Option<PathBuf>,
    due: bool,
    message: Option<String>,
    pull: bool,
    allow_deletions: bool,
    notify: bool,
    committer: Option<Committer>,
    closed: bool,
    log: Option<PathBuf>,
}

enum Parsed {
    Run(Args),
    Help,
    Version,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Parsed, String> {
    let mut out = Args::default();
    let mut args = args.into_iter();
    let mut options = true;
    let text = |value: OsString| {
        value
            .into_string()
            .map_err(|_| "The message isn’t valid text.".to_owned())
    };
    let who = |value: &str| {
        Committer::parse(value).ok_or_else(|| "--committer needs \"Name <email>\".".to_owned())
    };
    while let Some(arg) = args.next() {
        let option = arg.to_str().filter(|arg| options && arg.starts_with('-'));
        match option {
            Some("--") => options = false,
            Some("-h" | "--help") => return Ok(Parsed::Help),
            Some("-V" | "--version") => return Ok(Parsed::Version),
            Some("--due") => out.due = true,
            Some("--closed") => out.closed = true,
            Some("--log") => {
                out.log = Some(args.next().ok_or("--log needs a file.")?.into());
            }
            Some("--pull") => out.pull = true,
            Some("--allow-deletions") => out.allow_deletions = true,
            Some("--notify") => out.notify = true,
            Some("-m" | "--message") => {
                let value = args.next().ok_or("--message needs its text.")?;
                out.message = Some(text(value)?);
            }
            Some("--committer") => {
                let value = args.next().unwrap_or_default();
                out.committer = Some(who(value.to_str().unwrap_or_default())?);
            }
            Some(other) => {
                if let Some(value) = other.strip_prefix("--message=") {
                    out.message = Some(value.to_owned());
                } else if let Some(value) = other.strip_prefix("--committer=") {
                    out.committer = Some(who(value)?);
                } else {
                    return Err(format!("Unknown option {other}."));
                }
            }
            None if out.folder.is_none() => out.folder = Some(arg.into()),
            None => return Err("Only one folder can be given.".to_owned()),
        }
    }
    if out.closed && out.folder.is_some() {
        return Err("--closed takes no folder.".to_owned());
    }
    // A timer's run waits until one is due. One that pulls is a person logging in.
    out.due |= out.closed && !out.pull;
    // Agreeing to deletions is for a person who has seen them.
    if out.due && out.allow_deletions {
        return Err("--allow-deletions can’t be used with --due.".to_owned());
    }
    Ok(Parsed::Run(out))
}

static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn stop(signal: libc::c_int) {
    SIGNAL.store(signal, Ordering::SeqCst);
}

/// Ctrl-C and a job being stopped act as quitting Hibi does: a commit under way finishes, the
/// network is left alone and the lock is released.
fn on_signals(cancel: Cancel) {
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler only stores to an atomic.
        unsafe { libc::signal(signal, stop as *const () as libc::sighandler_t) };
    }
    std::thread::spawn(move || {
        while SIGNAL.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        cancel.cancel();
    });
}

/// A closed pipe is not worth dying over.
fn say(mut to: impl Write, text: &str) {
    let _ = writeln!(to, "{text}");
}

fn main() -> ExitCode {
    let args = match parse(std::env::args_os().skip(1)) {
        Ok(Parsed::Run(args)) => args,
        Ok(Parsed::Help) => {
            say(io::stdout(), HELP.trim_end());
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Version) => {
            say(
                io::stdout(),
                concat!("hibi-backup ", env!("CARGO_PKG_VERSION")),
            );
            return ExitCode::SUCCESS;
        }
        Err(why) => {
            say(
                io::stderr(),
                &format!("hibi-backup: {why} See hibi-backup --help."),
            );
            return ExitCode::from(2);
        }
    };
    if !args.closed {
        let folder = args.folder.clone().unwrap_or_else(|| ".".into());
        return ExitCode::from(back_up(&args, &folder, &settings(), None));
    }
    let cancel = Cancel::default();
    on_signals(cancel.clone());
    let mut worst = 0;
    let settings = settings();
    for key in settings.workspace_keys() {
        let folder = PathBuf::from(&key);
        let prefs = settings.workspace_prefs(&folder);
        // Turned off, or gone: nothing here runs for it.
        if !prefs.backups || !prefs.backups_when_closed || !folder.is_dir() {
            continue;
        }
        if cancel.is_cancelled() {
            break;
        }
        worst = worst.max(back_up(&args, &folder, &settings, Some(cancel.clone())));
    }
    ExitCode::from(worst)
}

fn settings() -> Settings {
    let preferences = preferences_path();
    let config = Config::load_kept(Config::default_path().as_deref(), preferences.as_deref());
    Settings::peek(preferences, config)
}

/// Adds `text` to a timer's log, which starts over in a second file when it has grown large.
fn keep(log: &std::path::Path, text: &str) -> io::Result<()> {
    const MOST: u64 = 512 * 1024;
    if let Some(folder) = log.parent() {
        std::fs::create_dir_all(folder)?;
    }
    if std::fs::metadata(log).is_ok_and(|file| file.len() > MOST) {
        let mut old = log.as_os_str().to_owned();
        old.push(".1");
        std::fs::rename(log, old)?;
    }
    let mut file = std::fs::File::options()
        .create(true)
        .append(true)
        .open(log)?;
    writeln!(file, "{text}")
}

/// Backs one folder up and says how it went. `cancel` is shared by several.
fn back_up(
    args: &Args,
    folder: &std::path::Path,
    settings: &Settings,
    cancel: Option<Cancel>,
) -> u8 {
    let folder = folder.to_path_buf();
    let mut settings = settings.clone();
    // What the folder's own file can't say is reported by the run or not needed.
    let _ = settings.read_workspace(&folder);
    let mut engine = Engine::new(&folder)
        .by(HIBI_BACKUP)
        .configured(&settings, &folder);
    if let Some(Committer { name, email }) = args.committer.clone() {
        engine = engine.committer(Identity { name, email });
    }
    // Woken every minute, so this is all that usually happens.
    if args.due && (turned_off(&settings, &folder) || !engine.may_be_due(now())) {
        return 0;
    }
    if let Some(why) = &settings.config().broken {
        say(
            io::stderr(),
            &format!("hibi-backup: The config file can’t be read. {why}"),
        );
    }

    let cancel = cancel.unwrap_or_else(|| {
        let cancel = Cancel::default();
        on_signals(cancel.clone());
        cancel
    });
    let started = Zoned::now();
    let request = Request {
        trigger: if args.due {
            Trigger::Scheduled
        } else {
            Trigger::Manual
        },
        message: args.message.clone(),
        allow_gone: if args.allow_deletions { usize::MAX } else { 0 },
        pull: args.pull,
        lists: Some(started.clone()),
        cancel,
        ..Request::default()
    };
    let report = engine.run(OpenNotes::unseen(), &request);
    // Either way nobody is watching, so what it says goes in the log.
    let job = args.due || args.closed;
    if job && matches!(report.end, End::NotDue | End::Busy) {
        return 0;
    }

    let code = exit_code(&report);
    let mut lines = progress(&report);
    let last = ending(&report.end);
    if job {
        // One block for the log, written at once.
        lines.insert(
            0,
            format!(
                "--- {} {}",
                started.strftime("%Y-%m-%d %H:%M:%S"),
                folder.display()
            ),
        );
        lines.push(last);
        let block = lines.join("\n");
        let kept = args.log.as_deref().map(|log| keep(log, &block));
        if !matches!(kept, Some(Ok(()))) {
            say(io::stdout(), &block);
        }
    } else {
        for line in &lines {
            say(io::stdout(), line);
        }
        if code == 0 {
            say(io::stdout(), &last);
        } else {
            say(io::stderr(), &last);
        }
    }
    if args.notify && is_new_problem(&report) && engine.git_dir().is_some() {
        let name = folder.canonicalize().unwrap_or(folder);
        let name = name.file_name().unwrap_or_default().to_string_lossy();
        notify(&format!("Hibi backup: {name}"), &ending(&report.end));
    }
    code
}

/// What happened on the way.
fn progress(report: &Report) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(problem) = &report.pull_failed {
        lines.push(format!("Couldn’t pull: {}", why(problem)));
    }
    if report.merged {
        lines.push("Pulled changes from the remote.".to_owned());
    }
    for path in &report.listed {
        lines.push(format!("Wrote change lists into {path}."));
    }
    if let Some(error) = &report.lists_error {
        lines.push(format!("Couldn’t write the change lists: {error}"));
    }
    for (path, reason) in &report.left_out {
        let reason = match reason {
            LeftOut::TooLarge => "too large",
            LeftOut::Secret => "looks like a password or key",
            LeftOut::Repository => "a repository of its own",
            LeftOut::Unreadable => "can’t be read",
            LeftOut::NameClash => "another name differs only in case",
        };
        lines.push(format!("Left out {path}: {reason}."));
    }
    if let Some(commit) = &report.committed {
        lines.push(format!("Committed {}.", &commit[..commit.len().min(7)]));
    }
    lines
}

fn why(problem: &PushProblem) -> String {
    match problem {
        PushProblem::Offline => "the remote couldn’t be reached.".to_owned(),
        PushProblem::SignIn => "the remote needs you to sign in.".to_owned(),
        PushProblem::Missing => "the remote repository is gone.".to_owned(),
        PushProblem::Rejected(said) => format!("the remote rejected it. {said}"),
        PushProblem::TimedOut => "the remote took too long.".to_owned(),
        PushProblem::LocalChanges(files) => {
            format!("merging would overwrite {}.", files.join(", "))
        }
        PushProblem::Cancelled => "stopped before pushing.".to_owned(),
        PushProblem::Other(said) => said.clone(),
    }
}

/// The last line: how it went.
fn ending(end: &End) -> String {
    match end {
        End::Pushed => "Pushed.".to_owned(),
        End::Saved => "Saved on this Mac only: the branch has no upstream.".to_owned(),
        End::Nothing | End::NotDue => "Nothing to back up.".to_owned(),
        End::NotPushed(problem) => format!("Not pushed: {}", why(problem)),
        End::Conflict(files) => format!(
            "Changed here and on the remote, so nothing was merged: {}. Merge with Git, then back up.",
            files.join(", ")
        ),
        End::Held(count) => format!(
            "{count} files are gone, so nothing was backed up. If that is meant, run \
             hibi-backup --allow-deletions in the folder."
        ),
        End::Blocked(blocker) => match blocker {
            Blocker::GitMissing => "Git isn’t installed.".to_owned(),
            Blocker::NotARepository => "Not a Git repository.".to_owned(),
            Blocker::Merging => "A merge is under way. Finish it with Git.".to_owned(),
            Blocker::Rebasing => "A rebase is under way. Finish it with Git.".to_owned(),
            Blocker::CherryPicking => "A cherry-pick is under way. Finish it with Git.".to_owned(),
            Blocker::Reverting => "A revert is under way. Finish it with Git.".to_owned(),
            Blocker::Bisecting => "A bisect is under way. Finish it with Git.".to_owned(),
            Blocker::DetachedHead => "No branch is checked out.".to_owned(),
            Blocker::IndexLocked(path) => format!(
                "Git is locked. If no Git is running, delete {}.",
                path.display()
            ),
            Blocker::Conflicted => "Files have conflicts. Resolve them with Git.".to_owned(),
            Blocker::NoIdentity => "The repository has no name and email of its own. Set them \
                                    with git config user.name and git config user.email."
                .to_owned(),
        },
        End::Failed(failure) => match failure {
            Failure::Commit(said) => format!("The commit failed: {said}"),
            Failure::Signing(said) => format!("The commit couldn’t be signed: {said}"),
            Failure::TimedOut => "Git took too long.".to_owned(),
            Failure::Other(said) => format!("The backup failed: {said}"),
        },
        End::Busy => "Another backup is running.".to_owned(),
        End::Cancelled => "Stopped before anything was committed.".to_owned(),
    }
}

fn exit_code(report: &Report) -> u8 {
    let signal = SIGNAL.load(Ordering::SeqCst) as u8;
    match &report.end {
        End::Cancelled | End::NotPushed(PushProblem::Cancelled) => 128 + signal,
        End::Failed(_) => 1,
        End::NotPushed(_) => 3,
        End::Conflict(_) => 4,
        End::Held(_) => 5,
        End::Blocked(_) => 6,
        End::Busy => 7,
        End::Pushed | End::Saved | End::Nothing | End::NotDue => {
            if report.lists_error.is_some() {
                1
            } else if report.pull_failed.is_some() {
                3
            } else {
                0
            }
        }
    }
}

/// Whether the run ended in a problem that the status file didn't already hold, so that one that
/// stays is told once.
fn is_new_problem(report: &Report) -> bool {
    if matches!(
        report.end,
        End::Busy | End::NotDue | End::Cancelled | End::NotPushed(PushProblem::Cancelled)
    ) {
        return false;
    }
    let (result, reason, _) = report.outcome();
    if matches!(result, StatusResult::Ok | StatusResult::Nothing) {
        return false;
    }
    report.previous.as_ref().is_none_or(|previous| {
        previous.result != Some(result) || previous.reason.as_deref() != reason
    })
}

fn notify(title: &str, message: &str) {
    const SCRIPT: [&str; 3] = [
        "on run argv",
        "display notification (item 1 of argv) with title (item 2 of argv)",
        "end run",
    ];
    let start = |program: &str| {
        let mut command = Command::new(program);
        for line in SCRIPT {
            command.args(["-e", line]);
        }
        command
            .args([message, title])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    let Ok(mut child) = start("osascript").or_else(|_| start("/usr/bin/osascript")) else {
        return;
    };
    let started = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if started.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(args: &[&str]) -> Result<Args, String> {
        match parse(args.iter().map(OsString::from))? {
            Parsed::Run(args) => Ok(args),
            _ => Err("help".to_owned()),
        }
    }

    #[test]
    fn the_command_line_is_read() {
        assert_eq!(args(&[]).unwrap(), Args::default());
        let all = args(&["--due", "--pull", "--notify", "-m", "-x", "notes"]).unwrap();
        assert!(all.due && all.pull && all.notify);
        assert_eq!(all.message.as_deref(), Some("-x"));
        assert_eq!(all.folder, Some("notes".into()));
        assert_eq!(
            args(&["--message=a=b"]).unwrap().message.as_deref(),
            Some("a=b")
        );
        let closed = args(&["--closed", "--log", "a.log"]).unwrap();
        assert!(closed.closed && closed.due);
        assert!(args(&["--closed", "notes"]).is_err());
        let login = args(&["--closed", "--pull"]).unwrap();
        assert!(login.closed && login.pull && !login.due);
        assert_eq!(args(&["--", "--due"]).unwrap().folder, Some("--due".into()));
        for wrong in [
            &["--what"][..],
            &["-m"],
            &["a", "b"],
            &["--due", "--allow-deletions"],
        ] {
            assert!(args(wrong).is_err(), "{wrong:?}");
        }
    }
}
