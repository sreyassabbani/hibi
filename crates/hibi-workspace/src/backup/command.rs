//! A backup job the person already has, run for "Back up now".

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::process::{self, Scratch};
use super::repo::{Repo, quiet_env};
use super::{
    Backup, End, Engine, Failure, OpenNotes, PushProblem, Report, Request, Status, StatusResult,
    Trigger, now,
};

/// Long enough for a job that waits for a lock and then the network.
const LIMIT: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandError {
    Empty,
    UnterminatedQuote,
    TrailingBackslash,
    /// A path such as `./sync`, which would run whatever the folder holds.
    RelativePath,
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "Type a command.",
            Self::UnterminatedQuote => "A quote isn’t closed.",
            Self::TrailingBackslash => "The command ends in a backslash.",
            Self::RelativePath => "Use a program’s name, its full path or ~/.",
        })
    }
}

impl std::error::Error for CommandError {}

/// Splits what a person typed into a program and its arguments, as a shell would for quotes,
/// backslashes and a leading `~/`. Nothing else is special: no variables, pipes or globs.
pub fn parse_command(text: &str) -> Result<Vec<String>, CommandError> {
    let home = std::env::home_dir().unwrap_or_default();
    let home = home.to_string_lossy();
    let mut words = Vec::new();
    let mut word = None::<String>;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            words.extend(word.take());
            continue;
        }
        let starting = word.is_none();
        let word = word.get_or_insert_default();
        match c {
            '\'' => loop {
                match chars.next() {
                    Some('\'') => break,
                    Some(c) => word.push(c),
                    None => return Err(CommandError::UnterminatedQuote),
                }
            },
            '"' => loop {
                match chars.next() {
                    Some('"') => break,
                    Some('\\') if matches!(chars.peek(), Some('"' | '\\')) => {
                        word.extend(chars.next());
                    }
                    Some(c) => word.push(c),
                    None => return Err(CommandError::UnterminatedQuote),
                }
            },
            '\\' => word.push(chars.next().ok_or(CommandError::TrailingBackslash)?),
            '~' if starting && chars.peek().is_none_or(|&c| c == '/' || c.is_whitespace()) => {
                word.push_str(&home);
            }
            c => word.push(c),
        }
    }
    words.extend(word);
    let program = words.first().filter(|word| !word.is_empty());
    let program = program.ok_or(CommandError::Empty)?;
    if program.contains('/') && !Path::new(program).is_absolute() {
        return Err(CommandError::RelativePath);
    }
    Ok(words)
}

/// Runs a command in the workspace folder, without a shell. It takes the lock and writes the
/// status itself, following the contract.
#[derive(Clone, Debug)]
pub struct CommandBackup {
    /// Where it runs, and the variables it gets.
    engine: Engine,
    args: Vec<String>,
    pub(super) limit: Duration,
}

impl CommandBackup {
    /// `args` is what [`parse_command`] made. `engine` names the folder.
    pub fn new(engine: Engine, args: Vec<String>) -> Self {
        Self {
            engine,
            args,
            limit: LIMIT,
        }
    }

    /// The program to run, looked for where the app can find it. Never in the workspace.
    fn program(&self) -> Option<PathBuf> {
        let name = self.args.first()?;
        if name.contains('/') {
            let path = Path::new(name);
            (path.is_absolute() && path.is_file()).then(|| path.to_owned())
        } else {
            crate::tools::find(name, None, None, None).map(|tool| tool.path)
        }
    }
}

impl Backup for CommandBackup {
    /// Cancelling doesn't stop a command once started, since stopping it part way could leave
    /// its work half done. It leads its own process group, so it outlives Hibi.
    fn run(&self, _notes: OpenNotes, request: &Request) -> Report {
        if request.trigger == Trigger::Scheduled {
            return Report::new(End::NotDue);
        }
        if request.cancel.is_cancelled() {
            return Report::new(End::Cancelled);
        }
        let Some(program) = self.program() else {
            let name = self.args.first().cloned().unwrap_or_default();
            return Report::new(End::Failed(Failure::ProgramNotFound(name)));
        };
        let other = |err: std::io::Error| Report::new(End::Failed(Failure::Other(err.to_string())));
        let scratch = match Scratch::new() {
            Ok(scratch) => scratch,
            Err(err) => return other(err),
        };
        let repo = Repo::open(&self.engine).ok();
        let head = repo.as_ref().and_then(|repo| repo.resolve("HEAD"));
        let mut command = std::process::Command::new(program);
        command
            .args(&self.args[1..])
            .current_dir(self.engine.folder());
        quiet_env(&mut command);
        // The job's own editor and prompts are its business.
        command
            .env_remove("GIT_EDITOR")
            .env_remove("HIBI_BACKUP_MESSAGE")
            .env_remove("HIBI_BACKUP_DELETIONS");
        if request.allow_gone > 0 {
            command.env("HIBI_BACKUP_DELETIONS", request.allow_gone.to_string());
        }
        if let Some(message) = request
            .message
            .as_deref()
            .filter(|message| !message.trim().is_empty())
        {
            command.env("HIBI_BACKUP_MESSAGE", message.replace('\0', ""));
        }
        command.envs(self.engine.env.iter().map(|(k, v)| (k, v)));
        let started = now();
        let out = match process::run(command, None, self.limit, None, &scratch) {
            Ok(out) => out,
            Err(err) => return other(err),
        };
        let status = repo
            .as_ref()
            .and_then(|repo| Status::read(&repo.git_dir))
            .filter(|status| status.finished >= started);
        let end = if out.timed_out() {
            End::Failed(Failure::TimedOut)
        } else {
            ended(out.success(), status, out.said())
        };
        let mut report = Report::new(end);
        report.committed = repo
            .and_then(|repo| repo.resolve("HEAD"))
            .filter(|new| Some(new) != head.as_ref());
        report
    }
}

/// What a command's exit and the status it wrote amount to.
fn ended(success: bool, status: Option<Status>, said: String) -> End {
    let Some(status) = status else {
        return if success {
            End::CommandDone
        } else {
            End::Failed(Failure::Command(said))
        };
    };
    match status.result {
        Some(StatusResult::NotPushed) => End::NotPushed(match status.reason.as_deref() {
            Some("offline") => PushProblem::Offline,
            Some("sign-in") => PushProblem::SignIn,
            Some("missing") => PushProblem::Missing,
            Some("rejected") => PushProblem::Rejected(status.message),
            Some("timed-out") => PushProblem::TimedOut,
            _ => PushProblem::Other(status.message),
        }),
        Some(StatusResult::Conflict) => End::Conflict(Vec::new()),
        Some(StatusResult::Failed) => End::Failed(Failure::Command(status.message)),
        _ if !success => End::Failed(Failure::Command(said)),
        Some(StatusResult::Ok) => End::Pushed,
        Some(StatusResult::Nothing) => End::Nothing,
        None => End::CommandDone,
    }
}
