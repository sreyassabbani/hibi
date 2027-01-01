//! Giving a repository somewhere to push: finding a way in that works without asking anyone for
//! anything, seeing what is already there, and writing what Git keeps about it. Nothing here
//! pushes, forces, merges two histories or replaces an `origin` that wasn't agreed to.
//!
//! [`Engine::check`] only looks. It may fetch what the remote has, to compare, which changes no
//! branch. [`Engine::connect`] then writes the remote and the branch's upstream, and the next
//! run of the backup pushes.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use super::address::{Address, BadAddress, Form, Transport, parse, redacted};
use super::engine::{IndexLock, blocker};
use super::lock::Lock;
use super::merge;
use super::repo::{OpenError, Repo};
use super::{Blocker, Cancel, Engine};

/// How long each look at a server may take.
const PROBE: Duration = Duration::from_secs(30);
/// Fetching what is there, which can be a lot.
const FETCH: Duration = Duration::from_secs(120);
/// The branch a push is tried on without making it.
const TRIAL: &str = "refs/heads/hibi-can-push";
/// Files a forge makes a new repository with.
const STARTER: [&str; 5] = [
    "readme",
    "license",
    "licence",
    ".gitignore",
    ".gitattributes",
];
/// Servers that are certainly reachable over the web, so that not reaching one says nothing.
const FORGES: [&str; 4] = ["github.com", "gitlab.com", "codeberg.org", "bitbucket.org"];

/// What is being done, for one line of progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Trying(Transport, String),
    /// Seeing whether anyone can read it.
    Public,
    /// Comparing what is there with what is here.
    Comparing,
    Connecting,
}

/// Why a repository couldn't be connected. Nothing was changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Address(BadAddress),
    GitMissing,
    NotARepository,
    /// The repository has to be settled first.
    Blocked(Blocker),
    /// Neither a key nor a sign-in was accepted.
    NoAccess(String),
    /// SSH doesn't know this server, and Hibi never trusts one by itself.
    UnknownHost(String),
    /// The server's key is not the one SSH remembers.
    HostChanged(String),
    /// Signed in, and not allowed to push.
    NoPermission(String),
    /// There is no repository there, or none this Mac may see.
    NotFound,
    Offline(String),
    TimedOut(String),
    /// Its commits and these have nothing in common.
    Unrelated,
    /// It starts with a README or a licence of its own, which these commits don't have.
    HasStarter(Vec<String>),
    /// It holds other notes or code, and this folder has no history to compare.
    HasContent,
    /// These files here would be overwritten by taking up what is there.
    InTheWay(Vec<String>),
    /// What was looked at has changed since.
    Changed,
    /// A backup is running.
    Busy,
    Cancelled,
    Other(String),
}

/// Whether the repository can be read by someone who isn't signed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Private,
    /// It couldn't be told.
    Unknown,
}

/// What a person has to agree to before connecting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    Public,
    MaybePublic,
    /// `origin` points elsewhere. Holds its address.
    ReplaceOrigin(String),
    /// The folder is part of a larger repository, all of which goes there. Holds its folder.
    Whole(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Remote {
    /// Make `origin`.
    Add,
    /// This remote already names the repository. Its address is kept.
    Keep(String),
    /// Point `origin` somewhere else.
    Replace,
}

impl Checked {
    /// One made up, so the app can capture what asks a person to agree. Connecting with it
    /// would find the repository had changed.
    #[doc(hidden)]
    pub fn made_up(name: &str, questions: Vec<Question>) -> Self {
        Self {
            url: format!("https://{name}.git"),
            transport: Transport::Https,
            name: name.to_owned(),
            visibility: Visibility::Unknown,
            questions,
            branch: "main".to_owned(),
            target: "main".to_owned(),
            tip: None,
            adopt: false,
            remote: Remote::Add,
            origin: None,
        }
    }
}

/// A repository that was looked at and can be connected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// What Git will keep.
    pub url: String,
    pub transport: Transport,
    pub name: String,
    pub visibility: Visibility,
    pub questions: Vec<Question>,
    branch: String,
    /// The branch there to push to.
    target: String,
    /// Its commit, when it has one.
    tip: Option<String>,
    /// Take its commits up here first, as this folder has none of its own.
    adopt: bool,
    remote: Remote,
    /// The address `origin` had when this was looked at.
    origin: Option<String>,
}

