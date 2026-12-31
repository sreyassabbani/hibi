use super::*;

type T = Timeline<u32>;

fn utc(time: u64) -> Civil {
    let seconds = time / 1000;
    let (year, month, day) = date_of((seconds / 86_400) as i64);
    Civil {
        year,
        month,
        day,
        hour: (seconds / 3600 % 24) as u32,
        minute: (seconds / 60 % 60) as u32,
    }
}

/// US Eastern in 2026: an hour ahead from 8 March 07:00 to 1 November 06:00, UTC.
fn eastern(time: u64) -> Civil {
    let summer = (at(2026, 3, 8, 7, 0)..at(2026, 11, 1, 6, 0)).contains(&time);
    utc(time - if summer { 4 } else { 5 } * 3_600_000)
}

/// A UTC time.
fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> u64 {
    let days = civil_day(Civil {
        year,
        month,
        day,
        hour: 12,
        minute: 0,
    });
    (days as u64 * 86_400 + u64::from(hour) * 3600 + u64::from(minute) * 60) * 1000
}

/// 14 October 2026 at `hour`.
fn oct(day: u32, hour: u32) -> u64 {
    at(2026, 10, day, hour, 0)
}

fn m(id: u32, time: u64, text: &str) -> Moment<u32> {
    Moment::new(id, time, Some(text.into()))
}

fn lost(id: u32, time: u64) -> Moment<u32> {
    Moment::new(id, time, None)
}

fn named(id: u32, time: u64, text: &str) -> Moment<u32> {
    Moment {
        named: true,
        title: format!("commit {id}"),
        ..m(id, time, text)
    }
}

fn input(local: Vec<Moment<u32>>, commits: Vec<Moment<u32>>) -> Input<u32> {
    Input {
        now: "now text".into(),
        local,
        commits,
        older: None,
    }
}

fn build(local: Vec<Moment<u32>>) -> T {
    Timeline::new(input(local, Vec::new()), oct(14, 12), utc)
}

fn git(commits: Vec<Moment<u32>>) -> T {
    Timeline::new(input(Vec::new(), commits), oct(14, 12), utc)
}

fn shown(t: &T, expanded: &Expanded<u32>) -> Vec<String> {
    t.rows(expanded)
        .iter()
        .map(|r| format!("{}|{}", r.label, r.detail))
        .collect()
}

fn ids(t: &T) -> Vec<u32> {
    t.moments().map(|m| m.id).collect()
}

fn span(base: Option<At<u32>>, shown: At<u32>) -> Option<Span<u32>> {
    Some(Span { base, shown })
}

fn then(id: u32) -> At<u32> {
    At::Moment(id)
}

use Key::{Moment as One, Now, Run};
use Mode::{SinceThen, ThisEdit};

/// Now; 1; a day of 2, 3, 4; named 5; 6. Ids ascend going back.
fn sample() -> T {
    build(vec![
        m(1, oct(14, 9), "a"),
        m(2, oct(13, 23), "b"),
        m(3, oct(13, 15), "c"),
        m(4, oct(13, 9), "d"),
        named(5, oct(12, 15), "e"),
        m(6, oct(11, 9), "f"),
    ])
}

fn open(t: &T, key: Key<u32>) -> Expanded<u32> {
    let mut expanded = Expanded::new();
    t.set_expanded(&mut expanded, key, true);
    expanded
}

#[test]
fn rows_and_labels() {
    let mut commit = named(5, oct(12, 15), "e");
    commit.title = "Draft the intro".into();
    let mut pause = m(3, oct(13, 15), "c");
    pause.reason = Some(Reason::Paused);
    let t = build(vec![
        m(1, oct(14, 9), "a"),
        m(2, oct(13, 23), "b"),
        pause,
        commit,
        m(6, at(2025, 10, 11, 19, 11), "f"),
    ]);
    assert_eq!(
        shown(&t, &Expanded::new()),
        [
            "Now|",
            "Today|9:00 AM",
            "Yesterday|2 edits",
            "Draft the intro|Oct 12",
            "Sat, Oct 11, 2025|7:11 PM",
        ]
    );
    let expanded = open(&t, Run(3));
    assert_eq!(
        shown(&t, &expanded)[2..5],
        ["Yesterday|2 edits", "11:00 PM|", "3:00 PM|Pause"]
    );
    let kinds: Vec<RowKind> = t.rows(&expanded).iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            RowKind::Now,
            RowKind::Single,
            RowKind::Day {
                edits: 2,
                expanded: true
            },
            RowKind::Child,
            RowKind::Child,
            RowKind::Named,
            RowKind::Single,
        ]
    );
}

