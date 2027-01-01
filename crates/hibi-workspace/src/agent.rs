//! The launchd job that keeps backups going while Hibi is closed: one for this user, which runs
//! the app's own `hibi-backup --closed` once a minute. Which folders that backs up is read from
//! the settings at each run, so the job itself only changes when the app moves.
//!
//! Also the other jobs that already run `hibi-backup`, such as one made by Nix, as launchd has
//! them loaded.
//!
//! The program that talks to launchd and the folder of jobs are given, so tests replace both.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::backup::process::{self, Output, Scratch};

/// The job's name. It starts as the app's bundle id does.
pub const LABEL: &str = "is.sreyas.hibi-native.backup";
/// The app, so that Login Items names the job after it.
const BUNDLE: &str = "is.sreyas.hibi-native";
/// The program the job runs, beside the app's own.
pub const PROGRAM: &str = "hibi-backup";
/// How often launchd wakes it, in seconds. It does nothing until a backup is due.
const EVERY: u32 = 60;
const LIMIT: Duration = Duration::from_secs(15);

/// What the job should run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// The app's `hibi-backup`.
    pub program: PathBuf,
    pub log: PathBuf,
    /// Beyond what launchd gives every job.
    pub env: BTreeMap<String, String>,
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Job {
    fn plist(&self) -> String {
        let string = |text: &str| format!("<string>{}</string>", escaped(text));
        let path = |path: &Path| string(&path.to_string_lossy());
        let arguments = [
            path(&self.program),
            string("--closed"),
            string("--notify"),
            string("--log"),
            path(&self.log),
        ]
        .join("\n        ");
        let env = self
            .env
            .iter()
            .map(|(key, value)| format!("<key>{}</key>{}", escaped(key), string(value)))
            .collect::<Vec<_>>()
            .join("\n        ");
        let log = path(&self.log);
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>{label}
    <key>ProgramArguments</key>
    <array>
        {arguments}
    </array>
    <key>AssociatedBundleIdentifiers</key>{bundle}
    <key>StartInterval</key><integer>{EVERY}</integer>
    <key>RunAtLoad</key><true/>
    <key>ProcessType</key><string>Background</string>
    <key>StandardErrorPath</key>{log}
    <key>EnvironmentVariables</key>
    <dict>
        {env}
    </dict>
</dict>
</plist>
"#,
            label = string(LABEL),
            bundle = string(BUNDLE),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentError {
    /// A person turned it off under Login Items, which Hibi leaves as it is.
    TurnedOffByPerson,
    /// launchd wouldn't take or let go of it. Holds what it said.
    Refused(String),
    Io(String),
}

/// launchd, for the person logged in.
#[derive(Clone, Debug)]
pub struct Launchd {
    pub launchctl: PathBuf,
    /// Where this person's jobs are kept: `~/Library/LaunchAgents`.
    pub agents: PathBuf,
}

/// Which folders another job backs up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Covers {
    Everything,
    Folder(PathBuf),
}

/// A loaded job, not Hibi's own, that runs `hibi-backup` on a timer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Other {
    pub label: String,
    pub covers: Covers,
}

impl Other {
    /// Whether it already backs `folder` up: that folder, or one above it in the same
    /// repository.
    pub fn covers(&self, folder: &Path) -> bool {
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        match &self.covers {
            Covers::Everything => true,
            Covers::Folder(theirs) => {
                let (theirs, folder) = (real(theirs), real(folder));
                folder.starts_with(&theirs)
                    && folder
                        .ancestors()
                        .take_while(|dir| *dir != theirs)
                        .all(|dir| !dir.join(".git").exists())
            }
        }
    }
}

impl Launchd {
    /// The real one. `None` without a home folder.
    pub fn system() -> Option<Self> {
        let home = std::env::home_dir()?;
        Some(Self {
            launchctl: "/bin/launchctl".into(),
            agents: home.join("Library/LaunchAgents"),
        })
    }

    pub fn plist(&self) -> PathBuf {
        self.agents.join(format!("{LABEL}.plist"))
    }

