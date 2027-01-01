//! Backups while Hibi is closed: the switch, and keeping the launchd job in step with it. The
//! job and finding others are `hibi_workspace::agent`; which folders want it is in the settings,
//! which `hibi-backup --closed` reads for itself.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use hibi_theme::Colors;
use hibi_workspace::agent::{AgentError, Covers, Job, Launchd, Other, PROGRAM};
use rune::{El, Tx};
use rune_kit::{Kit, Switch};

use crate::session::State;
use crate::settings::nest::child_with_detail;
use crate::settings::{change, code_detail, detail_text};
use crate::{color, ui};

/// Why this copy of Hibi can't be what the job runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// Not inside an app.
    Development,
    /// macOS is running a downloaded app from a temporary place.
    Translocated,
    /// The app has no `hibi-backup` in it.
    Missing,
    /// Hibi was started with settings of their own, which a job would not read.
    OtherData,
}

impl Unavailable {
    fn words(self) -> &'static str {
        match self {
            Self::Development => "Needs the installed app. This is a development build.",
            Self::Translocated => "Move Hibi to the Applications folder first.",
            Self::Missing => "This copy has no backup program. Install Hibi again.",
            Self::OtherData => "Not with a separate data folder.",
        }
    }
}

/// What this copy of Hibi can do about the job.
#[derive(Clone, Debug)]
pub struct Host {
    /// `None` leaves launchd and its jobs alone.
    pub launchd: Option<Launchd>,
    /// The `hibi-backup` the job should run.
    pub program: Result<PathBuf, Unavailable>,
    pub log: PathBuf,
    /// Variables the job needs to read the same settings and Git configuration as the app.
    pub env: BTreeMap<String, String>,
}

/// The `hibi-backup` beside an app's own program.
fn bundled(exe: &Path) -> Result<PathBuf, Unavailable> {
    let folder = exe.parent().filter(|dir| {
        dir.ends_with("Contents/MacOS")
            && dir
                .ancestors()
                .nth(2)
                .is_some_and(|app| app.extension().is_some_and(|kind| kind == "app"))
    });
    let folder = folder.ok_or(Unavailable::Development)?;
    if exe
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Err(Unavailable::Translocated);
    }
    let program = folder.join(PROGRAM);
    program
        .is_file()
        .then_some(program)
        .ok_or(Unavailable::Missing)
}

impl Host {
    /// This app as it runs for the person.
    pub fn of_this_app() -> Option<Self> {
        let home = std::env::home_dir()?;
        let set = |name: &str| std::env::var_os(name).is_some();
        let apart = set("HIBI_NATIVE_DATA_DIR") || set("HIBI_PREFS");
        let exe = std::env::current_exe().and_then(|exe| exe.canonicalize());
        let program = match exe {
            _ if apart => Err(Unavailable::OtherData),
            Ok(exe) => bundled(&exe),
            Err(_) => Err(Unavailable::Development),
        };
        let env = ["GNUPGHOME", "XDG_CONFIG_HOME", "HIBI_CONFIG"]
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?)))
            .collect();
        Some(Self {
            launchd: Launchd::system().filter(|_| !apart),
            program,
            log: home.join("Library/Logs/Hibi/backup.log"),
            env,
        })
    }
}

struct Done {
    others: Vec<Other>,
    result: Result<(), AgentError>,
}

#[derive(Default)]
pub struct Closed {
    pub host: Option<Host>,
    /// The other jobs that run `hibi-backup`, as last seen.
    pub others: Vec<Other>,
    pub error: Option<AgentError>,
    job: Option<Receiver<Done>>,
    /// The folders that wanted the job when it was last set up.
    applied: Option<Vec<PathBuf>>,
    /// The folder whose page was last looked for other jobs.
    seen: Option<PathBuf>,
}

