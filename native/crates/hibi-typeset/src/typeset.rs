//! Typst documents and blocks, through the Typst compiler itself.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use typst::diag::{FileError, FileResult, Severity};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::{LazyHash, Scalar};
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_render::{RenderOptions, render};

use crate::{Drawing, SCALE, guard, straight};

/// Electron's limits.
const MAX_SOURCE: usize = 2 * 1024 * 1024;
const MAX_PAGES: usize = 200;
const MAX_FILE: u64 = 64 * 1024 * 1024;
/// Where a document's imports, images and data may come from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Project {
    /// The workspace, or the note's folder without one. Nothing outside it is read.
    pub root: Option<PathBuf>,
    /// The document's own path from `root`, which its relative imports start from.
    pub entry: String,
}

struct Fonts {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

static FONTS: LazyLock<Fonts> = LazyLock::new(|| {
    let fonts: Vec<Font> = typst_assets::fonts()
        .flat_map(|data| Font::iter(Bytes::new(data)))
        .collect();
    Fonts {
        book: LazyHash::new(FontBook::from_fonts(&fonts)),
        fonts,
    }
});
static LIBRARY: LazyLock<LazyHash<Library>> =
    LazyLock::new(|| LazyHash::new(<Library as LibraryExt>::default()));

struct Document {
    root: Option<PathBuf>,
    main: Source,
}

impl Document {
    /// The file `id` names, if it is inside the project and not hidden or behind a link that
    /// leaves it. Packages aren't downloaded.
    fn read(&self, id: FileId) -> FileResult<Vec<u8>> {
        let path = id.get();
        if !matches!(path.root(), VirtualRoot::Project) {
            return Err(FileError::Other(Some(
                "packages are not downloaded automatically".into(),
            )));
        }
        let rel = Path::new(path.vpath().get_without_slash()).to_owned();
        let missing = || FileError::NotFound(rel.clone());
        let root = self.root.as_ref().ok_or_else(missing)?;
        let hidden = rel
            .iter()
            .any(|part| part.to_string_lossy().starts_with('.'));
        let root = root.canonicalize().map_err(|_| missing())?;
        let full = root.join(&rel).canonicalize().map_err(|_| missing())?;
        if hidden || !full.starts_with(&root) {
            return Err(FileError::AccessDenied);
        }
        let meta = full.metadata().map_err(|_| missing())?;
        if !meta.is_file() || meta.len() > MAX_FILE {
            return Err(FileError::AccessDenied);
        }
        std::fs::read(&full).map_err(|err| FileError::from_io(err, &rel))
    }
}

impl World for Document {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &FONTS.book
    }

    fn main(&self) -> FileId {
        self.main.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            return Ok(self.main.clone());
        }
        let text = String::from_utf8(self.read(id)?).map_err(|_| FileError::InvalidUtf8)?;
        Ok(Source::new(id, text))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.read(id).map(Bytes::new)
    }

    fn font(&self, index: usize) -> Option<Font> {
        FONTS.fonts.get(index).cloned()
    }

    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        // A preview that reads the clock would never match its cached copy.
        None
    }
}

/// Typesets `source`. A `block` from a Markdown fence shrinks its page to fit, as in Electron.
/// An error lists the compiler's messages, one per line.
pub fn typst(source: &str, block: bool, project: &Project) -> Result<Vec<Drawing>, String> {
    if source.len() > MAX_SOURCE {
        return Err("This Typst document is too large to preview.".into());
    }
    guard(|| {
        let text = if block {
            format!("#set page(width: auto, height: auto, margin: 8pt)\n{source}")
        } else {
            source.to_owned()
        };
        let entry = if project.entry.is_empty() {
            "untitled.typ"
        } else {
            &project.entry
        };
        let path = VirtualPath::new(entry).map_err(|_| "This file’s path can’t be used.")?;
        let id = RootedPath::new(VirtualRoot::Project, path).intern();
        let world = Document {
            root: project.root.clone(),
            main: Source::new(id, text),
        };
        let result = typst::compile::<PagedDocument>(&world).output;
        // Keep what recent compiles share, as the next keystroke reuses most of it.
        typst::comemo::evict(10);
        let document = result.map_err(|errors| {
            let messages: Vec<_> = errors
                .iter()
                .filter(|e| e.severity == Severity::Error)
                .map(|e| e.message.to_string())
                .collect();
            messages.join("\n")
        })?;
        let pages = document.pages();
        if pages.len() > MAX_PAGES {
            return Err(format!("Typst previews support up to {MAX_PAGES} pages."));
        }
        let options = RenderOptions {
            pixel_per_pt: Scalar::new(SCALE),
            render_bleed: false,
        };
        pages
            .iter()
            .map(|page| {
                let size = page.frame.size();
                let pixels = render(page, &options);
                Drawing {
                    rgba: straight(&pixels),
                    pixels: [pixels.width(), pixels.height()],
                    width: size.x.to_pt() as f32,
                    ascent: size.y.to_pt() as f32,
                    descent: 0.0,
                }
            })
            .map(Ok)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_fit_their_content_and_documents_have_pages() {
        let none = Project::default();
        let block = typst("$ sum_(k=1)^n k = (n(n+1))/2 $", true, &none).unwrap();
        assert_eq!(block.len(), 1);
        assert!(block[0].width < 200.0 && block[0].ascent < 80.0);
        assert!(block[0].rgba.chunks(4).any(|p| p[0] < 100 && p[3] > 200));
        let pages = typst("= One\n#pagebreak()\n= Two", false, &none).unwrap();
        assert_eq!(pages.len(), 2);
        assert!(pages[0].ascent > 800.0, "A4");
    }

    #[test]
    fn errors_are_reported_and_files_stay_in_the_project() {
        let dir = std::env::temp_dir().join(format!("hibi-typeset-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("project/parts")).unwrap();
        std::fs::write(dir.join("project/parts/shared.typ"), "#let name = [Ana]").unwrap();
        std::fs::write(dir.join("secret.txt"), "secret").unwrap();
        std::fs::write(dir.join("project/.hidden.txt"), "hidden").unwrap();
        let project = Project {
            root: Some(dir.join("project")),
            entry: "parts/main.typ".into(),
        };
        let run = |source: &str| typst(source, false, &project);
        assert!(run("#import \"shared.typ\": name\n#name").is_ok());
        assert!(run("#import \"/parts/shared.typ\": name\n#name").is_ok());
        for refused in [
            "#read(\"/../secret.txt\")",
            "#read(\"../../secret.txt\")",
            "#read(\"/.hidden.txt\")",
            "#import \"@preview/cetz:0.3.0\"",
            "#unknown()",
            "#while true {}",
        ] {
            let err = run(refused).expect_err(refused);
            assert!(
                !err.is_empty() && !err.contains("secret\n"),
                "{refused}: {err}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