#[test]
fn older_days_show_the_weekday_and_named_rows_the_date() {
    let t = build(vec![
        named(1, oct(14, 9), "a"),
        named(2, oct(13, 9), "b"),
        m(3, oct(6, 9), "c"),
        named(4, at(2025, 12, 31, 9, 0), "d"),
    ]);
    assert_eq!(
        shown(&t, &Expanded::new())[1..],
        [
            "commit 1|Today",
            "commit 2|Yesterday",
            "Tue, Oct 6|9:00 AM",
            "commit 4|Dec 31, 2025",
        ]
    );
}

#[test]
fn a_day_ends_at_four() {
    let t = build(vec![
        m(1, at(2026, 10, 14, 4, 0), "a"),
        m(2, at(2026, 10, 14, 3, 59), "b"),
        m(3, at(2026, 10, 13, 4, 0), "c"),
        m(4, at(2026, 10, 13, 3, 59), "d"),
    ]);
    assert_eq!(
        shown(&t, &Expanded::new())[1..],
        ["Today|4:00 AM", "Yesterday|2 edits", "Mon, Oct 12|3:59 AM"]
    );
    // Before four in the morning, last evening is still today.
    let t = Timeline::new(
        input(vec![m(1, oct(13, 22), "a")], Vec::new()),
        oct(14, 2),
        utc,
    );
    assert_eq!(shown(&t, &Expanded::new())[1], "Today|10:00 PM");
}

#[test]
fn clock_changes_keep_the_local_boundary() {
    // Spring forward: 07:59 UTC is 3:59 EDT, 08:00 is 4:00.
    let spring = Timeline::new(
        input(
            vec![
                m(1, at(2026, 3, 8, 8, 0), "a"),
                m(2, at(2026, 3, 8, 7, 59), "b"),
                m(3, at(2026, 3, 8, 4, 30), "c"),
            ],
            Vec::new(),
        ),
        at(2026, 3, 9, 16, 0),
        eastern,
    );
    assert_eq!(
        shown(&spring, &Expanded::new())[1..],
        ["Yesterday|4:00 AM", "Sat, Mar 7|2 edits"]
    );
    // Fall back: both 1:30s, and 3:59 EST (08:59 UTC), are still Saturday's.
    let fall = Timeline::new(
        input(
            vec![
                m(1, at(2026, 11, 1, 9, 0), "a"),
                m(2, at(2026, 11, 1, 8, 59), "b"),
                m(3, at(2026, 11, 1, 6, 30), "c"),
                m(4, at(2026, 11, 1, 5, 30), "d"),
            ],
            Vec::new(),
        ),
        at(2026, 11, 2, 16, 0),
        eastern,
    );
    assert_eq!(
        shown(&fall, &Expanded::new())[1..],
        ["Yesterday|4:00 AM", "Sat, Oct 31|3 edits"]
    );
}

#[test]
fn the_year_turns_with_the_day() {
    let moments = vec![
        m(1, at(2027, 1, 1, 2, 0), "a"),
        m(2, at(2026, 12, 31, 22, 0), "b"),
        m(3, at(2026, 12, 29, 22, 0), "c"),
    ];
    let before = Timeline::new(
        input(moments.clone(), Vec::new()),
        at(2027, 1, 1, 3, 0),
        utc,
    );
    assert_eq!(
        shown(&before, &Expanded::new())[1..],
        ["Today|2 edits", "Tue, Dec 29|10:00 PM"]
    );
    let after = Timeline::new(input(moments, Vec::new()), at(2027, 1, 1, 12, 0), utc);
    assert_eq!(
        shown(&after, &Expanded::new())[1..],
        ["Yesterday|2 edits", "Tue, Dec 29, 2026|10:00 PM"]
    );
    // The caption has the calendar date.
    assert_eq!(after.stamp(then(1)), "Jan 1, 2:00 AM");
    assert_eq!(after.stamp(then(2)), "Dec 31, 2026, 10:00 PM");
}

