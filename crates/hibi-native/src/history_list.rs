//! The list beside History's preview: what each row says, which rows a filter keeps, and how
//! they are drawn. The timeline's own rows come from [`Timeline`]; the undo tree keeps its own.
//!
//! A row is one line. What it leaves out is in its tooltip and in its accessibility label.

use std::collections::HashMap;
use std::ops::Range;

use hibi_theme::{Colors, metrics};
use rune::{Color, El, TextStyle, Tx, col, el, icon, row, text};

use crate::history::{Hit, Target, items, pick, pick_second, set_open};
use crate::history_points as points;
use crate::history_timeline::{At, Key, Moment, Row, RowKind, Timeline};
use crate::palette::{marked, selection};
use crate::sidebar::search::{fold, match_range};
use crate::undo_tree::Tree;
use crate::{State, UI, color, icons, peek, ui};

pub const LIST: &str = "history-entries";
pub const ROW_HEIGHT: f32 = 30.0;
/// The space beside the rows, where the rail runs at the left.
const INSET: f32 = 6.0;
/// The room a chevron takes, also on rows without one, so their labels line up.
const GUTTER: f32 = 18.0;
/// How much further in each level sits.
const INDENT: f32 = 14.0;

pub struct Item {
    pub key: Key<Target>,
    title: String,
    /// At the right: a count, a time, a date or a reason.
    meta: String,
    /// What the row leaves out, a line each.
    tip: String,
    /// The row's accessibility label: what it shows and what its tooltip says.
    label: String,
    /// Depth, from 1: a day's children and undo branches sit further in.
    pub level: usize,
    /// Whether a day row is open. `None` for a row that can't open.
    pub open: Option<bool>,
    /// A named moment, Now or the current undo step.
    strong: bool,
    /// The phrase appeared or vanished here, which `meta` says in its color.
    hit: Option<Hit>,
    /// Whether it keeps room for a chevron, as the timeline's rows do.
    gutter: bool,
}

impl Item {
    fn new(
        key: Key<Target>,
        title: String,
        meta: String,
        lines: impl IntoIterator<Item = String>,
    ) -> Self {
        let lines: Vec<String> = lines.into_iter().filter(|line| !line.is_empty()).collect();
        let said = lines
            .iter()
            .map(String::as_str)
            .filter(|&line| line != title);
        Self {
            label: joined([title.as_str(), meta.as_str()].into_iter().chain(said)),
            tip: lines.join("\n"),
            key,
            title,
            meta,
            level: 1,
            open: None,
            strong: false,
            gutter: false,
            hit: None,
        }
    }
}

/// The element key of the row for `key`.
pub fn element_key(key: Key<Target>) -> String {
    let name = |target| match target {
        Target::Step(step) => format!("step-{}", step.map_or(-1, |i| i as isize)),
        Target::Point(step) => format!("point-{}", step.map_or(-1, |i| i as isize)),
        Target::Version(at) => format!("version-{at}"),
        Target::Git(at) => format!("git-{at}"),
    };
    match key {
        Key::Now => "history-now".to_owned(),
        Key::Run(anchor) => format!("history-day-{}", name(anchor)),
        Key::Moment(target) => format!("history-{}", name(target)),
    }
}

fn joined<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn reason(moment: &Moment<Target>, lower: bool) -> String {
    ui::case(lower, moment.reason.map_or("", points::Reason::label))
}

/// What a moment's tooltip says: when, by whom or why, and a commit's own message.
fn moment_lines(timeline: &Timeline<Target>, moment: &Moment<Target>, lower: bool) -> [String; 3] {
    let details = match moment.id {
        Target::Version(_) => ui::case(lower, &moment.details),
        _ => moment.details.clone(),
    };
    let why = reason(moment, lower);
    [
        ui::case(lower, timeline.full_date(moment.id)),
        joined([why.as_str(), details.as_str()]),
        moment.title.clone(),
    ]
}

/// The timeline's rows as the list shows them. `lower` is the lowercase interface setting,
/// which leaves messages, authors and paths as they were written.
pub fn rows(timeline: &Timeline<Target>, rows: &[Row<Target>], lower: bool) -> Vec<Item> {
    rows.iter()
        .map(|row| {
            let title = match row.kind {
                RowKind::Named => row.label.clone(),
                _ => ui::case(lower, &row.label),
            };
            let meta = ui::case(lower, &row.detail);
            let lines: Vec<String> = match row.key {
                Key::Now => Vec::new(),
                Key::Moment(id) => timeline
                    .moment(id)
                    .map(|m| moment_lines(timeline, m, lower).into())
                    .unwrap_or_default(),
                Key::Run(_) => timeline
                    .day_span(row.key)
                    .map(|(day, hours)| {
                        let hours = joined([meta.as_str(), ui::case(lower, hours).as_str()]);
                        vec![ui::case(lower, day), hours]
                    })
                    .unwrap_or_default(),
            };
            let mut item = Item::new(row.key, title, meta, lines);
            item.level = if row.kind == RowKind::Child { 2 } else { 1 };
            item.open = match row.kind {
                RowKind::Day { expanded, .. } => Some(expanded),
                _ => None,
            };
            item.strong = matches!(row.kind, RowKind::Named | RowKind::Now);
            item.gutter = true;
            item
        })
        .collect()
}

