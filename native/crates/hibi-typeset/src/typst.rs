//! Typst documents and blocks, through the `typst` command installed on this computer.
//!
//! Hibi has no compiler of its own. The person's matches the version their project expects, uses
//! their fonts, and downloads the packages a document imports.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::{Drawing, SCALE, straight};

const MAX_SOURCE: usize = 2 * 1024 * 1024;
const MAX_PAGES: usize = 200;
/// Long enough to download packages the first time.
const TIMEOUT: Duration = Duration::from_secs(90);

/// Where a document's imports, images and data come from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Project {
    /// The workspace, or the note's folder without one.
    pub root: Option<PathBuf>,
    /// The note's own path from `root`, which relative imports start from.
    pub entry: String,
}

/// A folder in the temporary directory, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("hibi-typst-{}-{n}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Builds a copy of the project in `stage` where `entry` holds the text on screen, saved or not.
/// Only the folders that lead to it are real. Everything beside them is a link to the original,
/// so imports work and the project itself is never written to. Returns the entry's path.
fn stage(stage: &Path, project: &Project, name: &str, text: &str) -> io::Result<PathBuf> {
    let mut to = stage.to_owned();
    let folders = Path::new(&project.entry).parent().unwrap_or(Path::new(""));
    if let Some(root) = &project.root {
        let mut from = root.clone();
        let mut rest = folders.iter();
        loop {
            let next = rest.next();
            for item in fs::read_dir(&from)?.flatten() {
                let item_name = item.file_name();
                let entry = next.is_none() && item_name == *name;
                if !entry && Some(item_name.as_os_str()) != next {
                    std::os::unix::fs::symlink(item.path(), to.join(item_name))?;
                }
            }
            let Some(folder) = next else { break };
            from.push(folder);
            to.push(folder);
            fs::create_dir(&to)?;
        }
    }
    let main = to.join(name);
    fs::write(&main, text)?;
    Ok(main)
}

/// The compiler's errors from `--diagnostic-format short`, without paths into the stage.
fn errors(stderr: &str, skipped_lines: usize) -> String {
    let mut out = Vec::new();
    for line in stderr.lines() {
        let Some((place, message)) = line.split_once("error: ") else {
            continue;
        };
        let mut parts = place.trim_end_matches([' ', ':']).rsplit(':');
        let _column = parts.next();
        let number = parts.next().and_then(|n| n.parse::<usize>().ok());
        out.push(match number {
            Some(n) if n > skipped_lines => format!("Line {}: {message}", n - skipped_lines),
            _ => message.to_owned(),
        });
    }
    if out.is_empty() {
        stderr.trim().to_owned()
    } else {
        out.join("\n")
    }
}

