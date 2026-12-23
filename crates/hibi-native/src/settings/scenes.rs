//! Captures of the settings over two stand-in folders: one with daily notes, one with a justfile.
//! Run them with a temporary folder as `HOME` to have the paths read as they would for a person.

use std::path::{Path, PathBuf};

use super::{Section, Ui, workspaces};
use crate::session::State;

const JUSTFILE: &str =
    "default:\n  @just --list\n\nbuild:\n  true\n\nclean:\n  true\n\npdfs:\n  true\n";

fn write(path: &Path, text: &str) {
    let _ = std::fs::create_dir_all(path.parent().expect("parent"));
    let _ = std::fs::write(path, text);
}

/// Opens the first folder and leaves the second in the recent list.
fn folders(s: &mut State) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join("hibi-scene-home/workflow");
    let _ = std::fs::remove_dir_all(&base);
    let thoughts = base.join("thoughts");
    let math = base.join("courses/math-3012");
    let mut day: hibi_workspace::daily::Date = "2026-12-22".parse().expect("date");
    for _ in 0..30 {
        write(&thoughts.join(day.strftime("%Y/%m/%d.md").to_string()), "");
        day = day.yesterday().expect("yesterday");
    }
    write(&thoughts.join("Reading list.md"), "# Reading list\n");
    write(
        &thoughts.join(".hibi/workspace.json"),
        "{\"dailyNotes\": true, \"displayMath\": \"typst\"}\n",
    );
    write(&math.join("justfile"), JUSTFILE);
    write(&math.join("README.md"), "# math-3012\n");
    s.ui = Ui::new(crate::prefs::Prefs::default());
    s.ui.prefs.mode = hibi_theme::Mode::Dark;
    s.ui.prefs.lowercase_ui = true;
    s.daily.clock = "2026-12-22T10:00[UTC]".parse().ok();
    let real = |p: PathBuf| p.canonicalize().unwrap_or(p);
    let (thoughts, math) = (real(thoughts), real(math));
    if let Err(err) = s.open_workspace(&thoughts) {
        s.error = Some(err.to_string());
    }
    s.recent = vec![thoughts.clone(), math.clone()];
    (thoughts, math)
}

fn show(s: &mut State, path: PathBuf) {
    s.ui.open = true;
    s.ui.section = Section::Workspace;
    workspaces::look(s, &path);
    s.ui.selected_workspace = Some(path);
}

pub fn folder(s: &mut State) {
    let (thoughts, _) = folders(s);
    show(s, thoughts);
}

/// A folder whose file can't be read, a twin name and a folder that has gone.
pub fn trouble(s: &mut State) {
    let (thoughts, math) = folders(s);
    let twin = thoughts.with_file_name("archive").join("thoughts");
    write(&twin.join("a.md"), "");
    write(
        &math.join(".hibi/workspace.json"),
        "{\"dailyNotes\": true,,}\n",
    );
    s.recent = vec![thoughts, math.clone(), twin, math.with_file_name("gone")];
    show(s, math);
}

/// Typst math written where `$$` is still LaTeX.
pub fn math_offer(s: &mut State) {
    let (_, math) = folders(s);
    let note = math.join("Gaussians.md");
    write(
        &note,
        "$$\nintegral_(-oo)^oo e^(-x^2) dif x = sqrt(pi)\n$$\n\nThe area under the bell.\n",
    );
    let _ = s.open_workspace(&math);
    if let Err(err) = s.open_file(&note) {
        s.error = Some(err.to_string());
    }
}
