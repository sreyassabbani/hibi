//! Finding command-line tools on this computer, such as `typst`.
//!
//! An app opened from the Dock doesn't get the shell's `PATH`, and a project can bring its own
//! version of a tool. So a tool is looked for, in order:
//!
//! 1. at the path chosen in Settings;
//! 2. in the project's own tools;
//! 3. on `PATH`, then where the common package managers install.
//!
//! Nothing is run to find it.

use std::env;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Chosen,
    Project,
    System,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub path: PathBuf,
    pub origin: Origin,
}

/// Where a project keeps the programs of its development environment, from its root.
const PROJECT: [&str; 2] = [".devenv/profile/bin", ".pixi/envs/default/bin"];

fn is_program(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// `dir`'s tool called `name`, if an environment manager installed it. A program stored in the
/// workspace itself is not used: opening a folder someone sent must never run what is inside.
fn project_tool(dir: &Path, name: &str, root: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    PROJECT.iter().find_map(|bin| {
        let path = dir.join(bin).join(name);
        let real = path.canonicalize().ok()?;
        let installed = !real.starts_with(&root) && real.file_name()? == name;
        (installed && is_program(&real)).then_some(path)
    })
}

/// `PATH` and then where the common package managers install, which is where a program run by
/// the app should look: an app opened from the Dock has a much shorter `PATH` than a shell.
pub(crate) fn system_folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> =
        env::var_os("PATH").map_or_else(Vec::new, |path| env::split_paths(&path).collect());
    let home = env::home_dir().unwrap_or_default();
    // launchd may give a job `HOME` and `PATH` and nothing else.
    let user = env::var("USER").ok().unwrap_or_else(|| {
        let name = home.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    });
    folders.extend([
        home.join(".nix-profile/bin"),
        home.join(".local/state/nix/profile/bin"),
        PathBuf::from(format!("/etc/profiles/per-user/{user}/bin")),
        "/run/current-system/sw/bin".into(),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/opt/local/bin".into(),
        home.join(".cargo/bin"),
        home.join(".local/bin"),
    ]);
    folders.retain(|folder| folder.is_absolute());
    folders
}

/// Finds `name` for a file in `folder`, inside the workspace `root` if one is open.
pub fn find(
    name: &str,
    chosen: Option<&Path>,
    folder: Option<&Path>,
    root: Option<&Path>,
) -> Option<Tool> {
    let tool = |path: PathBuf, origin| Tool { path, origin };
    if let Some(path) = chosen {
        // A choice that stopped working is reported rather than quietly replaced.
        return is_program(path).then(|| tool(path.to_owned(), Origin::Chosen));
    }
    if let (Some(folder), Some(root)) = (folder, root) {
        let levels = folder.ancestors().take_while(|dir| dir.starts_with(root));
        for dir in levels {
            if let Some(path) = project_tool(dir, name, root) {
                return Some(tool(path, Origin::Project));
            }
        }
    }
    system_folders()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|path| is_program(path))
        .map(|path| tool(path, Origin::System))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn program(dir: &TempDir, rel: &str) -> PathBuf {
        dir.write(rel, "#!/bin/sh\n");
        let path = dir.path().join(rel);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn a_choice_wins_then_the_nearest_project_environment() {
        let dir = TempDir::new();
        let store = program(&dir, "store/abc/hibi-test-tool");
        let chosen = program(&dir, "chosen/tool");
        let root = dir.path().join("work");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::create_dir_all(root.join(".devenv/profile/bin")).unwrap();
        let notes = root.join("notes");
        let look =
            |chosen: Option<&Path>| find("hibi-test-tool", chosen, Some(&notes), Some(&root));
        assert_eq!(look(None), None);
        symlink(&store, root.join(".devenv/profile/bin/hibi-test-tool")).unwrap();
        let found = look(None).unwrap();
        assert_eq!(found.origin, Origin::Project);
        assert_eq!(look(Some(&chosen)).unwrap().origin, Origin::Chosen);
        assert_eq!(look(Some(Path::new("/nowhere/tool"))), None);
        // `sh` is on every PATH.
        assert_eq!(find("sh", None, None, None).unwrap().origin, Origin::System);
    }

    #[test]
    fn programs_inside_the_workspace_never_run() {
        let dir = TempDir::new();
        let root = dir.path().join("work");
        program(&dir, "work/.devenv/profile/bin/hibi-test-tool");
        assert_eq!(find("hibi-test-tool", None, Some(&root), Some(&root)), None);
        fs::remove_file(root.join(".devenv/profile/bin/hibi-test-tool")).unwrap();
        program(&dir, "work/evil");
        symlink(
            root.join("evil"),
            root.join(".devenv/profile/bin/hibi-test-tool"),
        )
        .unwrap();
        assert_eq!(find("hibi-test-tool", None, Some(&root), Some(&root)), None);
        // Nor does another program under the tool's name.
        fs::remove_file(root.join(".devenv/profile/bin/hibi-test-tool")).unwrap();
        symlink("/bin/sh", root.join(".devenv/profile/bin/hibi-test-tool")).unwrap();
        assert_eq!(find("hibi-test-tool", None, Some(&root), Some(&root)), None);
    }
}