#[test]
fn commits_keep_gits_order_despite_their_clocks() {
    let t = Timeline::new(
        input(
            vec![m(10, oct(13, 11), "saved")],
            vec![
                m(1, oct(13, 12), "a"),
                m(2, oct(13, 14), "b"),
                m(3, oct(13, 10), "c"),
                m(4, oct(13, 13), "d"),
            ],
        ),
        oct(14, 12),
        utc,
    );
    assert_eq!(ids(&t), [1, 2, 10, 3, 4]);
    let times: Vec<u64> = t.moments().map(|m| m.time).collect();
    assert_eq!(
        times,
        [
            oct(13, 12),
            oct(13, 12),
            oct(13, 11),
            oct(13, 10),
            oct(13, 10)
        ]
    );
}

#[test]
fn same_second_commits_stay_as_listed_above_an_equal_save() {
    let t = Timeline::new(
        input(
            vec![m(10, oct(13, 12), "saved")],
            vec![m(1, oct(13, 12), "a"), m(2, oct(13, 12), "b")],
        ),
        oct(14, 12),
        utc,
    );
    assert_eq!(ids(&t), [1, 2, 10]);
}

#[test]
fn automatic_messages() {
    assert!(is_automatic("vault backup: 2026-10-12 15:32:16"));
    for message in [
        "vault backup: before the trip",
        "vault backup: 2026-10-12 15:32:16 and more",
        "Fix typo",
        "",
    ] {
        assert!(!is_automatic(message), "{message}");
    }
}

#[test]
fn a_named_commit_splits_a_day() {
    let t = git(vec![
        m(1, oct(13, 20), "a"),
        m(2, oct(13, 19), "b"),
        named(3, oct(13, 18), "c"),
        m(4, oct(13, 17), "d"),
        m(5, oct(13, 16), "e"),
    ]);
    assert_eq!(
        shown(&t, &Expanded::new())[1..],
        [
            "Yesterday|2 edits",
            "commit 3|Yesterday",
            "Yesterday|2 edits"
        ]
    );
    // The two runs expand apart.
    let expanded = open(&t, Run(5));
    assert_eq!(t.rows(&expanded).len(), 6);
}

#[test]
fn identical_neighbors_merge() {
    // The oldest survives, since that is when the text arrived.
    let t = build(vec![
        m(1, oct(13, 12), "x"),
        m(2, oct(13, 11), "x"),
        m(3, oct(12, 11), "x"),
        m(4, oct(12, 10), "y"),
        m(5, oct(12, 9), "x"),
    ]);
    assert_eq!(ids(&t), [3, 4, 5]);
    assert_eq!(t.moment(1).map(|m| m.id), Some(3));
    assert_eq!(t.restore(One(2)), Some(3));
    // Named over unnamed, whichever is older.
    let t = git(vec![m(1, oct(13, 12), "x"), named(2, oct(13, 11), "x")]);
    assert_eq!(ids(&t), [2]);
    let t = git(vec![named(1, oct(13, 12), "x"), m(2, oct(13, 11), "x")]);
    assert_eq!(ids(&t), [1]);
    // Two named both stay.
    let t = git(vec![named(1, oct(13, 12), "x"), named(2, oct(13, 11), "x")]);
    assert_eq!(ids(&t), [1, 2]);
    // Across a named commit.
    let t = git(vec![
        m(1, oct(13, 12), "x"),
        named(2, oct(13, 11), "x"),
        m(3, oct(13, 10), "x"),
        named(4, oct(13, 9), "x"),
        m(5, oct(13, 8), "x"),
    ]);
    assert_eq!(ids(&t), [2, 4]);
    assert_eq!(t.moment(3).map(|m| m.id), Some(4));
    let t = git(vec![
        m(1, oct(13, 12), "x"),
        named(2, oct(13, 11), "y"),
        m(3, oct(13, 10), "x"),
    ]);
    assert_eq!(ids(&t), [1, 2, 3]);
}

