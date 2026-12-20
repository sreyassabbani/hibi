//! Typst documents and blocks, through the `typst` command installed on this computer.
//!
//! Hibi has no compiler of its own. The person's matches the version their project expects, uses
//! their fonts, and downloads the packages a document imports.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Drawing, Rgb, SCALE, straight};

use crate::external::{MAX_PAGES, MAX_SOURCE, Project, Scratch, run, stage};

/// The compiler's errors from `--diagnostic-format short`, without paths into the stage.
pub(crate) fn errors(stderr: &str, skipped_lines: usize) -> String {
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

pub fn typst_pdf(program: &Path, source: &str, project: &Project) -> Result<Vec<u8>, String> {
    let failed = |err: io::Error| format!("Typst couldn’t export. {err}");
    let scratch = Scratch::new().map_err(failed)?;
    let root = scratch.0.join("project");
    fs::create_dir(&root).map_err(failed)?;
    let name = Path::new(&project.entry)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("note.typ");
    let input = stage(&root, project, name, source).map_err(failed)?;
    let pdf = scratch.0.join("export.pdf");
    let mut command = Command::new(program);
    command
        .args(["compile", "--root"])
        .arg(&root)
        .args(["--format", "pdf", "--diagnostic-format", "short"])
        .arg(input)
        .arg(&pdf)
        .current_dir(&scratch.0);
    let (status, stderr) = run("Typst", &mut command, &|| false)?;
    if !status.success() {
        return Err(errors(&stderr, 0));
    }
    let limit = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(pdf)
        .map_err(failed)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > limit {
        return Err("The resulting PDF is larger than 64 MiB.".into());
    }
    Ok(bytes)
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
    let page = block.then_some(SNIPPET_PAGE);
    drawings(typst_png(program, source, page, project, moot)?)
}

fn drawings(pages: Vec<Vec<u8>>) -> Result<Vec<Drawing>, String> {
    pages
        .into_iter()
        .map(|png| {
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

const SNIPPET_PAGE: &str = "#set page(width: auto, height: auto, margin: 1pt, fill: none)";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Snippet {
    pub math: bool,
    pub ink: Rgb,
    pub size: u32,
}

impl Snippet {
    fn png(
        self,
        program: &Path,
        source: &str,
        project: &Project,
        moot: &dyn Fn() -> bool,
    ) -> Result<Vec<Vec<u8>>, String> {
        let [r, g, b] = self.ink;
        let size = self.size;
        let page = format!("{SNIPPET_PAGE}; #set text(size: {size}pt, fill: rgb({r}, {g}, {b}))");
        if self.math {
            let equation = format!("$ {}\n$", source.trim());
            typst_png(program, &equation, Some(&page), &Project::default(), moot)
        } else {
            typst_png(program, source, Some(&page), project, moot)
        }
    }

    pub fn draw(
        self,
        program: &Path,
        source: &str,
        project: &Project,
        moot: &dyn Fn() -> bool,
    ) -> Result<Vec<Drawing>, String> {
        drawings(self.png(program, source, project, moot)?)
    }
}

pub fn typst_math_png(
    program: &Path,
    source: &str,
    ink: Rgb,
    size: u32,
) -> Result<Vec<Vec<u8>>, String> {
    Snippet {
        math: true,
        ink,
        size,
    }
    .png(program, source, &Project::default(), &|| false)
}

fn typst_png(
    program: &Path,
    source: &str,
    page: Option<&str>,
    project: &Project,
    moot: &dyn Fn() -> bool,
) -> Result<Vec<Vec<u8>>, String> {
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
        .filter(|_| page.is_none())
        .map_or_else(|| "hibi-block.typ".into(), |n| n.to_string_lossy());
    let (text, skipped) = if let Some(page) = page {
        (format!("{page}\n{source}"), 1)
    } else {
        (source.to_owned(), 0)
    };
    let main = stage(&root, project, &name, &text).map_err(failed)?;
    let mut command = Command::new(program);
    command
        .arg("compile")
        .arg("--root")
        .arg(&root)
        .args(["--format", "png", "--diagnostic-format", "short"])
        .args(["--ppi", &(72.0 * SCALE).to_string()])
        .arg(&main)
        .arg(pages.join("{0p}.png"))
        .current_dir(&scratch.0);
    let (status, stderr) = run("Typst", &mut command, moot)?;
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
        .map(|file| fs::read(file).map_err(failed))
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
