//! Local, path-scoped snapshots of saved documents.
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hibi_theme::metrics;
use rune::{El, ScrollSpec, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, shell::SidebarRow};
use sha2::{Digest, Sha256};

use crate::{State, UI, editing, session::Origin};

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
    chosen: Option<(usize, String)>,
    error: Option<String>,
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

    pub fn open(&self) -> bool {
        self.panel.is_some()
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

pub fn show(s: &mut State, _: &mut Tx) {
    let Some(index) = s.active_note() else { return };
    let mut panel = Panel {
        note: index,
        versions: Vec::new(),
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

pub fn overlay(s: &State, k: &Kit, overlays: &mut Vec<El>) {
    let Some(panel) = &s.history.panel else {
        return;
    };
    let mut list = col().w(172.0).h(306.0).scroll(ScrollSpec::default());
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
        .map(|(_, source)| source.as_str())
        .unwrap_or_else(|| {
            panel
                .error
                .as_deref()
                .unwrap_or(if panel.versions.is_empty() {
                    "No saved versions yet."
                } else {
                    "Choose a saved version to preview it."
                })
        });
    let body = col()
        .padding(metrics::SPACE_4)
        .gap(metrics::SPACE_3)
        .child(
            row().w_full().gap(metrics::SPACE_3).child(list).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .h(306.0)
                    .clip_rounded(0.0)
                    .scroll(ScrollSpec::default())
                    .child(
                        text(preview.to_owned())
                            .font(UI)
                            .wrap()
                            .key("history-preview"),
                    ),
            ),
        )
        .child(
            row()
                .w_full()
                .gap(metrics::SPACE_2)
                .justify_end()
                .child(Button::new("Close").on_press(close).build(k))
                .child(
                    Button::new("Restore")
                        .variant(ButtonVariant::Submit)
                        .disabled(panel.chosen.is_none())
                        .on_press(restore)
                        .build(k)
                        .key("history-restore"),
                ),
        );
    Dialog::new("note-history", "History")
        .open(true)
        .width(674.0)
        .fit()
        .on_close_tx(close)
        .child(body)
        .build(k, overlays);
}
