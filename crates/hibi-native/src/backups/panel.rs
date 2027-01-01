//! The Backups view of the sidebar, its message popover and the question about deletions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use hibi_theme::{Colors, metrics, type_scale};
use hibi_workspace::backup::{Blocker, Change, ChangeKind, Gone, LeftOut, Overview, Summary};
use rune::{Cx, El, ScrollSpec, TextStyle, Tx, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, Dialog, IconButton, Kit, Placement, Popover, TextInput};

use super::words::{self, Level, Line};
use super::{Known, split_button::split_button};
use crate::menus::{self, Target};
use crate::session::{Origin, State};
use crate::sidebar::{View, resize};
use crate::{SANS, UI, color, icons, ui};

const SPLIT: &str = "backup-split";
pub const FIELD: &str = "backup-message-field";

fn small() -> TextStyle {
    TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(18.0)
}

/// The countdown beside the view's title, such as `in 12 min`.
pub fn countdown(s: &State, root: &Path) -> Option<String> {
    let known = s.backups.known(root)?;
    let Some(Summary::Repository(overview)) = &known.summary else {
        return None;
    };
    if s.backups.running(root) || overview.blocker.is_some() || overview.gone.is_some() {
        return None;
    }
    Some(words::until(known.status.as_ref()))
}

/// What the title row holds at its right.
pub fn header(s: &State, theme: &Colors) -> Vec<El> {
    let Some(left) = super::root(s).and_then(|root| countdown(s, &root)) else {
        return Vec::new();
    };
    vec![
        text(ui::case(s.ui.prefs.lowercase_ui, left))
            .key("backup-countdown")
            // In line with the counts of the rows below, which sit further in than icons do.
            .pr(metrics::SPACE_1)
            .font(TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(14.0))
            .color(color(theme.muted))
            .pr(metrics::SPACE_2),
    ]
}

pub fn view(s: &State, theme: &Colors, k: &Kit) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    let body = col().key("backups").w_full().grow(1.0).min_h(0.0);
    let Some(root) = super::root(s) else {
        return body;
    };
    if !root.is_dir() {
        return body.child(plain(
            "backup-missing",
            "This folder isn’t there.",
            lower,
            k,
        ));
    }
    let empty = Known::default();
    let known = s.backups.known(&root).unwrap_or(&empty);
    match &known.summary {
        None => body.child(plain("backup-looking", "Looking…", lower, k)),
        Some(Summary::GitMissing) => {
            body.child(plain("backup-no-git", "Git isn’t installed.", lower, k))
        }
        Some(Summary::Unusable(why)) => body.child(line_row(
            &Line::danger(
                "backup-unusable",
                "Git can’t read this folder.",
                why.as_str(),
            ),
            lower,
            theme,
            k,
        )),
        Some(Summary::NotARepository) => body
            .child(plain(
                "backup-no-repository",
                "Not a Git repository yet.",
                lower,
                k,
            ))
            .child(
                row().px(metrics::SPACE_4).pt(metrics::SPACE_2).child(
                    Button::new(ui::case(lower, "Make one"))
                        .on_press(super::create_repository)
                        .build(k)
                        .key("backup-init"),
                ),
            )
            .children(
                known
                    .problem
                    .as_ref()
                    .map(|line| line_row(line, lower, theme, k)),
            ),
        Some(Summary::Repository(overview)) => {
            repository(s, &root, known, overview, body, theme, k)
        }
    }
}

fn plain(key: &'static str, label: &str, lower: bool, k: &Kit) -> El {
    text(ui::case(lower, label))
        .key(key)
        .w_full()
        .font(small())
        .color(k.c.text_muted)
        .px(metrics::SPACE_4)
        .py(metrics::SPACE_1)
        .wrap()
}

