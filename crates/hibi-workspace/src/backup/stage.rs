//! What the next backup holds. A run commits it and the panel lists it, from the same code.
//!
//! [`scan`] decides about every changed file, [`apply`] stages the decision into a private index
//! and then checks what was staged, so a file that grew or appeared in between can't slip in.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use unicode_normalization::UnicodeNormalization;

use super::repo::{Repo, fields, nul};
use super::{Blocker, LeftOut};

/// GitHub refuses blobs over 100 MiB.
pub const MAX_FILE: u64 = 100 << 20;
/// How much of a new file is looked at for a private key.
const SNIFF: usize = 4096;
const GITLINK: &str = "160000";
/// A run that would delete more files than this, and more than a quarter of those tracked, is
/// held until a person says so.
const MASS_DELETIONS: usize = 20;

#[derive(Debug)]
pub enum StageError {
    Blocked(Blocker),
    Io(io::Error),
}

impl From<io::Error> for StageError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Paths are from the repository's top.
#[derive(Debug, Default)]
pub struct Plan {
    pub add: BTreeSet<String>,
    pub remove: BTreeSet<String>,
    /// Changed files that stay out, and whether each is new.
    pub left_out: BTreeMap<String, (LeftOut, bool)>,
    /// Files that are already backed up although they look like secrets.
    pub tracked_secrets: BTreeSet<String>,
    /// Bytes to be read, to judge how long staging will take.
    pub bytes: u64,
    /// Paths that are new to the repository.
    pub new: BTreeSet<String>,
}

/// The deletions that hold a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone {
    pub count: usize,
    /// Whether every one of them is a note, for the wording.
    pub notes: bool,
}

/// What staging `plan` into `index` would delete from the folder, if that is enough to hold a
/// run. A file that only moved is not gone, which Git's rename detection tells.
pub fn mass_deletion(
    repo: &Repo,
    index: &Path,
    base: &str,
    staged: &[Staged],
) -> io::Result<Option<Gone>> {
    let deleted = staged.iter().filter(|entry| entry.status == 'D').count();
    if deleted <= MASS_DELETIONS {
        return Ok(None);
    }
    let out = repo
        .git()
        .index(index)
        .arg("--literal-pathspecs")
        .args([
            "diff-index",
            "--cached",
            "--find-renames",
            "-l0",
            "--diff-filter=D",
            "--name-only",
            "--no-ext-diff",
            "--no-textconv",
            "-z",
            base,
        ])
        .args(pathspec(repo))
        .ok()?;
    let gone: Vec<String> = fields(&out).collect();
    let out = repo
        .git()
        .arg("--literal-pathspecs")
        .args(["ls-tree", "-r", "--name-only", "-z", base])
        .args(pathspec(repo))
        .ok()?;
    let tracked = fields(&out).count();
    let held = gone.len() > MASS_DELETIONS && gone.len().saturating_mul(4) > tracked;
    Ok(held.then(|| Gone {
        count: gone.len(),
        notes: gone.iter().all(|path| crate::is_document_name(path)),
    }))
}

/// An entry of the private index that differs from `HEAD`.
#[derive(Debug)]
pub struct Staged {
    pub path: String,
    /// `A`, `M`, `D` or `T`.
    pub status: char,
    mode: String,
    old: String,
    oid: String,
}

/// Takes what is staged outside the workspace folder out of `index`, so it isn't committed.
pub fn drop_outside(repo: &Repo, index: &Path, base: &str) -> io::Result<()> {
    if repo.prefix.is_empty() {
        return Ok(());
    }
    let out = repo
        .git()
        .index(index)
        .args([
            "diff-index",
            "--cached",
            "--name-only",
            "--no-renames",
            "-z",
            base,
        ])
        .ok()?;
    let outside: Vec<String> = fields(&out)
        .filter(|path| !path.starts_with(&repo.prefix))
        .collect();
    repo.reset(index, &outside)
}

/// Limits a command to the workspace folder.
fn pathspec(repo: &Repo) -> Vec<&str> {
    if repo.prefix.is_empty() {
        Vec::new()
    } else {
        vec!["--", &repo.prefix]
    }
}

