//! Installing while Hibi is open: the swap and `tools/install-native`.

use super::*;

// ---- Installing ---------------------------------------------------------------------------

#[test]
fn swapping_leaves_the_new_app_in_place_and_the_old_one_beside() {
    let dir = Dir::new();
    let (new, installed) = (dir.path("scratch/New.app"), dir.path("Apps/Hibi.app"));
    dir.write("scratch/New.app/which", "new");
    fs::create_dir_all(installed.parent().unwrap()).unwrap();
    bundle::swap(&new, &installed).unwrap();
    assert_eq!(dir.read("Apps/Hibi.app/which"), "new");
    dir.write("scratch/New.app/which", "newer");
    bundle::swap(&new, &installed).unwrap();
    assert_eq!(dir.read("Apps/Hibi.app/which"), "newer");
    assert_eq!(dir.read("scratch/New.app/which"), "new");
}

/// A home of its own, a `cargo` that builds stand-ins, and the installer run against them.
struct Installer {
    dir: Dir,
}

impl Installer {
    fn new() -> Self {
        let dir = Dir::new();
        fs::create_dir_all(dir.path("home")).unwrap();
        let target = dir.path("target");
        dir.script(
            "bin/cargo",
            &format!(
                r#"case "$1" in
metadata) printf '{{"target_directory":"%s"}}\n' '{}' ;;
esac"#,
                target.display()
            ),
        );
        // `swap-bundles NEW INSTALLED`, which the test above covers for real.
        dir.script(
            "target/release/hibi-native",
            r#"[ -n "${SWAP_HANGS:-}" ] && { touch "$SWAP_HANGS"; sleep 20; exit 1; }
if [ -e "$3" ]; then mv "$3" "$3.out"; mv "$2" "$3"; mv "$3.out" "$2"; else mv "$2" "$3"; fi"#,
        );
        dir.script("target/release/hibi-backup", "exit 0 # backup");
        Self { dir }
    }

    fn app(&self) -> PathBuf {
        self.dir.path("home/Applications/Hibi Native.app")
    }

    fn command(&self) -> Command {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/install-native");
        let mut command = Command::new(script);
        command.env_clear().env("HOME", self.dir.path("home")).env(
            "PATH",
            format!("{}:/usr/bin:/bin", self.dir.path("bin").display()),
        );
        command
    }

    fn install(&self) -> (bool, String) {
        let out = self.command().output().unwrap();
        let said = [out.stdout, out.stderr].concat();
        (
            out.status.success(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    }

    fn build(&self) -> Option<String> {
        assert!(bundle::verified(&self.app()), "a whole app");
        bundle::build(&self.app())
    }

    fn change(&self) {
        self.dir
            .script("target/release/hibi-backup", "exit 0 # changed");
    }

    fn leftovers(&self) -> usize {
        fs::read_dir(self.dir.path("home/Applications"))
            .unwrap()
            .count()
            - 1
    }
}

#[test]
fn the_installer_never_leaves_no_app_and_cleans_up() {
    let installer = Installer::new();
    let (ok, said) = installer.install();
    assert!(ok, "{said}");
    assert_eq!(said, format!("Installed {}\n", installer.app().display()));
    let first = installer.build();

    // A disk that fills while the app is put together.
    installer.dir.script("bin/cp", "exit 1");
    assert!(!installer.install().0);
    assert_eq!(installer.build(), first);
    assert_eq!(installer.leftovers(), 0);
    fs::remove_file(installer.dir.path("bin/cp")).unwrap();

    // Stopped at the worst moment.
    installer.change();
    let reached = installer.dir.path("reached");
    let mut command = installer.command();
    command.env("SWAP_HANGS", &reached).stdout(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().unwrap();
    until("the swap", || reached.exists());
    // SAFETY: the group of a process this test started.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGTERM) };
    assert!(!child.wait().unwrap().success());
    assert_eq!(installer.build(), first);
    assert_eq!(installer.leftovers(), 0);

    let (ok, said) = installer.install();
    assert!(ok, "{said}");
    assert_ne!(installer.build(), first);
    assert_eq!(installer.leftovers(), 0);
}

/// Stands for an open Hibi: this test program, installed as the app and left running.
#[test]
#[ignore = "a process for the installer test to find"]
fn stays_open() {
    std::thread::sleep(Duration::from_secs(30));
}

#[test]
fn the_installer_says_to_press_restart_when_hibi_is_open() {
    let installer = Installer::new();
    assert!(installer.install().0);
    let program = installer.app().join("Contents/MacOS/hibi-native");
    fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    sign(&installer.app());
    let open = Old(Command::new(&program)
        .args(["--ignored", "--exact", "update::tests::install::stays_open"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap());
    let (ok, said) = installer.install();
    assert!(ok, "{said}");
    assert_eq!(
        said.lines().last(),
        Some("Hibi is open: press Restart to update.")
    );
    drop(open);
    assert_eq!(installer.install().1.lines().count(), 1);
}

#[test]
fn the_installer_says_what_is_missing_and_leaves_a_link_alone() {
    let installer = Installer::new();
    fs::remove_file(installer.dir.path("bin/cargo")).unwrap();
    let (ok, said) = installer.install();
    assert!(!ok);
    assert!(said.contains("Rust is missing"), "{said}");
    let out = installer
        .command()
        .env("HIBI_DEV_SHELL", "env")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("HIBI_DEV_SHELL has no cargo"));
    // A shell of the person's own that has it.
    installer
        .dir
        .script("shell/cargo", &installer_cargo(&installer));
    installer.dir.script(
        "bin/with-rust",
        &format!(
            "PATH='{}':$PATH exec \"$@\"",
            installer.dir.path("shell").display()
        ),
    );
    let out = installer
        .command()
        .env("HIBI_DEV_SHELL", "with-rust")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let linked = Installer::new();
    let elsewhere = linked.dir.path("store/Hibi.app");
    make(&elsewhere, OLD, true);
    fs::create_dir_all(linked.app().parent().unwrap()).unwrap();
    symlink(&elsewhere, linked.app()).unwrap();
    let (ok, said) = linked.install();
    assert!(!ok);
    assert!(said.contains("is a link"), "{said}");
    assert!(linked.app().is_symlink());
}

fn installer_cargo(installer: &Installer) -> String {
    format!(
        r#"case "$1" in
metadata) printf '{{"target_directory":"%s"}}\n' '{}' ;;
esac"#,
        installer.dir.path("target").display()
    )
}