/// One state, in place: what it is, and under it why or what to do.
fn line_row(line: &Line, lower: bool, theme: &Colors, k: &Kit) -> El {
    let ink = match line.level {
        Level::Muted => color(theme.muted),
        Level::Warn => color(theme.status_warning),
        Level::Danger => color(theme.status_danger),
    };
    // What a program said is left as it said it.
    let quoted = matches!(
        line.key,
        "backup-failed" | "backup-problem" | "backup-unusable"
    );
    let detail = (!line.detail.is_empty()).then(|| {
        let detail = if quoted {
            line.detail.clone()
        } else {
            ui::case(lower, &*line.detail)
        };
        text(detail)
            .key(format!("{}-detail", line.key))
            .font(small())
            .color(k.c.text_muted)
            .wrap()
            .max_lines(3)
    });
    let mut out = col()
        .key(line.key)
        .role("status")
        .w_full()
        .px(metrics::SPACE_4)
        .pt(metrics::SPACE_2)
        .child(
            text(ui::case(lower, &*line.text))
                .font(small())
                .color(ink)
                .wrap(),
        )
        .children(detail);
    if !line.detail.is_empty() {
        out = out.help(line.detail.clone());
    }
    out
}

/// The lines under the button, the most pressing first.
fn lines(known: &Known, overview: &Overview, running: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    if let Some(blocker) = &overview.blocker {
        lines.extend(words::blocked(blocker));
    }
    if let Some(error) = &overview.error {
        lines.push(Line::danger(
            "backup-problem",
            "Couldn’t read what changed.",
            error.as_str(),
        ));
    }
    if running {
        return lines;
    }
    lines.extend(known.problem.clone());
    let wrong = known
        .status
        .as_ref()
        .and_then(|status| words::left_wrong(status, Some(overview)));
    match wrong {
        Some(wrong) if !lines.iter().any(|line| line.key == wrong.key) => lines.push(wrong),
        Some(_) => {}
        None => {
            if !lines.iter().any(|line| line.key == "backup-unpushed") {
                lines.extend(words::waiting(overview));
            }
        }
    }
    lines
}

/// Whether the icon of the view has something to show: trouble, while the view is closed.
pub fn attention(s: &State) -> Option<Level> {
    let root = super::root(s)?;
    if s.showing(View::Backups) {
        return None;
    }
    let known = s.backups.known(&root)?;
    let overview = match &known.summary {
        Some(Summary::Repository(overview)) => Some(&**overview),
        _ => None,
    };
    let wrong = known
        .status
        .as_ref()
        .and_then(|status| words::left_wrong(status, overview));
    let held = known
        .status
        .as_ref()
        .is_some_and(|status| status.reason.as_deref() == Some("held"));
    [known.problem.as_ref(), wrong.as_ref()]
        .into_iter()
        .flatten()
        .map(|line| line.level)
        .chain(held.then_some(Level::Warn))
        .filter(|&level| level != Level::Muted)
        .max_by_key(|&level| level == Level::Danger)
}

fn gone_words(gone: Gone) -> String {
    let what = if gone.notes { "notes" } else { "files" };
    format!("{} {what} are gone", words::number(gone.count))
}