pub fn scan(
    repo: &Repo,
    index: &Path,
    base: &str,
    include: &[String],
    max_file: u64,
) -> Result<Plan, StageError> {
    let out = repo
        .git()
        .index(index)
        .arg("--literal-pathspecs")
        .args([
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ])
        .args(pathspec(repo))
        .ok()?;

    let mut plan = Plan::default();
    let mut paths = BTreeMap::new();
    // Taken out of the index, and the untracked files still to be seen there.
    let (mut unstaged, mut untracked) = (BTreeSet::new(), BTreeSet::new());
    for record in fields(&out) {
        let (path, new) = match record.split_once(' ') {
            Some(("?", path)) => {
                untracked.insert(path.to_owned());
                (path.to_owned(), true)
            }
            Some(("1", rest)) => {
                let parts: Vec<&str> = rest.splitn(8, ' ').collect();
                let [_, sub, head_mode, index_mode, tree_mode, _, _, path] = parts[..] else {
                    continue;
                };
                let link = [head_mode, index_mode, tree_mode].contains(&GITLINK);
                if sub.starts_with('S') || link {
                    plan.left_out.insert(
                        path.to_owned(),
                        (LeftOut::Repository, head_mode == "000000"),
                    );
                    continue;
                }
                if parts[0].starts_with('D') {
                    unstaged.insert(path.to_owned());
                }
                (path.to_owned(), head_mode == "000000")
            }
            Some(("u", _)) => return Err(StageError::Blocked(Blocker::Conflicted)),
            _ => continue,
        };
        // The same path is listed twice when it left the index but not the folder.
        let was_new = paths.entry(path).or_insert(new);
        *was_new &= new;
    }

    // Someone took these out of the index and ignored them, as `git rm --cached` does, so
    // `git add -A` would leave them out too. Adding them again could publish a secret.
    for path in unstaged.difference(&untracked) {
        if paths.remove(path).is_some() {
            plan.remove.insert(path.clone());
        }
    }

    let (renamed, clashing) = compare_case(repo, index)?;
    for path in clashing {
        if paths.remove(&path).is_some() {
            plan.left_out.insert(path, (LeftOut::NameClash, false));
        }
    }
    for (old, actual) in renamed {
        paths.remove(&old);
        plan.remove.insert(old);
        paths.insert(actual, false);
    }

    let include: BTreeSet<String> = include
        .iter()
        .map(|path| format!("{}{path}", repo.prefix))
        .collect();
    // New to the repository, and not backed up unless they turn out to be renames.
    let mut held = BTreeMap::new();
    for (path, new) in paths {
        if path.ends_with('/') {
            plan.left_out.insert(path, (LeftOut::Repository, true));
            continue;
        }
        if new && is_temporary(&path) {
            continue;
        }
        let meta = match look(&repo.top, &path) {
            Ok(Some(meta)) if !meta.is_dir() => meta,
            // Deleted, or a folder has taken its place.
            Ok(_) => {
                plan.remove.insert(path);
                continue;
            }
            Err(_) => {
                plan.left_out.insert(path, (LeftOut::Unreadable, new));
                continue;
            }
        };
        if new {
            plan.new.insert(path.clone());
        }
        if meta.is_symlink() {
            plan.add.insert(path);
            continue;
        }
        let file = repo.top.join(&path);
        let Some(head) = meta.is_file().then(|| sniff(&file)).and_then(Result::ok) else {
            plan.left_out.insert(path, (LeftOut::Unreadable, new));
            continue;
        };
        if meta.len() > max_file && !uses_lfs(repo, index, &path)? {
            held.insert(path, (LeftOut::TooLarge, new, meta.len()));
            continue;
        }
        if looks_secret(&path, &head) {
            if !new {
                plan.tracked_secrets.insert(path.clone());
            } else if !include.contains(&path) {
                held.insert(path, (LeftOut::Secret, new, meta.len()));
                continue;
            }
        }
        plan.bytes += meta.len();
        plan.add.insert(path);
    }

    // A file that only moved was backed up already, so it goes on being.
    if !held.is_empty() && !plan.remove.is_empty() {
        let removed: Vec<String> = plan.remove.iter().cloned().collect();
        let mut known = BTreeSet::new();
        let out = repo
            .git()
            .index(index)
            .args([
                "diff-index",
                "--cached",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "-z",
            ])
            .arg(base)
            .ok()?;
        // Entries the index already dropped, and then those it still holds.
        known.extend(parse_raw(&out).into_iter().map(|entry| entry.old));
        let out = repo
            .git()
            .index(index)
            .args(["ls-files", "-s", "-z"])
            .args(pathspec(repo))
            .ok()?;
        let removed: BTreeSet<&str> = removed.iter().map(String::as_str).collect();
        for record in fields(&out) {
            if let Some((info, path)) = record.split_once('\t')
                && removed.contains(path)
                && let Some(oid) = info.split(' ').nth(1)
            {
                known.insert(oid.to_owned());
            }
        }
        let mut moved = Vec::new();
        for path in held.keys().filter(|path| held[*path].1) {
            let oid = repo.git().args(["hash-object", "--"]).arg(path).text()?;
            if known.contains(&oid) {
                moved.push(path.clone());
            }
        }
        for path in moved {
            held.remove(&path);
            plan.new.remove(&path);
            plan.add.insert(path);
        }
    }
    plan.left_out.extend(
        held.into_iter()
            .map(|(path, (why, new, _))| (path, (why, new))),
    );
    Ok(plan)
}