/// The connection a branch has, as far as a person cares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    /// The address of `origin`, without anything secret.
    pub origin: Option<String>,
    /// Where the branch pushes: for a person, and how.
    pub to: Option<(String, Transport)>,
    /// The other way of reaching it, if there is one.
    pub other: Option<Transport>,
}

struct Look {
    repo: Repo,
    /// The branch checked out, with or without a commit.
    branch: String,
    head: Option<String>,
}

/// What `ls-remote` found.
#[derive(Default)]
struct Theirs {
    /// The branch its `HEAD` names.
    default: Option<String>,
    branches: Vec<(String, String)>,
}

fn theirs(listed: &str) -> Theirs {
    let mut found = Theirs::default();
    for line in listed.lines() {
        let Some((value, name)) = line.split_once('\t') else {
            continue;
        };
        if let Some(target) = value.strip_prefix("ref: refs/heads/") {
            if name == "HEAD" {
                found.default = Some(target.to_owned());
            }
        } else if let Some(branch) = name.strip_prefix("refs/heads/") {
            found.branches.push((branch.to_owned(), value.to_owned()));
        }
    }
    found
}

/// Why a server turned Git away, from what Git and SSH said.
fn refusal(said: &str, host: &str) -> Refusal {
    let lower = said.to_lowercase();
    let any = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    let host = host.to_owned();
    if any(&["remote host identification has changed"]) {
        Refusal::HostChanged(host)
    } else if any(&["host key verification failed"]) {
        Refusal::UnknownHost(host)
    } else if any(&[
        "could not resolve",
        "connection refused",
        "connection timed out",
        "operation timed out",
        "network is unreachable",
        "no route to host",
        "failed to connect",
        "couldn't connect",
        "connection closed",
        "connection reset",
    ]) {
        Refusal::Offline(host)
    } else if any(&[
        "permission denied (",
        "authentication failed",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "returned error: 401",
        "passphrase",
    ]) {
        Refusal::NoAccess(host)
    } else if any(&[
        "returned error: 403",
        "write access to repository not granted",
        "marked as read only",
        "read-only",
        "read only",
        "access denied",
        "not allowed to push",
        "protected",
    ]) || (lower.contains("permission to ") && lower.contains(" denied"))
    {
        Refusal::NoPermission(host)
    } else if any(&[
        "repository not found",
        "does not appear to be a git repository",
        "' not found",
        "returned error: 404",
    ]) {
        Refusal::NotFound
    } else {
        let said = redacted(said);
        let line = said
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("Git couldn’t reach it.");
        Refusal::Other(line.chars().take(200).collect())
    }
}

/// Which of two failures says more.
fn telling(refusal: &Refusal) -> u8 {
    match refusal {
        Refusal::Cancelled => 9,
        Refusal::HostChanged(_) => 8,
        Refusal::NoPermission(_) => 7,
        Refusal::NotFound => 6,
        Refusal::UnknownHost(_) => 5,
        Refusal::NoAccess(_) => 4,
        Refusal::Other(_) => 3,
        Refusal::TimedOut(_) => 2,
        Refusal::Offline(_) => 1,
        _ => 0,
    }
}

/// Which transport an address Git keeps uses.
pub fn transport(url: &str) -> Option<Transport> {
    let address = parse(url).ok()?;
    let scheme = url.split_once("://").map(|(scheme, _)| scheme);
    match scheme {
        Some("https") => Some(Transport::Https),
        Some("http") => Some(Transport::Http),
        Some("file") => Some(Transport::Folder),
        Some(_) => Some(Transport::Ssh),
        None => address.forms.first().map(|form| form.transport),
    }
}

