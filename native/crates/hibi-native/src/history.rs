//! Local, path-scoped snapshots of saved documents.
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hibi_theme::{Colors, metrics};
use rune::{El, ScrollSpec, Span, TextEdit, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, shell::SidebarRow};
use sha2::{Digest, Sha256};

use crate::{State, UI, color, editing, session::Origin};

const LIMIT: usize = 100;
const MAX_TOTAL: u64 = 64 * 1024 * 1024;
const MAX_COPY: u64 = 2 * 1024 * 1024;
const GAP_MS: u128 = 180_000;

#[derive(Default)]
pub struct History {
    pub folder: Option<PathBuf>,
    panel: Option<Panel>,
}

struct Panel {
    note: usize,
    versions: Vec<Version>,
    steps: Option<Steps>,
    chosen: Option<(usize, String)>,
    error: Option<String>,
}

struct Steps {
    snapshot: TextEdit,
    undo: usize,
    redo: usize,
    chosen: Option<(isize, String)>,
}

struct Version {
    path: PathBuf,
    time: u128,
    automatic: bool,
    size: u64,
}

fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn entries(dir: &Path) -> io::Result<Vec<Version>> {
    let mut versions = Vec::new();
    let files = match fs::read_dir(dir) {
        Ok(files) => files,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(versions),
        Err(err) => return Err(err),
    };
    for file in files {
        let file = file?;
        let name = file.file_name();
        let Some((time, kind)) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".txt"))
            .and_then(|n| n.split_once('-'))
        else {
            continue;
        };
        let Ok(time) = time.parse() else { continue };
        if !matches!(kind, "auto" | "manual") || !file.file_type()?.is_file() {
            continue;
        }
        versions.push(Version {
            path: file.path(),
            time,
            automatic: kind == "auto",
            size: file.metadata()?.len(),
        });
    }
    versions.sort_by(|a, b| b.time.cmp(&a.time));
    Ok(versions)
}

fn read(version: &Version) -> io::Result<String> {
    let mut source = String::new();
    fs::File::open(&version.path)?
        .take(MAX_COPY + 1)
        .read_to_string(&mut source)?;
    if source.len() as u64 > MAX_COPY {
        return Err(io::Error::other("This copy is larger than 2 MiB."));
    }
    Ok(source)
}

impl History {
    fn directory(&self, path: &Path) -> Option<PathBuf> {
        let key = Sha256::digest(path.as_os_str().as_encoded_bytes());
        Some(self.folder.as_ref()?.join(format!("{key:x}")))
    }

    pub fn save_undo(&self, path: &Path, edit: &TextEdit, enabled: bool) -> io::Result<()> {
        self.directory(path)
            .map_or(Ok(()), |dir| crate::undo_history::save(&dir, edit, enabled))
    }

    pub fn load_undo(&self, path: &Path, edit: &mut TextEdit) {
        if let Some(dir) = self.directory(path) {
            crate::undo_history::load(&dir, edit);
        }
    }

    pub fn open(&self) -> bool {
        self.panel.is_some()
    }

    /// Keeps a moved file's saved versions and undo with it.
    pub fn relocate(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (Some(old), Some(new)) = (self.directory(from), self.directory(to)) else {
            return Ok(());
        };
        if !old.is_dir() {
            return Ok(());
        }
        if !new.exists() {
            return fs::rename(old, new);
        }
        // Versions of an earlier file at this path stay beside the moved ones.
        for entry in fs::read_dir(&old)? {
            let entry = entry?;
            fs::rename(entry.path(), new.join(entry.file_name()))?;
        }
        fs::remove_dir(old)
    }

    /// Record the old bytes before replacing a file.
    pub fn before(&self, path: &Path, source: &str) -> io::Result<()> {
        self.keep(path, source, true, true)
    }

    pub fn after(&self, path: &Path, source: &str, automatic: bool) -> io::Result<()> {
        self.keep(path, source, automatic, false)
    }