fn words(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_owned).collect()
}

/// Whether every word of the filter is in one of `fields`.
fn matching(words: &[String], fields: &[&str], lower: &mut String) -> bool {
    words.iter().all(|word| {
        fields
            .iter()
            .any(|field| match_range(field, word, lower).is_some())
    })
}

/// The moments matching `query`, as a flat list: no day rows, each with its date and time.
/// A moment matches by what its row and tooltip say, or because `hits` has the phrase
/// appearing or vanishing in it. Now is listed for the latter only.
pub fn matches(
    timeline: &Timeline<Target>,
    query: &str,
    hits: &HashMap<At<Target>, Hit>,
    lower_ui: bool,
) -> Vec<Item> {
    let words = words(query);
    let mut lower = String::new();
    let said = |hit: Hit| ui::case(lower_ui, hit.label());
    let now = hits.get(&At::Now).map(|&hit| {
        let mut item = Item::new(Key::Now, ui::case(lower_ui, "Now"), said(hit), []);
        item.strong = true;
        item.hit = Some(hit);
        item
    });
    let moments = timeline.moments().filter_map(|moment| {
        let stamp = timeline.stamp(At::Moment(moment.id));
        let why = reason(moment, lower_ui);
        let (title, meta) = if moment.named {
            (moment.title.clone(), ui::case(lower_ui, &stamp))
        } else {
            (ui::case(lower_ui, &stamp), why.clone())
        };
        let hit = hits.get(&At::Moment(moment.id)).copied();
        if hit.is_none() {
            let numbers = points::date_time(moment.time);
            let fields = [
                &moment.title,
                &why,
                &moment.details,
                &moment.search,
                &stamp,
                &numbers,
            ]
            .map(String::as_str);
            if !matching(&words, &fields, &mut lower) {
                return None;
            }
        }
        let mut lines = moment_lines(timeline, moment, lower_ui).to_vec();
        // The date a named row gives up for what happened to the phrase is in its tooltip.
        let meta = hit.map_or(meta, said);
        lines.retain(|line| !line.is_empty());
        let mut item = Item::new(Key::Moment(moment.id), title, meta, lines);
        item.strong = moment.named;
        item.hit = hit;
        Some(item)
    });
    now.into_iter().chain(moments).collect()
}

/// The undo tree, oldest first. A step undo replaced sits one level in, under the step it left
/// from.
pub fn steps(tree: &Tree, now: u64, lower: bool) -> Vec<Item> {
    if tree.steps.is_empty() {
        return Vec::new();
    }
    let children = points::children(tree);
    let item = |step: Option<usize>, title: String, time: String, level| {
        let current = step == tree.current;
        let meta = if current {
            ui::case(lower, "Current")
        } else {
            time.clone()
        };
        let mut item = Item::new(
            Key::Moment(Target::Step(step)),
            title,
            meta,
            [time, String::new()],
        );
        // The row's one line cuts a long summary short.
        item.tip = joined([item.title.as_str(), item.tip.as_str()]).replace(" · ", "\n");
        item.level = level;
        item.strong = current;
        item
    };
    let oldest = ui::case(lower, points::Reason::Oldest.label());
    let mut items = vec![item(None, oldest, String::new(), 1)];
    // Depth first without recursion: a line of steps can be long.
    let top = &children[0];
    let mut walk: Vec<(usize, usize)> = top
        .iter()
        .rev()
        .map(|&i| (i, if Some(&i) == top.last() { 2 } else { 3 }))
        .collect();
    while let Some((i, level)) = walk.pop() {
        let step = &tree.steps[i];
        items.push(item(
            Some(i),
            points::summary(tree, step.parent, Some(i)),
            points::step_time(step.time, now),
            level,
        ));
        let next = &children[i + 1];
        walk.extend(next.iter().rev().map(|&child| {
            let branch = usize::from(Some(&child) != next.last());
            (child, level + branch)
        }));
    }
    items
}

/// The undo steps matching `query`.
pub fn filter_steps(mut items: Vec<Item>, query: &str) -> Vec<Item> {
    let words = words(query);
    let mut lower = String::new();
    items.retain(|item| {
        let fields = [&item.title, &item.meta, &item.tip].map(String::as_str);
        matching(&words, &fields, &mut lower)
    });
    items
}

