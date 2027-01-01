//! Which build an app bundle holds, and whether it is whole. A build is its code signature's
//! directory hash, which takes in the program, `Info.plist` and the hashes of every file and
//! program in the bundle, so nothing times or version numbers say matters.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CODESIGN: &str = "/usr/bin/codesign";
const PLUTIL: &str = "/usr/bin/plutil";

/// The program every Hibi bundle runs, as `nix/Info.plist` names it.
pub const EXECUTABLE: &str = "hibi-native";

/// Set in `nix/Info.plist` by builds that can take over a running Hibi. Older builds are left
/// for the next ordinary launch.
const HANDOVER: &str = "HibiHandover";

/// Puts the app at `from` at `to` in one step, leaving what was at `to` at `from`. Where the
/// filesystem can't, the old one is set aside as `previous.app` beside `from` for the moment
/// between.
pub fn swap(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
    if fs::symlink_metadata(to).is_err() {
        return fs::rename(from, to);
    }
    let (a, b) = (c(from)?, c(to)?);
    // SAFETY: two C strings that live through the call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::ENOTSUP | libc::EINVAL) => set_aside(from, to),
        _ => Err(err),
    }
}

fn set_aside(from: &Path, to: &Path) -> std::io::Result<()> {
    let aside = from.with_file_name("previous.app");
    fs::rename(to, &aside)?;
    fs::rename(from, to).inspect_err(|_| {
        let _ = fs::rename(&aside, to);
    })
}

/// The `.app` that `exe` is the program of.
pub fn of_program(exe: &Path) -> Option<PathBuf> {
    let folder = exe.parent()?;
    let app = folder.parent()?.parent()?;
    (folder.ends_with("Contents/MacOS") && app.extension().is_some_and(|kind| kind == "app"))
        .then(|| app.to_owned())
}

/// The paths to watch for the bundle this process was started from, given its program's path
/// as it was started. A person's link to the app is watched as a link, so that pointing it at
/// another build shows. A build in the Nix store never changes, so the usual places a link to
/// it is kept are watched instead.
pub fn origins(exe: &Path, home: &Path, user: &str) -> Vec<PathBuf> {
    let Some(started) = of_program(exe) else {
        return Vec::new();
    };
    // macOS runs a downloaded app from a temporary copy until it is moved.
    if started
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Vec::new();
    }
    let Ok(real) = started.canonicalize() else {
        return vec![started];
    };
    let mut found = BTreeSet::new();
    if started != real {
        found.insert(started.clone());
    }
    if real.starts_with("/nix/store")
        && let Some(name) = real.file_name()
    {
        let places = [
            home.join("Applications"),
            home.join("Applications/Home Manager Apps"),
            home.join(".nix-profile/Applications"),
            "/Applications".into(),
            "/Applications/Nix Apps".into(),
            "/run/current-system/Applications".into(),
            PathBuf::from("/etc/profiles/per-user")
                .join(user)
                .join("Applications"),
        ];
        found.extend(
            places
                .into_iter()
                .map(|place| place.join(name))
                .filter(|link| link.canonicalize().is_ok_and(|to| to == real)),
        );
    }
    if found.is_empty() {
        vec![started]
    } else {
        found.into_iter().collect()
    }
}

/// This process's own build, as the kernel holds it, which no change on disk can alter.
pub fn running() -> Option<String> {
    unsafe extern "C" {
        fn csops(
            pid: libc::pid_t,
            ops: libc::c_uint,
            useraddr: *mut libc::c_void,
            usersize: libc::size_t,
        ) -> libc::c_int;
    }
    const CDHASH: libc::c_uint = 5;
    let mut hash = [0u8; 20];
    // SAFETY: at most `hash.len()` bytes are written to `hash`.
    let done = unsafe { csops(libc::getpid(), CDHASH, hash.as_mut_ptr().cast(), hash.len()) };
    (done == 0).then(|| hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn quiet(command: &mut Command) -> Option<std::process::Output> {
    command.stdin(Stdio::null()).output().ok()
}

/// The build on disk at `bundle`, by its signature. Says nothing about whether it is whole.
pub fn build(bundle: &Path) -> Option<String> {
    let out = quiet(
        Command::new(CODESIGN)
            .args(["-d", "--verbose=3"])
            .arg(bundle),
    )?;
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .find_map(|line| line.strip_prefix("CDHash="))
        .map(str::to_owned)
}

/// Whether every file is there and matches the signature.
pub fn verified(bundle: &Path) -> bool {
    quiet(
        Command::new(CODESIGN)
            .args(["--verify", "--strict"])
            .arg(bundle),
    )
    .is_some_and(|out| out.status.success())
}

pub fn plist(bundle: &Path, key: &str) -> Option<String> {
    let out = quiet(
        Command::new(PLUTIL)
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(bundle.join("Contents/Info.plist")),
    )?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    /// The running build, or something that isn't a build to restart into.
    Same,
    /// A whole build of this app that isn't the one running.
    Other(String),
    /// Missing, or only partly there.
    Unready,
}

/// What `bundle` holds beside the `running` build of the app called `identifier`.
pub fn look(bundle: &Path, running: &str, identifier: &str) -> Look {
    let Some(found) = build(bundle) else {
        return Look::Unready;
    };
    if found == running {
        return Look::Same;
    }
    if !verified(bundle) {
        return Look::Unready;
    }
    let ours = plist(bundle, "CFBundleIdentifier").as_deref() == Some(identifier)
        && plist(bundle, HANDOVER).is_some();
    if ours { Look::Other(found) } else { Look::Same }
}

/// What changes when the files of `bundle` do, cheap enough to ask after every event.
pub fn stamp(bundle: &Path) -> Vec<(PathBuf, u64, u64, i64, i64)> {
    let real = bundle.canonicalize().unwrap_or_else(|_| bundle.to_owned());
    inside(&real)
        .into_iter()
        .filter_map(|path| {
            let meta = fs::metadata(&path).ok()?;
            Some((
                path,
                meta.ino(),
                meta.len(),
                meta.mtime(),
                meta.mtime_nsec(),
            ))
        })
        .collect()
}

/// The folders and files of `bundle` that a replacement touches.
pub fn inside(bundle: &Path) -> Vec<PathBuf> {
    [
        "",
        "Contents",
        "Contents/Info.plist",
        "Contents/MacOS",
        "Contents/MacOS/hibi-native",
        "Contents/MacOS/hibi-backup",
        "Contents/Resources",
        "Contents/_CodeSignature",
        "Contents/_CodeSignature/CodeResources",
    ]
    .iter()
    .map(|rel| {
        if rel.is_empty() {
            bundle.to_owned()
        } else {
            bundle.join(rel)
        }
    })
    .collect()
}