    fn keep(&self, path: &Path, source: &str, automatic: bool, before: bool) -> io::Result<()> {
        let Some(dir) = self.directory(path) else {
            return Ok(());
        };
        if source.len() as u64 > MAX_COPY {
            return Ok(());
        }
        let mut versions = entries(&dir)?;
        let time = now();
        if let Some(last) = versions.first() {
            if last.size == source.len() as u64 && read(last)? == source {
                // A manual save promotes a matching autosave so it survives automatic pruning.
                if !automatic && last.automatic {
                    fs::rename(&last.path, dir.join(format!("{}-manual.txt", last.time)))?;
                }
                return Ok(());
            }
            if !before && automatic && time.saturating_sub(last.time) < GAP_MS {
                return Ok(());
            }
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        let time = versions.first().map_or(time, |v| time.max(v.time + 1));
        let kind = if automatic { "auto" } else { "manual" };
        hibi_workspace::write_atomic(&dir.join(format!("{time}-{kind}.txt")), source)?;
        let mut intervals = HashSet::new();
        if automatic {
            intervals.insert(interval(time, time));
        }
        let mut i = 0;
        while i < versions.len() {
            let version = &versions[i];
            if version.automatic && !intervals.insert(interval(time, version.time)) {
                fs::remove_file(&version.path)?;
                versions.remove(i);
            } else {
                i += 1;
            }
        }
        let mut size = versions.iter().map(|v| v.size).sum::<u64>() + source.len() as u64;
        while versions.len() >= LIMIT || size > MAX_TOTAL {
            let old = versions
                .iter()
                .rposition(|v| v.automatic)
                .unwrap_or(versions.len() - 1);
            let old = versions.remove(old);
            fs::remove_file(old.path)?;
            size -= old.size;
        }
        Ok(())
    }
}

fn interval(now: u128, time: u128) -> (u128, u128) {
    const HOUR: u128 = 60 * 60 * 1000;
    const DAY: u128 = 24 * HOUR;
    let age = now.saturating_sub(time);
    let width = if age >= 7 * DAY {
        DAY
    } else if age >= DAY {
        HOUR
    } else {
        GAP_MS
    };
    (width, time / width)
}

fn steps(s: &mut State, _: &mut Tx) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    let edit = &s.notes[panel.note].edit;
    let (undo, redo) = edit.history_len();
    panel.steps = Some(Steps {
        snapshot: edit.clone(),
        undo,
        redo,
        chosen: None,
    });
}

fn points(s: &mut State, _: &mut Tx) {
    if let Some(panel) = &mut s.history.panel {
        panel.steps = None;
    }
}

fn move_steps(edit: &mut TextEdit, count: isize) {
    for _ in 0..count.unsigned_abs() {
        if count < 0 {
            edit.undo();
        } else {
            edit.redo();
        }
    }
}

fn choose_step(s: &mut State, step: isize) {
    let Some(steps) = s
        .history
        .panel
        .as_mut()
        .and_then(|panel| panel.steps.as_mut())
    else {
        return;
    };
    let mut preview = steps.snapshot.clone();
    move_steps(&mut preview, step);
    steps.chosen = Some((step, std::mem::take(&mut preview.text)));
}

fn go_to_step(s: &mut State, tx: &mut Tx) {
    let Some(panel) = s.history.panel.take() else {
        return;
    };
    if let Some(steps) = panel.steps
        && let Some((step, _)) = steps.chosen
    {
        let edit = &mut s.notes[panel.note].edit;
        if edit.text == steps.snapshot.text && edit.history_len() == (steps.undo, steps.redo) {
            move_steps(edit, step);
            s.edited(panel.note, tx);
        } else {
            s.error = Some("This note changed. Reopen History to load the latest steps.".into());
        }
    }
    s.focus_active(tx);
}

pub fn show(s: &mut State, _: &mut Tx) {
    let Some(index) = s.active_note() else { return };
    let mut panel = Panel {
        note: index,
        versions: Vec::new(),
        steps: None,
        chosen: None,
        error: None,
    };
    if let Origin::File(path) = &s.notes[index].origin
        && let Some(dir) = s.history.directory(path)
    {
        match entries(&dir) {
            Ok(versions) => panel.versions = versions,
            Err(err) => panel.error = Some(format!("Couldn’t read history. {err}")),
        }
    }
    s.history.panel = Some(panel);
}

fn close(s: &mut State, tx: &mut Tx) {
    s.history.panel = None;
    s.focus_active(tx);
}

fn select(s: &mut State, i: usize) {
    let Some(panel) = &mut s.history.panel else {
        return;
    };
    match read(&panel.versions[i]) {
        Ok(source) => {
            panel.chosen = Some((i, source));
            panel.error = None;
        }
        Err(err) => {
            panel.chosen = None;
            panel.error = Some(format!("Couldn’t open this version. {err}"));
        }
    }
}

fn restore(s: &mut State, tx: &mut Tx) {
    let Some(panel) = s.history.panel.take() else {
        return;
    };
    if let Some((_, source)) = panel.chosen {
        let edit = &mut s.notes[panel.note].edit;
        let len = edit.text.len();
        if edit.text != source {
            editing::replace(edit, 0..len, &source);
            s.edited(panel.note, tx);
        }
    }
    s.focus_active(tx);
}

fn age(time: u128) -> String {
    let minutes = now().saturating_sub(time) / 60_000;
    match minutes {
        0 => "Just now".into(),
        1 => "1 minute ago".into(),
        2..60 => format!("{minutes} minutes ago"),
        60..120 => "1 hour ago".into(),
        120..1440 => format!("{} hours ago", minutes / 60),
        1440..2880 => "1 day ago".into(),
        _ => format!("{} days ago", minutes / 1440),
    }
}

