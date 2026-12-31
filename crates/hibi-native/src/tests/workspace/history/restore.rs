//! Restore says which version it brings back.

use super::compare::{show, week};
use super::*;
use crate::tests::open_days;

const RESTORE: &str = "history-restore";
const CONTROLS: [&str; 4] = [
    "history-show-this-edit",
    "history-show-since-then",
    "history-show-rendered",
    "history-show-source",
];

/// What the button shows, and its name.
fn restore(rt: &Runtime<State>) -> (String, String) {
    let button = element(rt, RESTORE);
    let [x, y, w, h] = button.target;
    let shown = rt
        .elements()
        .into_iter()
        .filter(|e| {
            let [a, b, c, d] = e.target;
            a >= x && b >= y && a + c <= x + w && b + d <= y + h
        })
        .find_map(|e| e.text)
        .expect("words on the button");
    (shown, button.label.expect("a name"))
}

fn controls(rt: &Runtime<State>) -> [[f32; 4]; 4] {
    CONTROLS.map(|key| element(rt, key).target)
}

#[test]
fn restore_names_its_version_and_the_controls_stay_put() {
    let repo = week();
    let mut rt = repo.open();
    show(&mut rt);
    let at = controls(&rt);
    let day = entries_key(&rt, "history-day-");
    open_days(&mut rt);
    assert_eq!(controls(&rt), at);

    // A commit with a message goes by its date, not its message.
    let says = |rt: &mut Runtime<State>, row: &str, shown: &str, name: &str| {
        click(rt, row);
        assert_eq!(restore(rt), (shown.to_owned(), name.to_owned()), "{row}");
        assert_eq!(controls(rt), at, "{row}");
        let button = element(rt, RESTORE).target;
        assert!(button[0] >= at[3][0] + at[3][2], "{row}: {button:?}");
    };
    says(
        &mut rt,
        "history-git-0",
        "Restore Mar 3, 2025",
        "Restore Mar 3, 2025, 10:00 AM",
    );
    says(
        &mut rt,
        &day,
        "Restore Mar 2, 2025",
        "Restore Mar 2, 2025, 11:00 AM",
    );
    says(
        &mut rt,
        "history-git-2",
        "Restore Mar 2, 2025, 10:00 AM",
        "Restore Mar 2, 2025, 10:00 AM",
    );
    says(
        &mut rt,
        "history-git-4",
        "Restore Mar 1, 2025",
        "Restore Mar 1, 2025, 10:00 AM",
    );

    // Where it can't be pressed it is plain.
    click(&mut rt, "history-now");
    assert_eq!(restore(&rt), ("Restore".into(), "Restore".into()));
    assert!(element(&rt, RESTORE).disabled);
    assert_eq!(controls(&rt), at);
    click(&mut rt, "history-git-0");
    super::two::shift_click(&mut rt, "history-git-4");
    assert!(element(&rt, RESTORE).disabled);
    assert_eq!(
        restore(&rt),
        ("Restore".into(), "Restore Mar 3, 2025, 10:00 AM".into())
    );
    assert_eq!(controls(&rt), at);
}

#[test]
fn a_narrow_footer_says_restore_and_the_name_says_the_rest() {
    let repo = week();
    let mut state = State::load(None).unwrap();
    state.use_recents(Recents::new(&repo.0.support()));
    state.open_workspace(&repo.0.0.join("workspace")).unwrap();
    let mut rt = app(state).headless_runtime((700.0, 600.0), Env::new(true, 2.0));
    rt.frame(0.0);
    click(&mut rt, "Alpha.md");
    show(&mut rt);
    assert_eq!(
        restore(&rt),
        ("Restore".into(), "Restore Mar 3, 2025, 10:00 AM".into())
    );
}

fn entries_key(rt: &Runtime<State>, prefix: &str) -> String {
    rt.elements()
        .into_iter()
        .filter_map(|e| e.key)
        .find(|key| key.starts_with(prefix))
        .expect("a row")
}