#[test]
fn now_and_unreadable_moments_do_not_merge() {
    let t = build(vec![
        m(1, oct(13, 12), "now text"),
        lost(2, oct(13, 11)),
        lost(3, oct(13, 10)),
        m(4, oct(13, 9), "now text"),
    ]);
    assert_eq!(ids(&t), [1, 2, 3, 4]);
}

#[test]
fn empty_and_only_now() {
    let t = build(Vec::new());
    assert_eq!(shown(&t, &Expanded::new()), ["Now|"]);
    assert_eq!(t.opening(), Now);
    assert_eq!(t.span(ThisEdit, Now, None), span(None, At::Now));
    assert_eq!(t.span(SinceThen, Now, None), None);
    assert_eq!(t.restore(Now), None);
    let rows = t.rows(&Expanded::new());
    assert_eq!(t.rail(&rows, ThisEdit, Now, None), Some(0..1));
    assert_eq!(t.rail(&rows, SinceThen, Now, None), None);
    assert_eq!(
        t.caption(Span {
            base: None,
            shown: At::Now
        }),
        "Nothing → Now · 2 words"
    );
}

#[test]
fn the_span_table() {
    let t = sample();
    // A moment.
    assert_eq!(t.span(ThisEdit, One(5), None), span(Some(then(6)), then(5)));
    assert_eq!(
        t.span(SinceThen, One(5), None),
        span(Some(then(5)), At::Now)
    );
    // A child, in a day that needs no expanding to be asked about.
    assert_eq!(t.span(ThisEdit, One(3), None), span(Some(then(4)), then(3)));
    // A day row: before its first → its last, and its last → Now.
    assert_eq!(t.span(ThisEdit, Run(4), None), span(Some(then(5)), then(2)));
    assert_eq!(
        t.span(SinceThen, Run(4), None),
        span(Some(then(2)), At::Now)
    );
    assert_eq!(t.restore(Run(4)), Some(2));
    // Now.
    assert_eq!(t.span(ThisEdit, Now, None), span(Some(then(1)), At::Now));
    assert_eq!(t.span(SinceThen, Now, None), None);
    // The first moment ever.
    assert_eq!(t.span(ThisEdit, One(6), None), span(None, then(6)));
    assert_eq!(
        t.span(SinceThen, One(6), None),
        span(Some(then(6)), At::Now)
    );
}

#[test]
fn unreadable_moments_are_never_a_base() {
    let t = build(vec![
        m(1, oct(14, 9), "a"),
        lost(2, oct(13, 9)),
        lost(3, oct(12, 9)),
        m(4, oct(11, 9), "d"),
        lost(5, oct(10, 9)),
    ]);
    assert_eq!(t.span(ThisEdit, One(1), None), span(Some(then(4)), then(1)));
    assert_eq!(t.before(1).map(|m| m.id), Some(4));
    // Its own row is still shown, so the message can be.
    assert_eq!(t.span(ThisEdit, One(2), None), span(Some(then(4)), then(2)));
    assert_eq!(
        t.span(SinceThen, One(2), None),
        span(Some(then(4)), At::Now)
    );
    assert!(t.text(then(2)).is_none());
    assert_eq!(t.span(ThisEdit, One(4), None), span(None, then(4)));
    let t = build(vec![lost(1, oct(14, 9)), m(2, oct(13, 9), "b")]);
    assert_eq!(t.span(ThisEdit, Now, None), span(Some(then(2)), At::Now));
}

#[test]
fn the_extra_commit_is_only_a_base() {
    let mut data = input(
        vec![m(10, oct(9, 9), "ancient")],
        vec![m(1, oct(13, 9), "a"), m(2, oct(12, 9), "b")],
    );
    data.older = Some(m(3, oct(12, 8), "b"));
    let t = Timeline::new(data, oct(14, 12), utc);
    assert_eq!(ids(&t), [1, 2, 10]);
    assert_eq!(t.rows(&Expanded::new()).len(), 4);
    assert_eq!(t.span(ThisEdit, One(2), None), span(Some(then(3)), then(2)));
    assert_eq!(t.text(then(3)).map(|t| &**t), Some("b"));
    assert_eq!(t.restore(One(3)), None);
    // Its clock is held to Git's order too.
    let mut data = input(Vec::new(), vec![m(1, oct(12, 9), "a")]);
    data.older = Some(m(3, oct(13, 9), "c"));
    let t = Timeline::new(data, oct(14, 12), utc);
    assert_eq!(t.moment(3).map(|m| m.time), Some(oct(12, 9)));
    assert_eq!(t.span(ThisEdit, One(1), None), span(Some(then(3)), then(1)));
}