impl Closed {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// The folders whose settings ask to be backed up while Hibi is closed.
fn wanted(s: &State) -> Vec<PathBuf> {
    s.ui.prefs
        .workspace_keys()
        .into_iter()
        .map(PathBuf::from)
        .filter(|folder| {
            s.ui.prefs
                .canonical_workspace_prefs(folder)
                .is_some_and(|prefs| prefs.backups && prefs.backups_when_closed)
        })
        .collect()
}

/// Keeps the job there while a folder wants it and no other job does the work.
pub(super) fn poll(s: &mut State) -> bool {
    let mut changed = false;
    if let Some(job) = &s.backups.closed.job {
        match job.try_recv() {
            Ok(done) => {
                s.backups.closed.job = None;
                s.backups.closed.others = done.others;
                s.backups.closed.error = done.result.err();
                changed = true;
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => s.backups.closed.job = None,
        }
    }
    let Some(host) = &s.backups.closed.host else {
        return changed;
    };
    let Some(launchd) = host.launchd.clone() else {
        return changed;
    };
    let page = (s.ui.open && s.ui.section == crate::settings::Section::Workspace)
        .then(|| s.ui.selected_workspace.clone())
        .flatten()
        .filter(|folder| super::enabled_for(s, folder));
    let wanted = wanted(s);
    let closed = &mut s.backups.closed;
    let looked = page.is_none() || page == closed.seen;
    closed.seen.clone_from(&page);
    if looked && closed.applied.as_ref() == Some(&wanted) {
        return changed;
    }
    closed.applied = Some(wanted.clone());
    let host = host_of(closed);
    // A config file that can't be read says nothing, so nothing is taken away on its account.
    let doubtful = s.ui.prefs.config().broken.is_some();
    // Looking at every loaded job is for when it matters.
    let ask = !wanted.is_empty() || page.is_some();
    let job = s.backups.spawn(move || {
        let others = if ask { launchd.others() } else { Vec::new() };
        let needed = wanted
            .iter()
            .any(|folder| !others.iter().any(|other| other.covers(folder)));
        let result = match host {
            Some(host) if needed => match host.program {
                Ok(program) => launchd.ensure(&Job {
                    program,
                    log: host.log,
                    env: host.env,
                }),
                // Another copy of Hibi may have set it up, which this one leaves alone.
                Err(_) => Ok(()),
            },
            _ if doubtful && !needed => Ok(()),
            _ => launchd.remove(),
        };
        Done { others, result }
    });
    s.backups.closed.job = Some(job);
    changed
}

fn host_of(closed: &Closed) -> Option<Host> {
    closed.host.clone()
}

/// The row under Backups on a folder's page.
pub(super) fn row(s: &State, path: &Path, theme: &Colors, k: &Kit) -> El {
    let low = s.ui.prefs.lowercase_ui;
    let closed = &s.backups.closed;
    let on = s.ui.prefs.workspace_prefs(path).backups_when_closed;
    let covering = || closed.others.iter().filter(|other| other.covers(path));
    // A job with its folder written into it backs up whatever the switch says. One that reads
    // the settings, such as the Home Manager module's, does what the switch says.
    let other = covering().find(|other| matches!(other.covers, Covers::Folder(_)));
    let reads = covering().find(|other| other.covers == Covers::Everything);
    let unavailable = match &closed.host {
        _ if reads.is_some() => None,
        Some(host) => host.program.as_ref().err().copied(),
        None => Some(Unavailable::Development),
    };
    let trouble = |words: String| detail_text(theme, words).color(color(theme.status_danger));
    let detail = if let Some(other) = other {
        Some(code_detail(
            theme,
            &ui::case(low, "Already done by the launchd job "),
            &other.label,
            ".",
        ))
    } else if let Some(reads) = reads {
        on.then(|| {
            code_detail(
                theme,
                &ui::case(low, "Done by the launchd job "),
                &reads.label,
                ".",
            )
        })
    } else if let Some(why) = unavailable {
        Some(detail_text(theme, ui::case(low, why.words())))
    } else {
        closed
            .error
            .as_ref()
            .filter(|_| on)
            .map(|error| match error {
                AgentError::TurnedOffByPerson => trouble(ui::case(
                    low,
                    "Turned off in System Settings, under Login Items.",
                )),
                AgentError::Refused(said) | AgentError::Io(said) => trouble(format!(
                    "{} {said}",
                    ui::case(low, "macOS didn’t set it up.")
                )),
            })
    };
    let target = path.to_path_buf();
    let label = "Keep backing up when Hibi is closed";
    let switch = Switch::new(on)
        .label(ui::case(low, label))
        .hide_label()
        // It can't be turned on where it wouldn't add a job, and can always be turned off.
        .disabled(!on && (other.is_some() || unavailable.is_some()))
        .on_toggle_tx(move |s: &mut State, _: &mut Tx| {
            change(s, |prefs| {
                prefs.edit_workspace(&target, |w| w.backups_when_closed = !on);
            });
        })
        .build(k)
        .key("ws-backup-closed");
    child_with_detail(
        theme,
        "ws-setting-backup-closed",
        &ui::case(low, label),
        detail,
        crate::settings::workspace_mark(s, k, path, "backupsWhenClosed", switch),
    )
}

/// A folder taken off the list is no longer backed up behind the person's back.
pub fn forgotten(s: &mut State, path: &Path) {
    if s.ui.prefs.workspace_prefs(path).backups_when_closed {
        change(s, |prefs| {
            prefs.edit_workspace(path, |w| w.backups_when_closed = false);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_inside_an_app_will_do() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Hibi Native.app/Contents/MacOS");
        std::fs::create_dir_all(&app).unwrap();
        let exe = app.join("hibi-native");
        assert_eq!(bundled(&exe), Err(Unavailable::Missing));
        std::fs::write(app.join(PROGRAM), "").unwrap();
        assert_eq!(bundled(&exe), Ok(app.join(PROGRAM)));
        assert_eq!(
            bundled(Path::new("/x/target/release/hibi-native")),
            Err(Unavailable::Development)
        );
        assert_eq!(
            bundled(Path::new(
                "/private/var/folders/x/AppTranslocation/1/d/Hibi Native.app/Contents/MacOS/hibi-native"
            )),
            Err(Unavailable::Translocated)
        );
    }
}