    fn domain() -> String {
        // SAFETY: always succeeds and takes nothing.
        format!("gui/{}", unsafe { libc::getuid() })
    }

    fn launchctl(&self, args: &[&str]) -> io::Result<Output> {
        let mut command = Command::new(&self.launchctl);
        command.args(args);
        process::run(command, None, LIMIT, None, &Scratch::new()?)
    }

    fn print(&self, label: &str) -> Option<String> {
        let out = self
            .launchctl(&["print", &format!("{}/{label}", Self::domain())])
            .ok()?;
        out.success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn loaded(&self) -> bool {
        self.print(LABEL).is_some()
    }

    fn turned_off_by_person(&self) -> bool {
        let Ok(out) = self.launchctl(&["print-disabled", &Self::domain()]) else {
            return false;
        };
        let named = format!("\"{LABEL}\"");
        String::from_utf8_lossy(&out.stdout).lines().any(|line| {
            line.trim().strip_prefix(&named).is_some_and(|rest| {
                matches!(
                    rest.trim_start_matches([' ', '=', '>']),
                    "disabled" | "true"
                )
            })
        })
    }

    /// Makes the job there and loaded, as `job` says. Nothing happens if it already is.
    pub fn ensure(&self, job: &Job) -> Result<(), AgentError> {
        let io = |err: io::Error| AgentError::Io(err.to_string());
        let wanted = job.plist();
        let loaded = self.loaded();
        if loaded && fs::read_to_string(self.plist()).is_ok_and(|now| now == wanted) {
            return Ok(());
        }
        if self.turned_off_by_person() {
            return Err(AgentError::TurnedOffByPerson);
        }
        if loaded {
            self.bootout()?;
        }
        if let Some(folder) = job.log.parent() {
            fs::create_dir_all(folder).map_err(io)?;
        }
        fs::create_dir_all(&self.agents).map_err(io)?;
        crate::write_atomic(&self.plist(), &wanted).map_err(io)?;
        let plist = self.plist().to_string_lossy().into_owned();
        let mut said = String::new();
        // launchd may still be letting go of the one before.
        for _ in 0..10 {
            let out = self
                .launchctl(&["bootstrap", &Self::domain(), &plist])
                .map_err(io)?;
            if out.success() {
                return Ok(());
            }
            said = out.said();
            std::thread::sleep(Duration::from_millis(200));
        }
        // A job launchd wouldn't take would otherwise come up at the next login.
        let _ = fs::remove_file(self.plist());
        Err(AgentError::Refused(said))
    }

    fn bootout(&self) -> Result<(), AgentError> {
        let out = self
            .launchctl(&["bootout", &format!("{}/{LABEL}", Self::domain())])
            .map_err(|err| AgentError::Io(err.to_string()))?;
        // It goes on to finish a run that is under way, which is fine.
        if out.success() || !self.loaded() {
            Ok(())
        } else {
            Err(AgentError::Refused(out.said()))
        }
    }

    /// Stops the job and takes its file away.
    pub fn remove(&self) -> Result<(), AgentError> {
        let there = self.plist().exists();
        if !there && !self.loaded() {
            return Ok(());
        }
        if self.loaded() {
            self.bootout()?;
        }
        if there {
            fs::remove_file(self.plist()).map_err(|err| AgentError::Io(err.to_string()))?;
        }
        Ok(())
    }

    /// The other loaded jobs that run `hibi-backup` on a timer.
    pub fn others(&self) -> Vec<Other> {
        let Ok(out) = self.launchctl(&["list"]) else {
            return Vec::new();
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .filter_map(|line| line.split('\t').nth(2))
            .filter(|label| {
                *label != LABEL
                    && !label.starts_with("com.apple.")
                    && !label.starts_with("application.")
            })
            .filter_map(|label| {
                let printed = self.print(label)?;
                let covers = backs_up(&printed)?;
                Some(Other {
                    label: label.to_owned(),
                    covers,
                })
            })
            .collect()
    }
}

/// Words as a shell would split them, near enough to find a program and its folder.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"') | None, '\\') => {
                if let Some(next) = chars.next()
                    && next != '\n'
                {
                    word.push(next);
                    started = true;
                }
            }
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() || c == ';' => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
                if c == ';' || c == '\n' {
                    words.push(";".to_owned());
                }
            }
            (None, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

/// What one `hibi-backup` command in `words` backs up, and whether it says it is for a timer.
fn command(words: &[String], directory: Option<&str>) -> Option<(Covers, bool)> {
    let at = words.iter().position(|word| {
        Path::new(word)
            .file_name()
            .is_some_and(|name| name == PROGRAM)
    })?;
    let mut folder = None;
    let (mut timed, mut everything, mut pulls) = (false, false, false);
    let mut rest = words[at + 1..].iter();
    while let Some(word) = rest.next() {
        match word.as_str() {
            ";" | "&&" | "||" | "|" | "&" => break,
            word if word.starts_with('>') || word.starts_with("2>") || word.starts_with("1>") => {
                break;
            }
            "--due" => timed = true,
            "--closed" => everything = true,
            "--pull" => pulls = true,
            "-m" | "--message" | "--committer" | "--log" => {
                rest.next();
            }
            word if word.starts_with('-') => {}
            word => folder = folder.or_else(|| Some(word.to_owned())),
        }
    }
    if everything {
        // With `--pull` it is for logging in, and keeps nothing backed up on its own.
        return Some((Covers::Everything, timed || !pulls));
    }
    let folder = folder.or_else(|| directory.map(str::to_owned))?;
    let home = std::env::var("HOME").unwrap_or_default();
    let folder = ["~/", "$HOME/", "${HOME}/"]
        .iter()
        .find_map(|at| folder.strip_prefix(at))
        .map_or_else(
            || PathBuf::from(&folder),
            |rest| Path::new(&home).join(rest),
        );
    let folder = match directory {
        Some(directory) => Path::new(directory).join(folder),
        None => folder,
    };
    Some((Covers::Folder(folder), timed))
}

/// A small script a job may run in place of the program itself.
fn script(path: &str) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return None;
    }
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    text.starts_with("#!").then_some(text)
}