/// Shows the changed text with surrounding line context. Keep the
/// preview bounded even when undo replaces an entire document.
fn changes(current: &str, target: &str, theme: &Colors) -> El {
    if current == target {
        return text("The text is the same as now.").font(UI).wrap();
    }
    let start: usize = current
        .chars()
        .zip(target.chars())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let suffix: usize = current[start..]
        .chars()
        .rev()
        .zip(target[start..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let old_end = current.len() - suffix;
    let new_end = target.len() - suffix;
    let before = &current[..start];
    let after = &current[old_end..];
    let before_start = before.rfind('\n').map_or(0, |i| i + 1);
    let after_end = after.find('\n').unwrap_or(after.len());
    let before = &before[before_start..];
    let after = &after[..after_end];
    let removed = &current[start..old_end];
    let added = &target[start..new_end];
    const MAX_PREVIEW: usize = 16 * 1024;
    if before.len() + after.len() + removed.len() + added.len() > MAX_PREVIEW {
        return text("This change is too large to preview. You can still restore it.")
            .font(UI)
            .wrap();
    }
    let summary = format!("{before}{removed}{added}{after}");
    let old_start = before.len();
    let new_start = old_start + removed.len();
    let deleted = color(theme.status_danger);
    let inserted = color(theme.status_success);
    let mut addition = Span::new(new_start, new_start + added.len()).color(inserted);
    addition.underline = Some(inserted);
    text(summary)
        .font(UI)
        .wrap()
        .spans([Span::new(old_start, new_start).color(deleted), addition])
        .strike(old_start, new_start, Some(deleted))
}

pub fn overlay(s: &State, k: &Kit, overlays: &mut Vec<El>) {
    let Some(panel) = &s.history.panel else {
        return;
    };
    let mut list = col()
        .w(172.0)
        .h(280.0)
        .clip_rounded(0.0)
        .scroll(ScrollSpec::default());
    let current = &s.notes[panel.note].edit.text;
    let theme = &s.ui.scheme(true).colors;
    let (preview, action) = if let Some(steps) = &panel.steps {
        for step in -(steps.undo as isize)..=steps.redo as isize {
            let name = if step == 0 {
                "Current step".into()
            } else {
                format!("Step {}", steps.undo as isize + step)
            };
            list = list.child(
                SidebarRow::new(name)
                    .selected(steps.chosen.as_ref().is_some_and(|(n, _)| *n == step))
                    .on_select(move |s: &mut State, _| choose_step(s, step))
                    .build(k)
                    .key(format!("history-step-{step}")),
            );
        }
        let preview = steps
            .chosen
            .as_ref()
            .map(|(_, source)| changes(current, source, theme))
            .unwrap_or_else(|| text("Choose a step to preview it.").font(UI).wrap());
        let action = Button::new("Go to step")
            .variant(ButtonVariant::Submit)
            .disabled(!steps.chosen.as_ref().is_some_and(|(step, _)| *step != 0))
            .on_press(go_to_step)
            .build(k)
            .key("history-go-to-step");
        (preview, action)
    } else {
        for (i, version) in panel.versions.iter().enumerate() {
            list = list.child(
                SidebarRow::new(age(version.time))
                    .subtitle(if version.automatic {
                        "Autosave"
                    } else {
                        "Saved version"
                    })
                    .selected(panel.chosen.as_ref().is_some_and(|(at, _)| *at == i))
                    .on_select(move |s: &mut State, _| select(s, i))
                    .build(k)
                    .key(format!("history-version-{i}")),
            );
        }
        let preview = panel
            .chosen
            .as_ref()
            .map(|(_, source)| changes(current, source, theme))
            .unwrap_or_else(|| {
                text(
                    panel
                        .error
                        .as_deref()
                        .unwrap_or(if panel.versions.is_empty() {
                            "No saved versions yet."
                        } else {
                            "Choose a saved version to preview it."
                        })
                        .to_owned(),
                )
                .font(UI)
                .wrap()
            });
        let action = Button::new("Restore")
            .variant(ButtonVariant::Submit)
            .disabled(panel.chosen.is_none())
            .on_press(restore)
            .build(k)
            .key("history-restore");
        (preview, action)
    };
    let body = col()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_3)
        .child(
            row()
                .gap(metrics::SPACE_2)
                .child(
                    Button::new("Points")
                        .disabled(panel.steps.is_none())
                        .on_press(points)
                        .build(k)
                        .key("history-points"),
                )
                .child(
                    Button::new("All steps")
                        .disabled(panel.steps.is_some())
                        .on_press(steps)
                        .build(k)
                        .key("history-steps"),
                ),
        )
        .child(
            row().w_full().gap(metrics::SPACE_3).child(list).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .h(280.0)
                    .clip_rounded(0.0)
                    .scroll(ScrollSpec::default())
                    .child(preview.key("history-preview")),
            ),
        )
        .child(
            row()
                .w_full()
                .gap(metrics::SPACE_2)
                .justify_end()
                .child(Button::new("Close").on_press(close).build(k))
                .child(action),
        );
    Dialog::new("note-history", "History")
        .open(true)
        .width(674.0)
        .fit()
        .on_close_tx(close)
        .child(body)
        .build(k, overlays);
}