/// The other way of reaching what `url` names.
fn other_form(url: &str) -> Option<Form> {
    let now = transport(url)?;
    let want = match now {
        Transport::Ssh => Transport::Https,
        Transport::Https => Transport::Ssh,
        Transport::Http | Transport::Folder => return None,
    };
    let forms = parse(url).ok()?.forms;
    forms.into_iter().find(|form| form.transport == want)
}

impl Engine {
    fn look(&self) -> Result<Look, Refusal> {
        let repo = Repo::open(self).map_err(|err| match err {
            OpenError::GitMissing => Refusal::GitMissing,
            OpenError::NotARepository => Refusal::NotARepository,
            OpenError::Unusable(why) => Refusal::Other(redacted(&why)),
        })?;
        match blocker(&repo, IndexLock::Old(Duration::from_secs(5))) {
            // Who commits is the run's concern, not the remote's.
            None | Some(Blocker::NoIdentity) => {}
            Some(blocker) => return Err(Refusal::Blocked(blocker)),
        }
        let branch = repo
            .git()
            .args(["symbolic-ref", "-q", "--short", "HEAD"])
            .text()
            .map_err(|_| Refusal::Blocked(Blocker::DetachedHead))?;
        let head = repo.resolve("HEAD");
        Ok(Look { repo, branch, head })
    }

    /// The remotes and their addresses, as they are written.
    fn remotes(repo: &Repo) -> Vec<(String, String)> {
        let listed = repo
            .git()
            .args(["config", "-z", "--get-regexp", "^remote\\..*\\.url$"])
            .ok()
            .unwrap_or_default();
        super::repo::fields(&listed)
            .filter_map(|record| {
                let (key, url) = record.split_once('\n')?;
                let name = key.strip_prefix("remote.")?.strip_suffix(".url")?;
                Some((name.to_owned(), url.to_owned()))
            })
            .collect()
    }

    /// Where `name` pushes, when it has addresses of its own for that.
    fn push_urls(repo: &Repo, name: &str) -> Vec<String> {
        let listed = repo
            .git()
            .args([
                "config",
                "-z",
                "--get-all",
                &format!("remote.{name}.pushurl"),
            ])
            .ok()
            .unwrap_or_default();
        super::repo::fields(&listed).collect()
    }