/// What the job that `launchctl print` described backs up on a timer, if anything.
fn backs_up(printed: &str) -> Option<Covers> {
    let mut arguments = Vec::new();
    let mut program = None;
    let mut directory = None;
    let (mut repeats, mut inside) = (false, false);
    for line in printed.lines() {
        // The job's own facts are one tab in; its lists are two.
        if inside {
            if line == "\t}" {
                inside = false;
            } else {
                arguments.push(line.strip_prefix("\t\t").unwrap_or(line));
            }
            continue;
        }
        let Some(fact) = line.strip_prefix('\t') else {
            continue;
        };
        if fact == "arguments = {" {
            inside = true;
        } else if let Some(value) = fact.strip_prefix("program = ") {
            program = Some(value);
        } else if let Some(value) = fact.strip_prefix("working directory = ") {
            directory = Some(value);
        } else if fact.starts_with("run interval = ") || fact.contains("com.apple.launchd.calendar")
        {
            repeats = true;
        } else if let Some(value) = fact.strip_prefix("properties = ") {
            repeats |= value.contains("keepalive");
        }
    }
    // Each argument is already one word, except a script given to a shell.
    let mut all: Vec<String> = Vec::new();
    let mut shell = false;
    for argument in &arguments {
        if shell {
            all.extend(words(argument));
        } else {
            all.push((*argument).to_owned());
        }
        shell |= *argument == "-c";
    }
    let found = command(&all, directory).or_else(|| {
        let mut candidates = program.into_iter().chain(arguments.iter().copied());
        candidates.find_map(|path| {
            let text = script(path)?;
            command(&words(&text), directory)
        })
    });
    found
        .filter(|(_, timed)| *timed || repeats)
        .map(|(covers, _)| covers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn printed(arguments: &[&str], facts: &str) -> String {
        let lines: String = arguments.iter().map(|a| format!("\t\t{a}\n")).collect();
        format!(
            "gui/501/x = {{\n\ttype = LaunchAgent\n\tprogram = {}\n\targuments = {{\n{lines}\t}}\n{facts}}}\n",
            arguments[0]
        )
    }

    const TIMER: &str = "\trun interval = 60 seconds\n";

    #[test]
    fn the_jobs_of_other_tools_are_understood() {
        let folder = |path: &str| Some(Covers::Folder(path.into()));
        let nix = "/bin/wait4path /nix/store && exec /nix/store/x/bin/hibi-backup --due --notify \
                   /Users/me/notes";
        assert_eq!(
            backs_up(&printed(&["/bin/sh", "-c", nix], TIMER)),
            folder("/Users/me/notes")
        );
        let quoted = "exec '/opt/a b/hibi-backup' -m 'x y' \"/Users/me/My Notes\" >> log 2>&1";
        assert_eq!(
            backs_up(&printed(&["/bin/sh", "-c", quoted], TIMER)),
            folder("/Users/me/My Notes")
        );
        assert_eq!(
            backs_up(&printed(
                &["/usr/local/bin/hibi-backup", "--due", "/Users/me/My Notes"],
                ""
            )),
            folder("/Users/me/My Notes")
        );
        assert_eq!(
            backs_up(&printed(
                &["/x/hibi-backup"],
                "\tworking directory = /w\n\trun interval = 600 seconds\n"
            )),
            folder("/w")
        );
        // A job that only pulls at login doesn't keep anything backed up.
        let login = "exec /nix/store/x/bin/hibi-backup --pull --notify /Users/me/notes";
        assert_eq!(backs_up(&printed(&["/bin/sh", "-c", login], "")), None);
        let closed = "exec /nix/store/x/bin/hibi-backup --closed --notify";
        assert_eq!(
            backs_up(&printed(&["/bin/sh", "-c", closed], TIMER)),
            Some(Covers::Everything)
        );
        assert_eq!(
            backs_up(&printed(
                &["/bin/sh", "-c", &format!("{closed} --pull")],
                ""
            )),
            None
        );
        assert_eq!(backs_up(&printed(&["/usr/bin/true"], TIMER)), None);
        // A wrapper script is read.
        let dir = TempDir::new();
        dir.write(
            "run",
            "#!/bin/sh\n# the notes\nexec hibi-backup --due \\\n    /Users/me/notes\n",
        );
        let run = dir.path().join("run");
        assert_eq!(
            backs_up(&printed(&[run.to_str().unwrap()], TIMER)),
            folder("/Users/me/notes")
        );
    }

    #[test]
    fn a_folder_is_covered_by_one_above_it_in_the_same_repository() {
        let dir = TempDir::new();
        dir.write("notes/.git/HEAD", "x");
        dir.write("notes/daily/a.md", "a");
        dir.write("notes/nested/.git/HEAD", "x");
        let other = Other {
            label: "x".into(),
            covers: Covers::Folder(dir.path().join("notes")),
        };
        assert!(other.covers(&dir.path().join("notes")));
        assert!(other.covers(&dir.path().join("notes/daily")));
        assert!(!other.covers(&dir.path().join("notes/nested")));
        assert!(!other.covers(dir.path()));
    }

    #[test]
    fn the_job_says_what_to_run_and_whose_it_is() {
        let job = Job {
            program: "/Applications/A & B.app/Contents/MacOS/hibi-backup".into(),
            log: "/Users/me/Library/Logs/Hibi/backup.log".into(),
            env: BTreeMap::from([("GNUPGHOME".into(), "/g".into())]),
        };
        let plist = job.plist();
        for part in [
            "<string>is.sreyas.hibi-native.backup</string>",
            "A &amp; B.app/Contents/MacOS/hibi-backup",
            "<key>AssociatedBundleIdentifiers</key><string>is.sreyas.hibi-native</string>",
            "<string>--closed</string>",
            "<key>GNUPGHOME</key><string>/g</string>",
        ] {
            assert!(plist.contains(part), "{part} in {plist}");
        }
    }
}