fn marks(text: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut lower = String::new();
    let mut found: Vec<Range<usize>> = words
        .iter()
        .filter_map(|word| match_range(text, word, &mut lower))
        .collect();
    found.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in found {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// What every row of one drawing of the list shares.
#[derive(Clone)]
struct Look {
    selected: Option<Key<Target>>,
    second: Option<Key<Target>>,
    words: Vec<String>,
    theme: Colors,
    hover: Color,
    /// The chevron's name, to open a day or to close it.
    chevrons: [String; 2],
    /// The line of a tooltip that tells of comparing two.
    compare: String,
}

fn chevron(item: &Item, open: bool, look: &Look) -> El {
    let key = item.key;
    let name = look.chevrons[usize::from(open)].clone();
    let glyph = if open {
        &icons::CHEVRON_DOWN
    } else {
        &icons::CHEVRON_RIGHT
    };
    row()
        .key(element_key(key).replacen("history-day-", "history-chevron-", 1))
        .role("button")
        .label(name.clone())
        .help(name)
        .size(GUTTER, GUTTER)
        .center()
        .radius(metrics::RADIUS_CONTROL)
        .hover(look.hover)
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut State, tx: &mut Tx| set_open(s, key, !open, tx))
        .child(
            icon(glyph, metrics::ICON_SIZE - 2.0)
                .color(color(look.theme.muted))
                .a11y_hidden(),
        )
}

fn item_row(item: &Item, look: &Look) -> El {
    let theme = &look.theme;
    let (ink, muted, accent) = (color(theme.ink), color(theme.muted), color(theme.accent));
    let title_style = TextStyle {
        weight: if item.strong { 500.0 } else { 400.0 },
        ..UI
    }
    .lh(18.0);
    let indent = (item.level.saturating_sub(1)).min(8) as f32 * INDENT;
    let key = item.key;
    let mut line = row()
        .key(element_key(key))
        .role("option")
        .label(item.label.clone())
        .a11y_selected(look.selected == Some(key) || look.second == Some(key))
        .w_full()
        .h(ROW_HEIGHT)
        .pl(if item.gutter { 2.0 } else { 10.0 } + indent)
        .pr(8.0)
        .gap(metrics::SPACE_1)
        .center_y()
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if tx.mods().shift {
                pick_second(s, key, Some(tx));
            } else {
                pick(s, key, Some(tx));
            }
        });
    if !item.tip.is_empty() {
        // Only the timeline's rows can be compared two at a time.
        let compare = item.gutter.then(|| format!("\n{}", look.compare));
        line = line.help(format!("{}{}", item.tip, compare.unwrap_or_default()));
    }
    if let Some(open) = item.open {
        line = line.expanded(open).child(chevron(item, open, look));
    } else if item.gutter {
        line = line.child(el().w(GUTTER));
    }
    line = line.child(
        marked(
            &item.title,
            &marks(&item.title, &look.words),
            title_style,
            ink,
            accent,
        )
        .grow(1.0)
        .min_w(0.0),
    );
    if !item.meta.is_empty() {
        let tone = match item.hit {
            Some(Hit::Added) => color(theme.status_success),
            Some(Hit::Removed) => color(theme.status_danger),
            None => muted,
        };
        line = line.child(text(item.meta.clone()).font(peek::small()).color(tone));
    }
    line
}

/// What the list draws beside its rows.
pub struct Shown<'a> {
    pub selected: Option<Key<Target>>,
    /// The other row compared with it.
    pub second: Option<Key<Target>>,
    /// The rows the rail runs beside.
    pub rail: Option<Range<usize>>,
    pub query: &'a str,
    pub lower: bool,
    pub hover: Color,
}

/// The list's rows, built only where they can be seen, over one selection highlight and one
/// rail that glide between them.
pub fn view(items_shown: &[Item], shown: Shown, theme: &Colors) -> [Option<El>; 4] {
    let top = |at: usize| metrics::MENU_PADDING + at as f32 * ROW_HEIGHT;
    let filled = |key: Option<Key<Target>>| {
        let at = items_shown.iter().position(|item| Some(item.key) == key)?;
        Some(selection(top(at), ROW_HEIGHT, theme).pin(
            Some(INSET),
            Some(top(at)),
            Some(INSET),
            None,
        ))
    };
    // Comparing two, both rows are filled, as a group of selected tabs is.
    let highlight = filled(shown.selected);
    let other = filled(shown.second).map(|el| el.key("history-selection-second"));
    let rail = shown.rail.map(|rows| {
        el().key("history-rail")
            .pin(Some(0.0), Some(top(rows.start)), None, None)
            .size(3.0, rows.len() as f32 * ROW_HEIGHT)
            .radius(1.5)
            .fill(color(theme.accent))
            .frame_motion(ui::glide())
            .a11y_hidden()
            .inert()
    });
    let look = Look {
        compare: ui::case(shown.lower, "⇧-click to compare with the selected row"),
        selected: shown.selected,
        second: shown.second,
        words: words(shown.query),
        theme: *theme,
        hover: shown.hover,
        chevrons: ["Expand day", "Collapse day"].map(|name| ui::case(shown.lower, name)),
    };
    let rows = col().key("history-rows").w_full().px(INSET).virtual_rows(
        items_shown.len(),
        ROW_HEIGHT,
        |s: &State, at| {
            let key = items(s).get(at).map(|item| element_key(item.key));
            key.unwrap_or_default().into()
        },
        move |s: &State, at| {
            items(s)
                .get(at)
                .map_or_else(el, |item| item_row(item, &look))
        },
    );
    [highlight, other, rail, Some(rows)]
}