    fn server<'a>(
        &self,
        repo: &'a Repo,
        cancel: &'a Cancel,
        limit: Duration,
    ) -> super::repo::Call<'a> {
        merge::remote(repo, self, cancel)
            .limit(limit.min(self.limits.network.max(Duration::from_secs(1))))
    }

    /// Whether `url` can be read and pushed to, and what it holds. Nothing there is changed.
    fn probe(
        &self,
        look: &Look,
        url: &str,
        host: &str,
        cancel: &Cancel,
    ) -> Result<Theirs, Refusal> {
        let failed = |out: super::process::Output| {
            if out.cancelled {
                Refusal::Cancelled
            } else if out.timed_out() {
                Refusal::TimedOut(host.to_owned())
            } else {
                refusal(&out.said(), host)
            }
        };
        let io = |err: std::io::Error| Refusal::Other(err.to_string());
        let out = self
            .server(&look.repo, cancel, PROBE)
            .args(["ls-remote", "--symref", "--", url])
            .run()
            .map_err(io)?;
        if !out.success() {
            return Err(failed(out));
        }
        let found = theirs(&String::from_utf8_lossy(&out.stdout));
        // A push needs a commit to offer. Without one of its own, an empty one is made, which
        // nothing refers to.
        let offered = match &look.head {
            Some(head) => head.clone(),
            None => empty_commit(&look.repo).map_err(io)?,
        };
        let out = self
            .server(&look.repo, cancel, PROBE)
            .args([
                "push",
                "--dry-run",
                "--no-verify",
                "--porcelain",
                "--no-recurse-submodules",
                "--",
                url,
            ])
            .arg(format!("{offered}:{TRIAL}"))
            .run()
            .map_err(io)?;
        if !out.success() {
            return Err(failed(out));
        }
        Ok(found)
    }

    /// Whether what `url` leads to can be read with no key, no password and no settings of this
    /// person's.
    fn visibility(&self, look: &Look, address: &Address, url: &str, cancel: &Cancel) -> Visibility {
        let Some(web) = self.web_side(look, address, url) else {
            return Visibility::Private;
        };
        let scratch = look.repo.scratch.file("anonymous");
        if fs::create_dir_all(&scratch).is_err() {
            return Visibility::Unknown;
        }
        let mut call = self
            .server(&look.repo, cancel, PROBE)
            // A clean slate: no helper, no header, no `~/.netrc`.
            .env("HOME", &scratch)
            .env("XDG_CONFIG_HOME", &scratch)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-C"])
            .arg(&scratch)
            .args(["-c", "credential.helper="]);
        // A proxy is how some reach anything at all, and signs nobody in to the server.
        if let Some(proxy) = look.repo.config("http.proxy") {
            call = call.args(["-c", &format!("http.proxy={proxy}")]);
        }
        let Ok(out) = call.args(["ls-remote", "--", &web]).run() else {
            return Visibility::Unknown;
        };
        if out.success() {
            return Visibility::Public;
        }
        let host = address.host.as_deref().unwrap_or_default();
        match refusal(&out.said(), host) {
            _ if out.timed_out() || out.cancelled => Visibility::Unknown,
            Refusal::Offline(_) if FORGES.contains(&host) => Visibility::Unknown,
            _ => Visibility::Private,
        }
    }

    /// Where what `url` leads to could be read by anyone. Git may rewrite it, and an SSH alias
    /// is looked up, as `github-work` or `github.com-work` may well be GitHub.
    fn web_side(&self, look: &Look, address: &Address, url: &str) -> Option<String> {
        let rewritten = look
            .repo
            .git()
            .args(["ls-remote", "--get-url", "--", url])
            .text()
            .ok();
        let reached = rewritten.and_then(|url| Some((transport(&url)?, parse(&url).ok()?)));
        if let Some((Transport::Ssh, reached)) = &reached
            && let Some(alias) = reached.host.as_deref()
        {
            let real = self.real_host(look, alias);
            let real = real.as_deref().unwrap_or(alias);
            // GitHub's SSH on the web's port.
            let real = real.strip_prefix("ssh.").unwrap_or(real);
            if FORGES.contains(&real) {
                return Some(format!("https://{real}/{}.git", reached.path));
            }
        }
        address.web.clone()
    }

    /// What `~/.ssh/config` makes of a host's name. `ssh -G` only reads it.
    fn real_host(&self, look: &Look, alias: &str) -> Option<String> {
        let ssh = merge::ssh(&look.repo)?;
        let mut command = std::process::Command::new("/bin/sh");
        super::repo::quiet_env(&mut command);
        command.envs(self.env.iter().map(|(k, v)| (k, v))).args([
            "-c",
            &format!("{ssh} -G \"$1\""),
            "sh",
            alias,
        ]);
        let out = super::process::run(command, None, PROBE, None, &look.repo.scratch).ok()?;
        let said = String::from_utf8_lossy(&out.stdout);
        let host = said
            .lines()
            .find_map(|line| line.strip_prefix("hostname "))?;
        Some(host.trim().to_ascii_lowercase())
    }

    /// Looks at the repository a person named, without changing anything there or here.
    pub fn check(
        &self,
        address: &Address,
        cancel: &Cancel,
        progress: &dyn Fn(Step),
    ) -> Result<Checked, Refusal> {
        let look = self.look()?;
        let remotes = Self::remotes(&look.repo);
        let origin = remotes
            .iter()
            .find(|(name, _)| name == "origin")
            .map(|(_, url)| url.clone());
        // One that pushes somewhere else than it fetches from isn't a way to this repository.
        let astray = |name: &str| {
            Self::push_urls(&look.repo, name)
                .into_iter()
                .find(|url| !address.is(url))
        };
        let known = remotes
            .iter()
            .find(|(name, url)| address.is(url) && astray(name).is_none())
            .cloned();

        // A folder of this repository is no remote of it.
        if address.host.is_none() {
            let target = PathBuf::from(&address.path);
            let target = target.canonicalize().unwrap_or(target);
            if target.starts_with(&look.repo.top) || target == look.repo.common_dir {
                return Err(Refusal::Address(BadAddress::NotARepository));
            }
        }

        // An address already written here is tried first, and kept if it works.
        let mut forms = address.forms.clone();
        if let Some((_, url)) = &known
            && let Some(transport) = transport(url)
        {
            forms.retain(|form| form.url != *url);
            forms.insert(
                0,
                Form {
                    url: url.clone(),
                    transport,
                },
            );
        }
        let host = address.host.clone().unwrap_or_default();
        let mut worst: Option<Refusal> = None;
        let mut found = None;
        for form in forms {
            if cancel.is_cancelled() {
                return Err(Refusal::Cancelled);
            }
            progress(Step::Trying(form.transport, host.clone()));
            match self.probe(&look, &form.url, &host, cancel) {
                Ok(theirs) => {
                    found = Some((form, theirs));
                    break;
                }
                Err(Refusal::Cancelled) => return Err(Refusal::Cancelled),
                Err(why) => {
                    let worse = worst
                        .as_ref()
                        .is_none_or(|worst| telling(&why) > telling(worst));
                    if worse {
                        worst = Some(why);
                    }
                }
            }
        }
        let Some((form, theirs)) = found else {
            return Err(worst.unwrap_or(Refusal::NotFound));
        };

        let visibility = if address.host.is_some() {
            progress(Step::Public);
            self.visibility(&look, address, &form.url, cancel)
        } else {
            Visibility::Private
        };
        if cancel.is_cancelled() {
            return Err(Refusal::Cancelled);
        }

        progress(Step::Comparing);
        let (target, tip, adopt) = self.compare(&look, &form.url, &theirs, &host, cancel)?;

        let remote = match known {
            Some((name, url)) if url == form.url => Remote::Keep(name),
            _ if origin.is_some() => Remote::Replace,
            _ => Remote::Add,
        };
        let mut questions = Vec::new();
        match visibility {
            Visibility::Public => questions.push(Question::Public),
            Visibility::Unknown => questions.push(Question::MaybePublic),
            Visibility::Private => {}
        }
        if remote == Remote::Replace
            && let Some(origin) = &origin
        {
            // Naming the same repository, it is only its push address that differs.
            let pushes = astray("origin").filter(|_| address.is(origin));
            questions.push(Question::ReplaceOrigin(redacted(
                pushes.as_ref().unwrap_or(origin),
            )));
        }
        if !look.repo.prefix.is_empty() {
            questions.push(Question::Whole(look.repo.top.clone()));
        }
        Ok(Checked {
            url: form.url,
            transport: form.transport,
            name: address.name.clone(),
            visibility,
            questions,
            branch: look.branch,
            target,
            tip,
            adopt,
            remote,
            origin,
        })
    }

    /// The branch there to push to, its commit, and whether to take it up here first. Refuses
    /// whatever would need a forced push or a merge of two unrelated histories.
    fn compare(
        &self,
        look: &Look,
        url: &str,
        theirs: &Theirs,
        host: &str,
        cancel: &Cancel,
    ) -> Result<(String, Option<String>, bool), Refusal> {
        // The branch of this one's name, or the one the repository shows.
        let named = |name: &str| theirs.branches.iter().find(|(branch, _)| branch == name);
        let found = named(&look.branch)
            .or_else(|| theirs.default.as_deref().and_then(named))
            .or_else(|| theirs.branches.first());
        let Some((target, tip)) = found.cloned() else {
            return Ok((look.branch.clone(), None, false));
        };
        let repo = &look.repo;
        if repo.resolve(&tip).is_none() {
            let out = self
                .server(repo, cancel, FETCH)
                .args(["fetch", "--quiet", "--no-tags", "--no-recurse-submodules"])
                .args(["--", url])
                .arg(format!("refs/heads/{target}"))
                .run()
                .map_err(|err| Refusal::Other(err.to_string()))?;
            if out.cancelled {
                return Err(Refusal::Cancelled);
            }
            if out.timed_out() {
                return Err(Refusal::TimedOut(host.to_owned()));
            }
            if !out.success() {
                return Err(refusal(&out.said(), host));
            }
            // It may have moved between the two looks.
            if repo.resolve(&tip).is_none() {
                return Err(Refusal::Changed);
            }
        }
        if let Some(head) = &look.head {
            let shared = repo
                .git()
                .args(["merge-base", head, &tip])
                .run()
                .is_ok_and(|out| out.success());
            if shared {
                return Ok((target, Some(tip), false));
            }
            return Err(match starter(repo, &tip) {
                Some(files) => Refusal::HasStarter(files),
                None => Refusal::Unrelated,
            });
        }
        // Nothing is committed here. What a forge starts a repository with can be taken up, and
        // so can a whole repository by a folder with nothing in it: that is a clone.
        let files = starter(repo, &tip);
        let bare = repo.prefix.is_empty() && is_empty(&repo.top);
        if !repo.prefix.is_empty() || (files.is_none() && !bare) {
            return Err(Refusal::HasContent);
        }
        let in_the_way: Vec<String> = files
            .unwrap_or_default()
            .into_iter()
            .filter(|file| repo.top.join(file).symlink_metadata().is_ok())
            .collect();
        if !in_the_way.is_empty() {
            return Err(Refusal::InTheWay(in_the_way));
        }
        Ok((target, Some(tip), true))
    }

    /// Writes the remote and the branch's upstream, as [`Self::check`] found them. A person
    /// has agreed to its questions. Nothing is pushed.
    pub fn connect(
        &self,
        checked: &Checked,
        cancel: &Cancel,
        progress: &dyn Fn(Step),
    ) -> Result<(), Refusal> {
        progress(Step::Connecting);
        let look = self.look()?;
        let repo = &look.repo;
        let other = |err: std::io::Error| Refusal::Other(redacted(&err.to_string()));
        let _lock = Lock::acquire(&repo.git_dir)
            .map_err(other)?
            .ok_or(Refusal::Busy)?;
        let origin = Self::remotes(repo)
            .into_iter()
            .find(|(name, _)| name == "origin")
            .map(|(_, url)| url);
        if origin != checked.origin || look.branch != checked.branch {
            return Err(Refusal::Changed);
        }
        if cancel.is_cancelled() {
            return Err(Refusal::Cancelled);
        }
        if checked.adopt
            && let Some(tip) = &checked.tip
        {
            if look.head.is_some() {
                return Err(Refusal::Changed);
            }
            let here = format!("refs/heads/{}", checked.branch);
            let there = format!("refs/heads/{}", checked.target);
            let git = |args: &[&str]| repo.git().args(args).ok().map(drop);
            git(&["symbolic-ref", "HEAD", &there]).map_err(other)?;
            // Refuses before writing if anything here is in the way.
            if let Err(err) = git(&[
                "merge",
                "--quiet",
                "--ff-only",
                "--no-overwrite-ignore",
                tip,
            ]) {
                let _ = git(&["symbolic-ref", "HEAD", &here]);
                return Err(other(err));
            }
        }
        let name = match &checked.remote {
            Remote::Keep(name) => name.clone(),
            Remote::Add => {
                repo.git()
                    .args(["remote", "add", "--", "origin", &checked.url])
                    .ok()
                    .map_err(other)?;
                "origin".to_owned()
            }
            Remote::Replace => {
                repo.git()
                    .args(["config", "--replace-all", "remote.origin.url", &checked.url])
                    .ok()
                    .map_err(other)?;
                // Or pushes would still go where it pointed before.
                let _ = repo
                    .git()
                    .args(["config", "--unset-all", "remote.origin.pushurl"])
                    .run();
                "origin".to_owned()
            }
        };
        let branch = if checked.adopt {
            &checked.target
        } else {
            &checked.branch
        };
        for (key, value) in [
            ("remote", name.clone()),
            ("merge", format!("refs/heads/{}", checked.target)),
        ] {
            repo.git()
                .args(["config", "--replace-all"])
                .arg(format!("branch.{branch}.{key}"))
                .arg(value)
                .ok()
                .map_err(other)?;
        }
        // So that what is pushed and what isn't can be told. A repository with nothing in it
        // has nothing to tell, and a failure leaves it to the first backup.
        if checked.tip.is_some() {
            let _ = self
                .server(repo, cancel, FETCH)
                .args(["fetch", "--quiet", "--no-tags", "--no-recurse-submodules"])
                .args(["--", &name])
                .run();
        }
        Ok(())
    }

    /// Where the branch pushes and how.
    pub fn link(&self) -> Link {
        Repo::open(self).map_or_else(|_| Link::default(), |repo| link(&repo))
    }

    /// Reaches the same repository the other way, once that way has been seen to work.
    pub fn switch_transport(
        &self,
        cancel: &Cancel,
        progress: &dyn Fn(Step),
    ) -> Result<Transport, Refusal> {
        let look = self.look()?;
        let repo = &look.repo;
        let (name, url) = pushes_to(repo).ok_or(Refusal::Changed)?;
        let form = other_form(&url).ok_or(Refusal::Changed)?;
        let address = parse(&url).map_err(Refusal::Address)?;
        let host = address.host.unwrap_or_default();
        progress(Step::Trying(form.transport, host.clone()));
        self.probe(&look, &form.url, &host, cancel)?;
        let _lock = Lock::acquire(&repo.git_dir)
            .map_err(|err| Refusal::Other(err.to_string()))?
            .ok_or(Refusal::Busy)?;
        if pushes_to(repo).map(|(_, now)| now) != Some(url) {
            return Err(Refusal::Changed);
        }
        repo.git()
            .args(["config", "--replace-all"])
            .arg(format!("remote.{name}.url"))
            .arg(&form.url)
            .ok()
            .map_err(|err| Refusal::Other(err.to_string()))?;
        Ok(form.transport)
    }
}