fn repository(
    s: &State,
    root: &Path,
    known: &Known,
    overview: &Overview,
    mut body: El,
    theme: &Colors,
    k: &Kit,
) -> El {
    let lower = s.ui.prefs.lowercase_ui;
    let running = s.backups.running(root);
    let blocked = overview.blocker.is_some();
    let main = Button::new(ui::case(
        lower,
        if running {
            "Backing up…"
        } else {
            "Back up now"
        },
    ))
    .disabled(running || blocked)
    .on_press(super::back_up_now);
    let popover = s.backups.popover;
    let folder = root.to_owned();
    let more = IconButton::new(&icons::CHEVRON_DOWN)
        .label(ui::case(lower, "Back up with a message"))
        .disabled(blocked || (running && !popover))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.backups.popover = !s.backups.popover;
            if s.backups.popover {
                s.backups.known_mut(&folder);
                tx.focus_when_shown(FIELD, false);
            }
        });
    let more_open = popover.then_some(());
    let mut split = split_button(SPLIT, main, more, theme, k);
    if let Some(more) = split.children.last_mut() {
        let mut button = std::mem::replace(more, el())
            .key("backup-more")
            .help(ui::case(lower, "Back up with a message"));
        if more_open.is_some() {
            button = button.fill(k.c.pressed);
        }
        *more = button;
    }
    if let Some(main) = split.children.first_mut() {
        *main = std::mem::replace(main, el()).key("backup-now");
    }
    body = body.child(
        row()
            .w_full()
            .px(metrics::SPACE_3)
            .pt(metrics::SPACE_1)
            .pb(metrics::SPACE_1)
            .child(split),
    );

    for line in lines(known, overview, running) {
        body = body.child(line_row(&line, lower, theme, k));
        if line.key == "backup-identity" {
            let target = root.to_owned();
            body = body.child(
                row().px(metrics::SPACE_4).pt(metrics::SPACE_2).child(
                    Button::new(ui::case(lower, "Add them"))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            super::settings::open_identity(s, target.clone(), tx)
                        })
                        .build(k)
                        .key("backup-add-identity"),
                ),
            );
        }
    }
    if let Some(gone) = overview.gone.filter(|_| !running) {
        body = body.child(
            col()
                .key("backup-gone")
                .role("status")
                .w_full()
                .px(metrics::SPACE_4)
                .pt(metrics::SPACE_2)
                .gap(metrics::SPACE_2)
                .items_start()
                .child(
                    text(ui::case(
                        lower,
                        format!("{}. Back up anyway?", gone_words(gone)),
                    ))
                    .w_full()
                    .font(small())
                    .color(color(theme.status_warning))
                    .wrap(),
                )
                .child(
                    Button::new(ui::case(lower, "Back up anyway"))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            super::back_up_gone(s, gone.count, tx)
                        })
                        .build(k)
                        .key("backup-anyway"),
                ),
        );
    }

    let rows = rows(s, root, overview);
    let count = rows.len();
    // The files left out are listed, but aren't part of the backup.
    let total = overview.total - overview.left_out + rows.iter().filter(|row| row.unsaved).count();
    let since = overview.last.as_ref().map(|last| words::when(last.time));
    let heading = match (total, &since) {
        // Nothing was looked at, so nothing is claimed.
        (0, _) if overview.blocker == Some(Blocker::Conflicted) || overview.error.is_some() => None,
        (0, _) => Some("Nothing to back up".to_owned()),
        (total, Some(since)) => Some(format!("{} changed since {since}", words::number(total))),
        (total, None) => Some(format!("{} to back up", words::number(total))),
    };
    body = body.children(heading.map(|heading| {
        text(ui::case(lower, heading))
            .key("backup-heading")
            .w_full()
            .font(small())
            .color(color(theme.muted))
            .px(metrics::SPACE_4)
            .pt(metrics::SPACE_3)
            .pb(metrics::SPACE_1)
            .truncate()
    }));
    if count > 0 {
        let listed = rows.iter().filter(|row| !row.unsaved).count();
        let more = overview.total.saturating_sub(listed);
        body = body.child(list(rows, more, lower, theme, k));
    }
    body.children(footer(s, root, overview, theme, k))
}

