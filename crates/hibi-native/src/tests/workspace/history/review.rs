//! A walk through the panel: edits, saves, outside changes, put-backs and restores in any
//! order. Each write by History is one step to undo, and none goes over a change made outside.

use super::put::buttons;
use super::*;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

/// Opens History, half of the time on a selected stretch of lines.
fn reopen(dice: &mut Dice, rt: &mut Runtime<State>) {
    let now = text(rt);
    let starts: Vec<usize> = std::iter::once(0)
        .chain(now.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let from = dice.roll(starts.len());
    let to = starts
        .get(from + 1 + dice.roll(3))
        .copied()
        .unwrap_or(now.len());
    if dice.roll(2) == 0 {
        history(rt);
    } else {
        let from = starts[from];
        rt.update(move |s, tx| {
            s.notes[0].edit.set_selection(from, to);
            crate::history::show_selection(s, tx);
        });
        settle(rt);
        if !rt.state.history.open() {
            history(rt);
        }
    }
    // Changes are put back from a comparison, restores made from a version alone. A passage
    // is left alone, to be restored.
    if rt.find("history-scope").is_none() && dice.roll(3) != 0 && rt.find("history-now").is_some() {
        super::two::shift_click(rt, "history-now");
    }
}

/// Whether a press can reach `key`: it is inside the preview, not scrolled out of it.
fn reachable(rt: &Runtime<State>, key: &str) -> bool {
    rt.find(key).is_some() && element(rt, key).rect[1] < 590.0
}

const WORDS: [&str; 6] = [
    "alpha beta",
    "",
    "## Notes",
    "- [ ] todo",
    "café 🌿 crème",
    "}",
];

fn edit(dice: &mut Dice, rt: &mut Runtime<State>) {
    let kind = dice.roll(3);
    let mut lines: Vec<String> = text(rt).split('\n').map(str::to_owned).collect();
    let at = dice.roll(lines.len());
    match kind {
        0 => lines.insert(at, format!("{} {}", WORDS[dice.roll(6)], dice.roll(9))),
        1 if lines.len() > 3 => drop(lines.remove(at)),
        _ => lines[at] = WORDS[dice.roll(6)].to_owned(),
    }
    let next = lines.join("\n");
    rt.update(move |s, tx| {
        let note = &mut s.notes[0];
        let end = note.edit.text.len();
        crate::editing::replace(&mut note.edit, 0..end, &next);
        s.edited(0, tx);
    });
    settle(rt);
}

#[test]
fn any_order_of_history_writes_is_one_undo_each_and_never_over_an_outside_change() {
    // Each seed is an app and a folder of its own, so they walk side by side.
    let counts = std::thread::scope(|scope| {
        let walks: Vec<_> = (0..6)
            .map(|first| scope.spawn(move || history_walks(first, 6)))
            .collect();
        walks.into_iter().fold([0; 4], |mut all, walk| {
            for (total, n) in all.iter_mut().zip(walk.join().unwrap()) {
                *total += n;
            }
            all
        })
    });
    let [puts, restores, passages, stale] = counts;
    eprintln!(
        "{puts} put back, {restores} restored ({passages} passages), {stale} outside changes"
    );
    assert!(puts > 20 && restores > 20 && passages > 5 && stale > 20);
}

/// The walks of every `step`th seed from `first`: how often each thing happened.
fn history_walks(first: u64, step: usize) -> [usize; 4] {
    let (mut puts, mut restores, mut stale, mut passages) = (0, 0, 0, 0);
    for seed in (first + 1..=96).step_by(step) {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let dir = Dir::new();
        dir.file(
            "workspace/Alpha.md",
            "# Alpha\n\nalpha beta\n- [ ] todo\n## Notes\n}\n",
        );
        let mut rt = notes(&dir);
        for _ in 0..3 + dice.roll(5) {
            edit(&mut dice, &mut rt);
            if dice.roll(2) == 0 {
                rt.update(|s, tx| s.save_active(tx));
                settle(&mut rt);
            }
            pause(&mut rt, 200);
        }
        reopen(&mut dice, &mut rt);
        for round in 0..30 {
            let context = format!("seed {seed} round {round}");
            if !rt.state.history.open() {
                reopen(&mut dice, &mut rt);
            }
            match dice.roll(10) {
                0 => {
                    let name = ["rendered", "source", "now", "now"][dice.roll(4)];
                    if name == "now" {
                        if rt.find("history-now").is_some() {
                            super::two::shift_click(&mut rt, "history-now");
                        }
                    } else if rt.find(&format!("history-show-{name}")).is_some() {
                        click(&mut rt, &format!("history-show-{name}"));
                    }
                }
                1 | 2 => press(
                    &mut rt,
                    match dice.roll(4) {
                        0 => Key::Down,
                        1 => Key::Up,
                        2 => Key::Right,
                        _ => Key::Left,
                    },
                ),
                3 => {
                    rt.key(KeyEvent {
                        key: if dice.roll(2) == 0 {
                            Key::Down
                        } else {
                            Key::Up
                        },
                        mods: Mods::SHIFT,
                    });
                    settle(&mut rt);
                }
                4..=6 => {
                    let shown = buttons(&rt);
                    if shown.is_empty() {
                        continue;
                    }
                    let key = shown[dice.roll(shown.len())].0.clone();
                    if !reachable(&rt, &key) {
                        continue;
                    }
                    let before = text(&rt);
                    click(&mut rt, &key);
                    let after = text(&rt);
                    if after == before {
                        continue;
                    }
                    puts += 1;
                    assert!(rt.state.history.open(), "{context}");
                    press(&mut rt, Key::Escape);
                    rt.click("format-undo");
                    settle(&mut rt);
                    assert_eq!(text(&rt), before, "{context}: one undo");
                    rt.click("format-redo");
                    settle(&mut rt);
                    assert_eq!(text(&rt), after, "{context}: one redo");
                }
                7 => {
                    // Restore is of one version, so a comparison is left first.
                    if rt.find("history-selection-second").is_some() {
                        for _ in 0..1 + dice.roll(4) {
                            press(&mut rt, Key::Down);
                        }
                    }
                    let before = text(&rt);
                    if rt.find("history-restore").is_none()
                        || element(&rt, "history-restore").disabled
                    {
                        continue;
                    }
                    let part = element(&rt, "history-restore")
                        .label
                        .unwrap()
                        .contains("passage");
                    let chosen = rt.state.history.passage_now();
                    click(&mut rt, "history-restore");
                    assert!(!rt.state.history.open(), "{context}");
                    if part {
                        let range = chosen.expect("a passage");
                        let after = text(&rt);
                        assert!(after.starts_with(&before[..range.start]), "{context}");
                        assert!(after.ends_with(&before[range.end..]), "{context}");
                        passages += 1;
                    }
                    assert_ne!(text(&rt), before, "{context}");
                    restores += 1;
                    rt.click("format-undo");
                    settle(&mut rt);
                    assert_eq!(text(&rt), before, "{context}: one undo");
                }
                _ => {
                    // Another app rewrites the file while the panel is up.
                    rt.update(|s, tx| s.save_active(tx));
                    settle(&mut rt);
                    let outside = format!("{}outside {round}\n", text(&rt));
                    std::fs::write(dir.0.join("workspace/Alpha.md"), &outside).unwrap();
                    rt.update(|s, _| s.reload_from_disk(0));
                    settle(&mut rt);
                    assert_eq!(text(&rt), outside, "{context}");
                    if let Some(key) = buttons(&rt).first().map(|b| b.0.clone())
                        && reachable(&rt, &key)
                    {
                        click(&mut rt, &key);
                    }
                    if rt.find("history-restore").is_some() {
                        click(&mut rt, "history-restore");
                    }
                    assert_eq!(text(&rt), outside, "{context}: written over");
                    stale += 1;
                    press(&mut rt, Key::Escape);
                }
            }
        }
    }
    [puts, restores, passages, stale]
}