/// The remote the branch pushes to and its address.
fn pushes_to(repo: &Repo) -> Option<(String, String)> {
    let to = merge::upstream(repo)?;
    let url = repo.config(&format!("remote.{}.url", to.remote))?;
    Some((to.remote, url))
}

pub(super) fn link(repo: &Repo) -> Link {
    let origin = repo.config("remote.origin.url").map(|url| redacted(&url));
    let to = pushes_to(repo).and_then(|(name, url)| {
        // What is said is where commits go.
        let url = repo
            .config(&format!("remote.{name}.pushurl"))
            .unwrap_or(url);
        let how = transport(&url)?;
        let name = parse(&url).map_or_else(|_| redacted(&url), |address| address.name);
        Some((name, how, url))
    });
    let other = to.as_ref().and_then(|(_, _, url)| {
        let name = merge::upstream(repo)?.remote;
        // A push address of its own is someone's arrangement.
        repo.config(&format!("remote.{name}.pushurl"))
            .is_none()
            .then(|| other_form(url))
            .flatten()
            .map(|form| form.transport)
    });
    Link {
        origin,
        to: to.map(|(name, how, _)| (name, how)),
        other,
    }
}

/// A commit of nothing that nothing refers to, to offer in a trial push.
fn empty_commit(repo: &Repo) -> std::io::Result<String> {
    let tree = repo.git().args(["mktree"]).input(Vec::new()).text()?;
    repo.git()
        .args(["commit-tree", "-m", "check", &tree])
        .env("GIT_AUTHOR_NAME", "Hibi")
        .env("GIT_AUTHOR_EMAIL", "hibi@local.invalid")
        .env("GIT_COMMITTER_NAME", "Hibi")
        .env("GIT_COMMITTER_EMAIL", "hibi@local.invalid")
        .text()
}