/// `✓ pushed 8:44 PM · via SSH` once everything committed is where it should be, and the way
/// to connect while there is nowhere to push to.
fn footer(s: &State, root: &Path, overview: &Overview, theme: &Colors, k: &Kit) -> Option<El> {
    let lower = s.ui.prefs.lowercase_ui;
    let at = overview.last.as_ref().map(|last| words::when(last.time));
    let (label, check) = match (&overview.upstream, &at) {
        (None, Some(at)) => (format!("Saved on this Mac only, {at}"), true),
        (None, None) => ("Saved on this Mac only".to_owned(), false),
        (Some(_), Some(at)) if overview.unpushed == Some(0) => (format!("Pushed {at}"), true),
        _ => (String::new(), false),
    };
    let via = overview
        .upstream
        .as_ref()
        .and(overview.link.to.as_ref())
        .and_then(|(name, how)| Some((name.clone(), super::connect::via(*how)?)));
    if label.is_empty() && via.is_none() {
        return None;
    }
    let target = root.to_path_buf();
    let via = via.map(|(name, how)| {
        let open = target.clone();
        let words = ui::case(lower, format!("via {how}"));
        text(if label.is_empty() {
            words.clone()
        } else {
            format!("· {words}")
        })
        .key("backup-via")
        .role("button")
        .focusable(true)
        .help(name.clone())
        .description(name)
        .font(small())
        .color(color(theme.muted))
        .shrink_by(0.0)
        .on_press(move |s: &mut State, tx: &mut Tx| super::connect::show(s, open.clone(), tx))
    });
    let line = row()
        .w_full()
        .gap(metrics::SPACE_1)
        .center_y()
        .children(check.then(|| {
            icon(&icons::CHECK, 12.0)
                .color(color(theme.muted))
                .a11y_hidden()
        }))
        .children((!label.is_empty()).then(|| {
            text(ui::case(lower, label.clone()))
                .font(small())
                .color(color(theme.muted))
                .truncate()
                .shrink()
                .min_w(0.0)
        }))
        .children(via);
    let connect = overview.upstream.is_none().then(|| {
        row().child(
            Button::new(ui::case(lower, "Connect to a remote…"))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    super::connect::open(s, target.clone(), tx)
                })
                .build(k)
                .key("backup-connect"),
        )
    });
    Some(
        col()
            .key("backup-footer")
            .w_full()
            .px(metrics::SPACE_4)
            .py(metrics::SPACE_2)
            .gap(metrics::SPACE_2)
            .child(line)
            .children(connect),
    )
}

/// A row of the list.
struct Item {
    /// From the workspace folder.
    path: String,
    name: String,
    /// Where it is, when another has its name.
    folder: Option<String>,
    note: String,
    help: String,
    opens: bool,
    secret: bool,
    /// Edited and not yet written, so Git hasn't seen it.
    unsaved: bool,
}

fn what(change: &Change) -> (String, String) {
    if let Some(why) = change.left_out {
        let why = match why {
            LeftOut::TooLarge => "Too large to back up (over 100 MB).",
            LeftOut::Secret => "Looks like a secret, such as a password or key.",
            LeftOut::Repository => "An embedded repository, which isn’t entered.",
            LeftOut::Unreadable => "Hibi isn’t allowed to read it.",
            LeftOut::NameClash => {
                "Another name differs only in case, which this disk can’t keep apart."
            }
        };
        return ("left out".to_owned(), why.to_owned());
    }
    let note = match (change.kind, change.lines) {
        (ChangeKind::New, _) => "new".to_owned(),
        (ChangeKind::Deleted, _) => "deleted".to_owned(),
        (ChangeKind::Renamed, _) => "renamed".to_owned(),
        (ChangeKind::Changed, Some((added, removed))) => match (added, removed) {
            (0, 0) => "changed".to_owned(),
            (added, 0) => format!("+{}", words::number(added as usize)),
            (0, removed) => format!("−{}", words::number(removed as usize)),
            (added, removed) => format!(
                "+{} −{}",
                words::number(added as usize),
                words::number(removed as usize)
            ),
        },
        (ChangeKind::Changed, None) => "changed".to_owned(),
    };
    let help = match (change.kind, &change.old_path) {
        (ChangeKind::Deleted, _) => "Deleted. Earlier backups keep it.".to_owned(),
        (ChangeKind::Renamed, Some(old)) => format!("Renamed from {old}"),
        _ if change.tracked_secret => {
            "Looks like a password or key, and is already backed up.".to_owned()
        }
        _ => String::new(),
    };
    (note, help)
}