/// Stages the plan into `index` and returns how it then differs from `base`.
pub fn apply(
    repo: &Repo,
    index: &Path,
    base: &str,
    plan: &mut Plan,
    include: &[String],
    max_file: u64,
) -> io::Result<Vec<Staged>> {
    // Left out, but someone had already staged it.
    let held: Vec<String> = plan
        .left_out
        .keys()
        .filter(|path| !path.ends_with('/'))
        .cloned()
        .collect();
    repo.reset(index, &held)?;
    let update = |flags: &[&str], paths: &BTreeSet<String>| -> io::Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let paths: Vec<String> = paths.iter().cloned().collect();
        repo.git()
            .index(index)
            .arg("update-index")
            .args(flags)
            .args(["-z", "--stdin"])
            .input(nul(&paths))
            .ok()
            .map(drop)
    };
    update(&["--force-remove"], &plan.remove)?;
    let add = &plan.add;
    // A file can vanish while Git reads it, which the second try sees.
    update(&["--add", "--remove", "--replace"], add)
        .or_else(|_| update(&["--add", "--remove", "--replace"], add))?;

    let staged = staged(repo, index, base)?;
    let sizes = sizes(repo, index, &staged)?;
    let gone: BTreeSet<&str> = staged
        .iter()
        .filter(|entry| entry.status == 'D')
        .map(|entry| entry.old.as_str())
        .collect();
    let include: BTreeSet<String> = include
        .iter()
        .map(|path| format!("{}{path}", repo.prefix))
        .collect();
    let mut refused = Vec::new();
    for entry in &staged {
        let added = entry.status == 'A';
        let moved = gone.contains(entry.oid.as_str());
        let why = if entry.mode == GITLINK {
            LeftOut::Repository
        } else if sizes.get(&entry.oid).is_some_and(|&size| size > max_file) && !moved {
            LeftOut::TooLarge
        } else if plan.new.contains(&entry.path)
            && !moved
            && !include.contains(&entry.path)
            && looks_secret(&entry.path, &[])
        {
            LeftOut::Secret
        } else {
            continue;
        };
        refused.push(entry.path.clone());
        plan.left_out.insert(entry.path.clone(), (why, added));
    }
    if refused.is_empty() {
        return Ok(staged);
    }
    repo.reset(index, &refused)?;
    Ok(staged
        .into_iter()
        .filter(|entry| !refused.contains(&entry.path))
        .collect())
}

fn staged(repo: &Repo, index: &Path, base: &str) -> io::Result<Vec<Staged>> {
    let out = repo
        .git()
        .index(index)
        .args([
            "diff-index",
            "--cached",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "-z",
        ])
        .arg(base)
        .ok()?;
    Ok(parse_raw(&out))
}

/// Parses `:<mode> <mode> <oid> <oid> <status>\0<path>\0`.
fn parse_raw(bytes: &[u8]) -> Vec<Staged> {
    let mut records = fields(bytes);
    let mut entries = Vec::new();
    while let (Some(info), Some(path)) = (records.next(), records.next()) {
        let parts: Vec<&str> = info.trim_start_matches(':').split(' ').collect();
        if let [_, mode, old, oid, status] = parts[..] {
            entries.push(Staged {
                path,
                status: status.chars().next().unwrap_or('M'),
                mode: mode.to_owned(),
                old: old.to_owned(),
                oid: oid.to_owned(),
            });
        }
    }
    entries
}

fn sizes(repo: &Repo, index: &Path, staged: &[Staged]) -> io::Result<HashMap<String, u64>> {
    let asked: String = staged
        .iter()
        .filter(|entry| entry.status != 'D' && entry.mode != GITLINK)
        .map(|entry| format!("{}\n", entry.oid))
        .collect();
    if asked.is_empty() {
        return Ok(HashMap::new());
    }
    let out = repo
        .git()
        .index(index)
        .args(["cat-file", "--batch-check"])
        .input(asked.into_bytes())
        .ok()?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let (oid, _, size) = (parts.next()?, parts.next()?, parts.next()?);
            Some((oid.to_owned(), size.parse().ok()?))
        })
        .collect())
}

fn uses_lfs(repo: &Repo, index: &Path, path: &str) -> io::Result<bool> {
    let out = repo
        .git()
        .index(index)
        .args(["check-attr", "-z", "filter", "--"])
        .arg(path)
        .ok()?;
    Ok(fields(&out).nth(2).is_some_and(|value| value == "lfs"))
}

