//! Typesets math and documents off the UI thread.

mod external;
mod latex;
mod math;
mod pandoc;
pub use pandoc::pandoc_markdown;
mod typst;
mod typst_watch;

pub use external::{MAX_PAGES, Project};
pub use latex::latex_pdf;
pub use math::{FormulaSvg, Style, formula, formula_svg};
pub use typst::{Snippet, typst, typst_math_png, typst_pdf};
pub use typst_watch::TypstWatch;

/// An opaque sRGB color.
pub type Rgb = [u8; 3];

/// A typeset formula or page: straight-alpha RGBA at twice its size in points, for Retina
/// displays.
#[derive(Clone, PartialEq)]
pub struct Drawing {
    pub rgba: Vec<u8>,
    pub pixels: [u32; 2],
    pub width: f32,
    /// Points above and below the baseline. A page has no baseline, so it is all ascent.
    pub ascent: f32,
    pub descent: f32,
}

impl std::fmt::Debug for Drawing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Drawing {}x{}+{}", self.width, self.ascent, self.descent)
    }
}

pub(crate) const SCALE: f64 = 2.0;

fn straight(pixels: &tiny_skia::Pixmap) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixels.data().len());
    for pixel in pixels.pixels() {
        let c = pixel.demultiply();
        rgba.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    rgba
}

/// Runs a typesetting library on source a person is still typing. One panicking on it is a bug
/// there, not a reason to lose the note.
fn guard<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .unwrap_or_else(|_| Err("This could not be typeset.".into()))
}