/// What the next backup holds, with notes edited and not yet saved.
fn rows(s: &State, root: &Path, overview: &Overview) -> Vec<Item> {
    let hide_md = s.ui.prefs.hide_md_extensions;
    let name = |path: &str| {
        let trimmed = path.trim_end_matches('/');
        let leaf = trimmed.rsplit('/').next().unwrap_or(trimmed);
        ui::display_name(leaf, hide_md).to_owned()
    };
    let mut rows: Vec<Item> = overview
        .changes
        .iter()
        .map(|change| {
            let (note, help) = what(change);
            Item {
                path: change.path.clone(),
                name: name(&change.path),
                folder: None,
                note,
                help,
                opens: change.kind != ChangeKind::Deleted && !change.path.ends_with('/'),
                secret: change.left_out == Some(LeftOut::Secret),
                unsaved: false,
            }
        })
        .collect();
    let unsaved: Vec<String> = s
        .notes
        .iter()
        .filter_map(|note| match &note.origin {
            Origin::File(path) if note.changed() => crate::workspace::relative(root, path),
            _ => None,
        })
        .filter(|path| !overview.changes.iter().any(|change| change.path == *path))
        .collect();
    rows.extend(unsaved.into_iter().map(|path| Item {
        name: name(&path),
        path,
        folder: None,
        note: "changed".to_owned(),
        help: "Not saved yet.".to_owned(),
        opens: true,
        secret: false,
        unsaved: true,
    }));
    let mut names: HashMap<&str, usize> = HashMap::new();
    for row in &rows {
        *names.entry(&row.name).or_default() += 1;
    }
    let repeated: Vec<bool> = rows
        .iter()
        .map(|row| names[row.name.as_str()] > 1)
        .collect();
    for (row, repeated) in rows.iter_mut().zip(repeated) {
        let folder = row.path.trim_end_matches('/').rsplit_once('/');
        row.folder = folder
            // A name that is only a number, as a daily note's is, says nothing by itself.
            .filter(|_| repeated || row.name.bytes().all(|b| b.is_ascii_digit()))
            .map(|(folder, _)| folder.to_owned());
    }
    rows
}

fn list(rows: Vec<Item>, more: usize, lower: bool, theme: &Colors, k: &Kit) -> El {
    let rows = Rc::new(rows);
    let count = rows.len() + usize::from(more > 0);
    let keys = rows.clone();
    let (theme, hover, pressed) = (*theme, k.c.hover, k.c.pressed);
    let items = col().key("backup-rows").w_full().virtual_rows(
        count,
        metrics::SIDEBAR_ROW_HEIGHT,
        move |_: &State, at| {
            keys.get(at)
                .map_or_else(
                    || "backup-more-rows".to_owned(),
                    |row| format!("backup-row:{}", row.path),
                )
                .into()
        },
        move |_: &State, at| {
            let base = row()
                .w_full()
                .h(metrics::SIDEBAR_ROW_HEIGHT)
                .pl(metrics::SPACE_4)
                .pr(metrics::SPACE_3)
                .gap(metrics::SPACE_2)
                .center_y();
            let Some(item) = rows.get(at) else {
                let label = format!("and {} more", words::number(more));
                return base.child(
                    text(ui::case(lower, label))
                        .font(small())
                        .color(color(theme.muted)),
                );
            };
            let ink = if item.opens { theme.ink } else { theme.muted };
            let folder = item.folder.as_ref().map(|folder| {
                let end = folder.len();
                ui::path(text(folder.clone()).font(UI), 0..end, &theme)
                    .truncate()
                    .shrink_by(3.0)
                    .min_w(0.0)
            });
            let mut help = item.path.clone();
            if !item.help.is_empty() {
                help = format!("{help}\n{}", ui::case(lower, &*item.help));
            }
            let mut out = base
                .label(format!("{}, {}", item.name, item.note))
                .help(help)
                .child(
                    text(item.name.clone())
                        .font(UI)
                        .color(color(ink))
                        .truncate()
                        .shrink()
                        .min_w(0.0),
                )
                .children(folder)
                .child(spacer())
                .child(
                    text(ui::case(lower, &*item.note))
                        .font(TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(14.0))
                        .color(color(theme.muted))
                        .shrink_by(0.0),
                );
            let path = item.path.clone();
            if item.opens {
                out = out
                    .role("button")
                    .focusable(true)
                    .hover(hover)
                    .press_fill(pressed)
                    .on_press(move |s: &mut State, tx: &mut Tx| open(s, &path, tx));
            } else {
                out = out.role("listitem");
            }
            if item.secret {
                let path = item.path.clone();
                out = out.on_secondary_press(move |s: &mut State, at, _: &mut Tx| {
                    menus::open(s, Target::BackupSecret(path.clone()), at);
                });
            }
            out
        },
    );
    col()
        .key("backup-list")
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(items)
}