#[test]
fn comparing_two_rows() {
    let t = sample();
    // Older → newer whichever was picked first, and whatever the mode.
    for mode in [ThisEdit, SinceThen] {
        assert_eq!(
            t.span(mode, One(1), Some(One(5))),
            span(Some(then(5)), then(1))
        );
        assert_eq!(
            t.span(mode, One(5), Some(One(1))),
            span(Some(then(5)), then(1))
        );
    }
    // A day row stands for its last moment.
    assert_eq!(
        t.span(ThisEdit, Run(4), Some(One(6))),
        span(Some(then(6)), then(2))
    );
    assert_eq!(
        t.span(ThisEdit, Run(4), Some(Now)),
        span(Some(then(2)), At::Now)
    );
    assert_eq!(
        t.span(ThisEdit, One(5), Some(One(5))),
        t.span(ThisEdit, One(5), None)
    );
    let t = build(vec![
        m(1, oct(14, 9), "a"),
        lost(2, oct(13, 9)),
        m(3, oct(12, 9), "c"),
    ]);
    assert_eq!(
        t.span(ThisEdit, One(2), Some(One(1))),
        span(Some(then(3)), then(1))
    );
}

#[test]
fn the_rail_covers_what_the_span_holds() {
    let t = sample();
    // Rows: Now, 1, day, 5, 6.
    let shut = t.rows(&Expanded::new());
    assert_eq!(t.rail(&shut, ThisEdit, One(5), None), Some(3..4));
    assert_eq!(t.rail(&shut, SinceThen, One(5), None), Some(0..3));
    assert_eq!(t.rail(&shut, ThisEdit, Run(4), None), Some(2..3));
    assert_eq!(t.rail(&shut, SinceThen, Run(4), None), Some(0..2));
    assert_eq!(t.rail(&shut, ThisEdit, Now, None), Some(0..1));
    assert_eq!(t.rail(&shut, ThisEdit, One(6), None), Some(4..5));
    // A collapsed day partly covered, from a child inside it.
    assert_eq!(t.rail(&shut, SinceThen, One(3), None), Some(0..3));
    assert_eq!(t.rail(&shut, ThisEdit, One(3), None), Some(2..3));
    // Rows: Now, 1, day, 2, 3, 4, 5, 6.
    let rows = t.rows(&open(&t, Run(4)));
    assert_eq!(t.rail(&rows, ThisEdit, Run(4), None), Some(2..6));
    assert_eq!(t.rail(&rows, ThisEdit, One(2), None), Some(3..4));
    assert_eq!(t.rail(&rows, ThisEdit, One(3), None), Some(4..5));
    // The day row lies between covered rows.
    assert_eq!(t.rail(&rows, SinceThen, One(3), None), Some(0..4));
    // Comparing joins the two rows.
    assert_eq!(t.rail(&rows, ThisEdit, One(6), Some(One(2))), Some(3..8));
    assert_eq!(t.rail(&shut, ThisEdit, Run(4), Some(Now)), Some(0..3));
}

#[test]
fn the_rail_takes_unreadable_rows_the_diff_spans() {
    let t = build(vec![
        m(1, oct(14, 9), "a"),
        lost(2, oct(13, 9)),
        m(3, oct(12, 9), "c"),
    ]);
    let rows = t.rows(&Expanded::new());
    assert_eq!(t.rail(&rows, ThisEdit, One(1), None), Some(1..3));
}

