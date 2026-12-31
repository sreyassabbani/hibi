//! Cases found by reading the engine, and a randomized walk over two computers.

use std::fs;

use super::super::End;
use super::{Tree, World};

#[test]
fn a_file_someone_took_out_of_the_backup_and_ignored_stays_out() {
    let world = World::new();
    world.write("token.env", "KEY=1\n");
    world.git(&["add", "-A"]);
    world.git(&["commit", "-q", "-m", "by hand"]);
    // The person stops backing it up.
    world.git(&["rm", "-q", "--cached", "token.env"]);
    world.write(".gitignore", "token.env\n");
    world.write("token.env", "KEY=2\n");

    world.run();

    assert!(!world.files_at("HEAD").contains(&"token.env".to_owned()));
    assert_eq!(world.read("token.env"), "KEY=2\n");
    assert_eq!(world.git(&["status", "--porcelain"]), "");
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

const NAMES: [&str; 6] = ["a.md", "b.md", "dir/c.md", "dir/d.md", "e f.md", "g.md"];

fn meddle(dice: &mut Dice, root: &std::path::Path, mark: &str) {
    for _ in 0..1 + dice.roll(3) {
        let path = root.join(NAMES[dice.roll(NAMES.len())]);
        let old = fs::read_to_string(&path).unwrap_or_default();
        match dice.roll(6) {
            0 => {
                let _ = fs::remove_file(&path);
            }
            1 => {
                let to = root.join(NAMES[dice.roll(NAMES.len())]);
                if path.is_file() && !to.exists() {
                    fs::create_dir_all(to.parent().unwrap()).unwrap();
                    fs::rename(&path, to).unwrap();
                }
            }
            kind => {
                let mut lines: Vec<&str> = old.lines().collect();
                let at = match kind {
                    2 => 0,
                    3 => lines.len(),
                    _ => dice.roll(lines.len() + 1),
                };
                lines.insert(at, mark);
                if kind == 5 && lines.len() > 2 {
                    lines.remove(dice.roll(lines.len()));
                }
                super::write(&path, &format!("{}\n", lines.join("\n")));
            }
        }
    }
}

/// Every file of `tree` is in commit `rev` as it was.
fn holds(world: &World, rev: &str, tree: &Tree) {
    for (path, (_, bytes, _)) in tree {
        let said = world.git(&["cat-file", "blob", &format!("{rev}:{path}")]);
        assert_eq!(said, String::from_utf8_lossy(bytes).trim_end(), "{path}");
    }
    assert_eq!(
        world.files_at(rev),
        tree.keys().cloned().collect::<Vec<_>>()
    );
}

#[test]
fn random_changes_on_two_computers_never_lose_a_file() {
    // `HIBI_LONG=1` walks more histories.
    let seeds = if std::env::var_os("HIBI_LONG").is_some() {
        24
    } else {
        4
    };
    let seen = std::thread::scope(|scope| {
        let walks: Vec<_> = (1..=seeds)
            .map(|seed| scope.spawn(move || two_computers(seed)))
            .collect();
        walks.into_iter().fold([0; 3], |mut all, walk| {
            for (total, n) in all.iter_mut().zip(walk.join().unwrap()) {
                *total += n;
            }
            all
        })
    });
    eprintln!("pushes, conflicts, merges: {seen:?}");
    assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
}

/// One seed's walk: how often it pushed, met a conflict and merged.
fn two_computers(seed: u64) -> [usize; 3] {
    let mut seen = [0; 3];
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let world = World::new();
    let base: String = (0..12).map(|i| format!("line {i}\n")).collect();
    for name in NAMES {
        world.write(name, &base);
    }
    world.run();
    for round in 0..5 {
        if dice.roll(3) > 0 {
            world.other_git(&["pull", "-q"]);
            meddle(&mut dice, &world.other, &format!("there {seed} {round}"));
            world.other_git(&["add", "-A"]);
            let (ok, _) = super::git_in(
                world.home(),
                &world.other,
                &["commit", "-q", "-m", "elsewhere"],
            );
            if ok {
                world.other_git(&["push", "-q"]);
            }
        }
        meddle(&mut dice, &world.mac, &format!("here {seed} {round}"));
        if dice.roll(4) == 0 {
            world.git(&["add", "-A"]);
            meddle(&mut dice, &world.mac, &format!("after add {seed} {round}"));
        }
        let before = world.tree();
        let remote = world.remote_head();
        let report = world.run();
        let context = format!("seed {seed} round {round}: {:?}", report.end);
        let ours = report.committed.clone().unwrap_or_else(|| {
            // Nothing of ours was new.
            world.git(&["rev-parse", "HEAD"])
        });
        if report.committed.is_some() {
            holds(&world, &ours, &before);
        }
        match &report.end {
            End::Pushed | End::Nothing => {
                seen[0] += 1;
                if !report.merged {
                    assert_eq!(world.tree(), before, "{context}");
                }
            }
            End::Conflict(_) => {
                seen[1] += 1;
                assert_eq!(world.tree(), before, "{context}");
                assert_eq!(world.remote_head(), remote, "{context}");
                // The next round starts from agreement again.
                world.git(&["reset", "-q", "--hard", "origin/main"]);
            }
            other => panic!("{context} {other:?}"),
        }
        if report.merged {
            seen[2] += 1;
            let (ok, _) = world.try_git(&["merge-base", "--is-ancestor", &ours, "HEAD"]);
            assert!(ok, "{context}");
            assert_eq!(world.remote_head(), world.head(), "{context}");
        }
        assert_eq!(world.git(&["status", "--porcelain"]), "", "{context}");
        world.assert_tidy();
    }
    seen
}