/// The files of `tip`, when it is only what a forge starts a repository with.
fn starter(repo: &Repo, tip: &str) -> Option<Vec<String>> {
    let count = repo
        .git()
        .args(["rev-list", "--count", "--max-count=2", tip, "--"])
        .text()
        .ok()?;
    if count != "1" {
        return None;
    }
    let listed = repo
        .git()
        .args(["ls-tree", "-r", "-z", "--name-only", "--full-tree", tip])
        .ok()
        .ok()?;
    let files: Vec<String> = super::repo::fields(&listed).collect();
    let starts = |file: &String| {
        let lower = file.to_lowercase();
        !file.contains('/')
            && STARTER.iter().any(|name| {
                lower == *name
                    || lower
                        .strip_prefix(name)
                        .is_some_and(|rest| rest.starts_with('.'))
            })
    };
    (!files.is_empty() && files.iter().all(starts)).then_some(files)
}

/// Whether a folder holds nothing but what Git, Hibi and Finder keep there.
fn is_empty(folder: &std::path::Path) -> bool {
    fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().all(|entry| {
            let name = entry.file_name();
            name == ".git" || name == ".hibi" || name == ".DS_Store"
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_git_and_ssh_say_is_understood() {
        let host = "github.com";
        let h = || host.to_owned();
        for (said, meant) in [
            (
                "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
                Refusal::NoAccess(h()),
            ),
            (
                "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
                Refusal::NoAccess(h()),
            ),
            (
                "Host key verification failed.\nfatal: Could not read from remote repository.",
                Refusal::UnknownHost(h()),
            ),
            (
                "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed.",
                Refusal::HostChanged(h()),
            ),
            (
                "remote: Permission to a/b.git denied to c.\nfatal: unable to access 'https://github.com/a/b.git/': The requested URL returned error: 403",
                Refusal::NoPermission(h()),
            ),
            (
                "ERROR: The key you are authenticating with has been marked as read only.",
                Refusal::NoPermission(h()),
            ),
            (
                "ERROR: Repository not found.\nfatal: Could not read from remote repository.",
                Refusal::NotFound,
            ),
            (
                "fatal: repository 'https://github.com/a/b.git/' not found",
                Refusal::NotFound,
            ),
            (
                "ssh: Could not resolve hostname github.com: nodename nor servname provided, or not known",
                Refusal::Offline(h()),
            ),
            (
                "fatal: unable to access 'https://github.com/a/b.git/': Could not resolve host: github.com",
                Refusal::Offline(h()),
            ),
            (
                "fatal: odd trouble with https://me:token@github.com/a",
                Refusal::Other("fatal: odd trouble with https://github.com/a".into()),
            ),
        ] {
            assert_eq!(refusal(said, host), meant, "{said}");
        }
    }

    #[test]
    fn the_other_way_of_reaching_an_address() {
        let other = |url: &str| other_form(url).map(|form| form.url);
        assert_eq!(
            other("git@github.com:a/b.git").as_deref(),
            Some("https://github.com/a/b.git")
        );
        assert_eq!(
            other("https://github.com/a/b").as_deref(),
            Some("git@github.com:a/b.git")
        );
        assert_eq!(other("alice@box:b"), None);
        assert_eq!(other("/tmp/b.git"), None);
    }
}