#[test]
fn selection_holds_when_git_arrives() {
    let local = vec![
        m(1, oct(13, 15), "a"),
        m(2, oct(13, 14), "b"),
        m(3, oct(12, 9), "c"),
    ];
    let before = build(local.clone());
    let expanded = open(&before, Run(2));
    assert_eq!(before.opening(), Run(2));
    let after = Timeline::new(
        input(
            local,
            vec![
                m(20, oct(13, 16), "d"),
                m(21, oct(13, 13), "e"),
                m(22, oct(12, 8), "f"),
            ],
        ),
        oct(14, 12),
        utc,
    );
    let rows = after.rows(&expanded);
    // Still expanded, and each key finds its row.
    assert_eq!(rows.len(), 7);
    assert_eq!(after.find(&rows, Run(2)), Some(1));
    assert_eq!(after.find(&rows, One(1)), Some(3));
    assert_eq!(after.find(&rows, One(3)), Some(6));
    // A lone moment whose day gained others is revealed, or shown by its day row.
    let shut = after.rows(&Expanded::new());
    assert_eq!(after.find(&shut, One(3)), Some(2));
    let mut revealed = Expanded::new();
    after.reveal(&mut revealed, One(3));
    assert_eq!(after.find(&after.rows(&revealed), One(3)), Some(3));
}

#[test]
fn selection_holds_through_merging_and_splitting() {
    let local = vec![m(1, oct(13, 15), "a"), m(2, oct(13, 9), "b")];
    let t = Timeline::new(
        input(local, vec![named(9, oct(13, 12), "a")]),
        oct(14, 12),
        utc,
    );
    let rows = t.rows(&Expanded::new());
    // Moment 1 became the commit with its text, and the run split into ones.
    assert_eq!(t.find(&rows, One(1)), Some(1));
    assert_eq!(t.find(&rows, Run(2)), Some(2));
}

#[test]
fn expanding_collapsing_and_parents() {
    let t = sample();
    let mut expanded = Expanded::new();
    t.set_expanded(&mut expanded, One(1), true);
    t.set_expanded(&mut expanded, Now, true);
    assert!(expanded.is_empty());
    t.set_expanded(&mut expanded, Run(4), true);
    assert_eq!(t.rows(&expanded).len(), 8);
    assert_eq!(t.parent(One(2)), Some(Run(4)));
    assert_eq!(t.parent(One(1)), None);
    assert_eq!(t.parent(Run(4)), None);
    t.set_expanded(&mut expanded, One(2), false);
    assert!(expanded.is_empty());
    let shut = t.rows(&expanded);
    assert_eq!(t.find(&shut, One(2)), Some(2));
}

#[test]
fn captions() {
    let t = build(vec![
        m(1, at(2026, 10, 13, 23, 29), "one two three"),
        m(2, at(2026, 10, 12, 15, 32), "one"),
        lost(3, oct(11, 9)),
    ]);
    let caption = |key| t.caption(t.span(ThisEdit, key, None).unwrap());
    assert_eq!(
        caption(One(1)),
        "Oct 12, 3:32 PM → Oct 13, 11:29 PM · 3 words"
    );
    assert_eq!(caption(One(2)), "Nothing → Oct 12, 3:32 PM · 1 word");
    assert_eq!(caption(One(3)), "Nothing → Oct 11, 9:00 AM");
}

#[test]
fn restore_says_the_day_as_the_list_does_and_the_time_of_one_among_several() {
    let t = git(vec![
        m(1, oct(14, 9), "a"),
        m(2, oct(13, 21), "b"),
        m(3, oct(13, 15), "c"),
        named(4, at(2025, 10, 3, 17, 39), "d"),
    ]);
    let says = |key| t.restore_dates(key);
    assert_eq!(says(Key::Now), None);
    assert_eq!(
        says(Key::Run(1)),
        Some(("Today".into(), "Today, 9:00 AM".into()))
    );
    assert_eq!(
        says(Key::Run(3)),
        Some(("Yesterday".into(), "Yesterday, 9:00 PM".into()))
    );
    assert_eq!(
        says(Key::Moment(3)),
        Some(("Yesterday, 3:00 PM".into(), "Yesterday, 3:00 PM".into()))
    );
    assert_eq!(
        says(Key::Moment(4)),
        Some(("Oct 3, 2025".into(), "Oct 3, 2025, 5:39 PM".into()))
    );
}