/// Typesets `source` with the compiler at `program`. A `block` from a Markdown fence shrinks its
/// page to fit. `moot` is asked now and then whether the result still matters.
pub fn typst(
    program: &Path,
    source: &str,
    block: bool,
    project: &Project,
    moot: &dyn Fn() -> bool,
) -> Result<Vec<Drawing>, String> {
    if source.len() > MAX_SOURCE {
        return Err("This Typst document is too large to preview.".into());
    }
    let failed = |err: io::Error| format!("Typst couldn’t run. {err}");
    let scratch = Scratch::new().map_err(failed)?;
    let (root, pages) = (scratch.0.join("project"), scratch.0.join("pages"));
    fs::create_dir(&root).map_err(failed)?;
    fs::create_dir(&pages).map_err(failed)?;
    let name = Path::new(&project.entry)
        .file_name()
        .filter(|_| !block)
        .map_or_else(|| "hibi-block.typ".into(), |n| n.to_string_lossy());
    let (text, skipped) = if block {
        let page = "#set page(width: auto, height: auto, margin: 8pt)";
        (format!("{page}\n{source}"), 1)
    } else {
        (source.to_owned(), 0)
    };
    let main = stage(&root, project, &name, &text).map_err(failed)?;
    let mut child = Command::new(program)
        .arg("compile")
        .arg("--root")
        .arg(&root)
        .args(["--format", "png", "--diagnostic-format", "short"])
        .args(["--ppi", &(72.0 * SCALE).to_string()])
        .arg(&main)
        .arg(pages.join("{0p}.png"))
        // Nothing in the project can be picked up by accident from here.
        .current_dir(&scratch.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut pipe = child.stderr.take().expect("stderr is piped");
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = pipe.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        let late = started.elapsed() > TIMEOUT;
        if late || moot() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if late {
                "Typst took too long, so Hibi stopped it.".into()
            } else {
                String::new()
            });
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let stderr = reader.join().unwrap_or_default();
    if !status.success() {
        return Err(errors(&stderr, skipped));
    }
    let mut files: Vec<PathBuf> = fs::read_dir(&pages)
        .map_err(failed)?
        .flatten()
        .map(|file| file.path())
        .collect();
    files.sort();
    if files.len() > MAX_PAGES {
        return Err(format!("Typst previews support up to {MAX_PAGES} pages."));
    }
    files
        .iter()
        .map(|file| {
            let png = fs::read(file).map_err(failed)?;
            let pixels = tiny_skia::Pixmap::decode_png(&png).map_err(|err| err.to_string())?;
            Ok(Drawing {
                rgba: straight(&pixels),
                pixels: [pixels.width(), pixels.height()],
                width: pixels.width() as f32 / SCALE as f32,
                ascent: pixels.height() as f32 / SCALE as f32,
                descent: 0.0,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The compiler to test with. Without one, there is nothing to check.
    fn program() -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        let found = std::env::split_paths(&path)
            .chain([
                "/run/current-system/sw/bin".into(),
                "/opt/homebrew/bin".into(),
            ])
            .map(|dir| dir.join("typst"))
            .find(|path| path.is_file());
        if found.is_none() {
            eprintln!("skipped: no typst command");
        }
        found
    }

    #[test]
    fn blocks_fit_their_content_and_documents_have_pages() {
        let Some(typst_path) = program() else { return };
        let run =
            |source: &str, block| typst(&typst_path, source, block, &Project::default(), &|| false);
        let block = run("$ sum_(k=1)^n k = (n(n+1))/2 $", true).unwrap();
        assert_eq!(block.len(), 1);
        assert!(block[0].width < 200.0 && block[0].ascent < 80.0);
        assert!(block[0].rgba.chunks(4).any(|p| p[0] < 100 && p[3] > 200));
        let pages = run("= One\n#pagebreak()\n= Two", false).unwrap();
        assert_eq!(pages.len(), 2);
        assert!((pages[0].ascent - 842.0).abs() < 2.0, "A4");
        let err = run("= One\n#nope()", true).unwrap_err();
        assert_eq!(err, "Line 2: unknown variable: nope");
    }

    #[test]
    fn unsaved_text_imports_from_the_project_without_writing_to_it() {
        let Some(typst_path) = program() else { return };
        let scratch = Scratch::new().unwrap();
        let root = scratch.0.join("course");
        fs::create_dir_all(root.join("hw02/data")).unwrap();
        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(root.join("template.typ"), "#import \"lib/a.typ\": a").unwrap();
        fs::write(root.join("lib/a.typ"), "#let a = [A]").unwrap();
        fs::write(root.join("hw02/data/n.txt"), "7").unwrap();
        fs::write(root.join("hw02/main.typ"), "#panic()").unwrap();
        let project = Project {
            root: Some(root.clone()),
            entry: "hw02/main.typ".into(),
        };
        let source =
            "#import \"../template.typ\": *\n#a #read(\"data/n.txt\") #read(\"/hw02/data/n.txt\")";
        let pages = typst(&typst_path, source, false, &project, &|| false);
        assert_eq!(pages.unwrap_or_else(|err| panic!("{err}")).len(), 1);
        // A fence in a note beside it reads the same files.
        let note = Project {
            entry: "hw02/notes.md".into(),
            ..project
        };
        assert!(typst(&typst_path, source, true, &note, &|| false).is_ok());
        assert_eq!(
            fs::read_to_string(root.join("hw02/main.typ")).unwrap(),
            "#panic()"
        );
        assert_eq!(fs::read_dir(root.join("hw02")).unwrap().count(), 2);
        let stopped = typst(&typst_path, source, false, &note, &|| true);
        assert!(stopped.is_err(), "a moot compile stops");
    }
}