/// What is at `rel`, without following links: a file reached through a linked folder is gone as
/// far as Git is concerned. An error means it can't be told, so nothing is assumed.
fn look(top: &Path, rel: &str) -> io::Result<Option<fs::Metadata>> {
    let mut path = top.to_owned();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if parts.peek().is_none() => return Ok(Some(meta)),
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Ok(None),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(None);
            }
            Err(err) => return Err(err),
        }
    }
    Ok(None)
}

fn sniff(file: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(file)?
        .take(SNIFF as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Whether a file looks like a password or private key, by its name or how it starts.
pub fn looks_secret(path: &str, head: &[u8]) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_lowercase();
    let example = [".example", ".sample", ".template", ".dist"]
        .iter()
        .any(|end| lower.ends_with(end));
    let env = lower == ".env" || lower.starts_with(".env.") || lower.ends_with(".env");
    if env && !example {
        return true;
    }
    if matches!(
        lower.as_str(),
        "id_rsa" | "id_dsa" | "id_ecdsa" | "id_ed25519" | ".netrc" | ".pgpass" | ".git-credentials"
    ) || [".p12", ".pfx", ".keystore", ".jks"]
        .iter()
        .any(|end| lower.ends_with(end))
    {
        return true;
    }
    let key = |line: &str| line.starts_with("-----BEGIN ") && line.contains("PRIVATE KEY");
    let text = String::from_utf8_lossy(head);
    // A note may quote one further down.
    if crate::is_document_name(name) {
        text.trim_start_matches('\u{feff}')
            .trim_start()
            .lines()
            .next()
            .is_some_and(key)
    } else {
        text.lines().any(key)
    }
}

/// A file [`crate::write_atomic`] is part way through writing: `.<name>.<pid>-<n>.tmp`.
fn is_temporary(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    name.strip_prefix('.')
        .and_then(|name| name.strip_suffix(".tmp"))
        .and_then(|name| name.rsplit_once('.'))
        .and_then(|(_, stamp)| stamp.split_once('-'))
        .is_some_and(|(pid, n)| number(pid) && number(n))
}

/// A name as compared on a disk that doesn't tell case apart.
pub fn folded(name: &str) -> String {
    name.nfc().flat_map(char::to_lowercase).collect()
}

#[derive(Default)]
struct Folder {
    exact: HashMap<String, (String, bool)>,
    folded: HashMap<String, (String, bool)>,
}

/// Renames by case, and paths that share a file.
type CaseDifferences = (Vec<(String, String)>, Vec<String>);

/// On a disk that ignores case: the files renamed only by case, which Git doesn't notice, as
/// each index path with the path the file has now; and the index paths that share one file,
/// which must not be staged.
fn compare_case(repo: &Repo, index: &Path) -> io::Result<CaseDifferences> {
    if !repo.config_bool("core.ignorecase") {
        return Ok(Default::default());
    }
    let out = repo
        .git()
        .index(index)
        .arg("--literal-pathspecs")
        .args(["ls-files", "-z"])
        .args(pathspec(repo))
        .ok()?;
    let mut folders: HashMap<String, Folder> = HashMap::new();
    let mut renamed = Vec::new();
    let indexed: Vec<String> = fields(&out).collect();
    let mut names: HashMap<String, Vec<&String>> = HashMap::new();
    for path in &indexed {
        names.entry(folded(path)).or_default().push(path);
    }
    let clashing: Vec<String> = names
        .values()
        .filter(|paths| paths.len() > 1)
        .flatten()
        .map(|&path| path.clone())
        .collect();
    'paths: for path in &indexed {
        if names[&folded(path)].len() > 1 {
            continue;
        }
        // As Git spells the folders so far, and as the disk does.
        let mut actual = String::new();
        for part in path.split('/') {
            let folder = folders.entry(actual.clone()).or_insert_with(|| {
                let mut folder = Folder::default();
                for entry in fs::read_dir(repo.top.join(&actual))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                    let composed: String = name.nfc().collect();
                    folder.folded.insert(folded(&name), (composed.clone(), dir));
                    folder.exact.insert(composed.clone(), (composed, dir));
                }
                folder
            });
            let composed: String = part.nfc().collect();
            let Some((name, _)) = folder
                .exact
                .get(&composed)
                .or_else(|| folder.folded.get(&folded(part)))
            else {
                continue 'paths;
            };
            if !actual.is_empty() {
                actual.push('/');
            }
            actual.push_str(name);
        }
        if actual != path.nfc().collect::<String>() {
            renamed.push((path.clone(), actual));
        }
    }
    Ok((renamed, clashing))
}