/// A note opens on what changed in it since its last backup, which is this change. Another file opens as it
/// does in the tree.
fn open(s: &mut State, path: &str, tx: &mut Tx) {
    let Some(ws) = &s.workspace else { return };
    if !ws.root.join(path).is_file() {
        return;
    }
    if hibi_workspace::is_document_name(path) {
        crate::history::show_since_backup(s, path, tx);
    } else {
        s.open_workspace_file(path, tx);
    }
}

fn submit(s: &mut State, tx: &mut Tx) {
    s.backups.popover = false;
    super::back_up_now(s, tx);
}

/// The message popover under the split button, and the question about deletions.
pub fn overlay(s: &State, cx: &Cx<State>, k: &Kit, overlays: &mut Vec<El>) {
    let lower = s.ui.prefs.lowercase_ui;
    if let Some((root, count)) = &s.backups.confirm {
        confirm(s, root, *count, k, overlays);
        return;
    }
    if !s.backups.popover || !s.showing(View::Backups) {
        return;
    }
    let Some(root) = super::root(s) else { return };
    let Some(known) = s.backups.known(&root) else {
        return;
    };
    let width = resize::width(s, cx, resize::Side::Left) - 2.0 * metrics::SPACE_3;
    let field = TextInput::new(&known.message)
        .label(ui::case(lower, "Backup message"))
        .placeholder(ui::case(lower, "Message (optional)"))
        .width(None)
        .on_edit(rune::edit_access(move |s: &mut State| {
            &mut s.backups.known_mut(&root).message
        }))
        .on_submit(submit)
        .build(k)
        .key(FIELD);
    Popover::new("backup-message")
        .anchor_key(SPLIT)
        .label(ui::case(lower, "Back up with a message"))
        .placement(Placement::BottomEnd)
        .width(width)
        .padding(metrics::SPACE_2)
        .exclude_dismiss_keys(["backup-more"])
        .close_on_escape(true)
        .child(field)
        .open(true)
        .on_close(|s: &mut State| s.backups.popover = false)
        .build_overlay(k, overlays);
}

fn confirm(s: &State, root: &PathBuf, count: usize, k: &Kit, overlays: &mut Vec<El>) {
    let lower = s.ui.prefs.lowercase_ui;
    let notes = match s
        .backups
        .known(root)
        .and_then(|known| known.summary.as_ref())
    {
        Some(Summary::Repository(overview)) => overview.gone.is_none_or(|gone| gone.notes),
        _ => true,
    };
    let dismiss = |s: &mut State, _: &mut Tx| s.backups.confirm = None;
    let actions = row()
        .w_full()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_2)
        .justify_end()
        .child(
            Button::new(ui::case(lower, "Cancel"))
                .on_press(dismiss)
                .build(k)
                .key("backup-cancel"),
        )
        .child(
            Button::new(ui::case(lower, "Back up anyway"))
                .variant(ButtonVariant::Contrast)
                .on_press(move |s: &mut State, tx: &mut Tx| super::back_up_gone(s, count, tx))
                .build(k)
                .key("backup-confirm"),
        );
    let title = ui::case(lower, gone_words(Gone { count, notes }));
    Dialog::alert("backup-gone-confirm", title)
        .description(ui::case(
            lower,
            "Back up anyway? Earlier backups still have them.",
        ))
        .open(true)
        .width(380.0)
        .fit()
        .close_button(false)
        .on_close_tx(dismiss)
        .child(actions)
        .build(k, overlays);
}
