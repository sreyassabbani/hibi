//! LaTeX math as Electron Hibi draws it with KaTeX, through RaTeX, its Rust port.

use ratex_layout::{LayoutOptions, layout, to_display_list};
use ratex_svg::{SvgColorSyntax, SvgOptions, render_to_svg_with_color_syntax};
use ratex_types::{color::Color, math_style::MathStyle};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

use crate::{Drawing, Rgb, SCALE, guard};

/// `formulaLimit`: a longer expression shows as text.
const LIMIT: usize = 10_000;
/// KaTeX sets math this much larger than the text around it (`.katex { font-size: 1.21em }`).
const KATEX_SIZE: f64 = 1.21;
/// Room around the glyphs, which reach past their boxes.
const PADDING: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
    /// `$…$`, set to fit a line of text.
    Inline,
    /// `$$…$$`, set on its own.
    Display,
}

/// A scalable formula with its dimensions in points.
pub struct FormulaSvg {
    pub svg: String,
    pub width: f64,
    pub height: f64,
    pub ascent: f64,
    pub descent: f64,
}

/// Typesets a formula without rasterizing it, for document export.
pub fn formula_svg(latex: &str, style: Style, size: f32, ink: Rgb) -> Result<FormulaSvg, String> {
    if latex.len() > LIMIT {
        return Err("This expression is too long to typeset.".into());
    }
    guard(|| {
        let nodes = ratex_parser::parse(latex).map_err(|err| err.to_string())?;
        let [r, g, b] = ink.map(|c| f32::from(c) / 255.0);
        let options = LayoutOptions {
            style: match style {
                Style::Inline => MathStyle::Text,
                Style::Display => MathStyle::Display,
            },
            color: Color::rgb(r, g, b),
            ..LayoutOptions::default()
        };
        let list = to_display_list(&layout(&nodes, &options));
        let em = f64::from(size) * KATEX_SIZE;
        let width = list.width * em + 2.0 * PADDING;
        let ascent = list.height * em + PADDING;
        let descent = list.depth * em + PADDING;
        let height = ascent + descent;
        let svg = render_to_svg_with_color_syntax(
            &list,
            &SvgOptions {
                font_size: em * SCALE,
                padding: PADDING * SCALE,
                stroke_width: 1.5,
                embed_glyphs: true,
                font_dir: String::new(),
            },
            SvgColorSyntax::Rgb,
        );
        Ok(FormulaSvg {
            svg,
            width,
            height,
            ascent,
            descent,
        })
    })
}

/// Typesets `latex` beside text of `size` points. An error says what KaTeX's grammar refused.
pub fn formula(latex: &str, style: Style, size: f32, ink: Rgb) -> Result<Drawing, String> {
    let drawing = formula_svg(latex, style, size, ink)?;
    guard(|| {
        let tree =
            Tree::from_str(&drawing.svg, &Options::default()).map_err(|err| err.to_string())?;
        let size = tree.size();
        // SVG dimensions are points. Map the viewbox over the actual Retina pixel bounds.
        let [width, height] =
            [drawing.width, drawing.height].map(|side| (side * SCALE).ceil().max(1.0) as u32);
        let mut pixels = Pixmap::new(width, height).ok_or("This formula is too large.")?;
        let fit = Transform::from_scale(
            (drawing.width * SCALE) as f32 / size.width(),
            (drawing.height * SCALE) as f32 / size.height(),
        );
        resvg::render(&tree, fit, &mut pixels.as_mut());
        Ok(Drawing {
            rgba: unpremultiply(pixels),
            pixels: [width, height],
            width: width as f32 / SCALE as f32,
            ascent: drawing.ascent as f32,
            descent: height as f32 / SCALE as f32 - drawing.ascent as f32,
        })
    })
}

/// `Pixmap::take_demultiplied`, in place and without dividing for clear or opaque pixels, which
/// are most of a formula.
fn unpremultiply(pixels: Pixmap) -> Vec<u8> {
    let mut rgba = pixels.take();
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = pixel[3];
        if alpha != 0 && alpha != 255 {
            let scale = f64::from(alpha) / 255.0;
            for channel in &mut pixel[..3] {
                *channel = (f64::from(*channel) / scale + 0.5) as u8;
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(latex: &str, style: Style) -> Drawing {
        formula(latex, style, 16.0, [0, 0, 0]).unwrap_or_else(|err| panic!("{latex}: {err}"))
    }

    #[test]
    fn typesets_what_notes_use() {
        for latex in [
            r"x^2 + y_1",
            r"\frac{a}{b}",
            r"\int_0^1 x\,dx = \tfrac12",
            r"\sum_{k=1}^n k",
            r"\sqrt[3]{x}",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\begin{aligned} a &= b \\ &= c \end{aligned}",
            r"\mathbb{R} \to \mathcal{L}(\vec v)",
            r"\left( \frac{1}{2} \right)",
            r"\text{if } x \ne 0",
            r"\underbrace{a+b}_{c}",
            r"\newcommand{\dd}{\mathrm{d}} \dd x",
            r"\ce{H2O}",
        ] {
            let drawn = set(latex, Style::Display);
            assert!(
                drawn.width > 4.0 && drawn.ascent > 4.0,
                "{latex}: {drawn:?}"
            );
            let inked = drawn.rgba.chunks(4).filter(|p| p[3] > 128).count();
            assert!(inked > 20, "{latex} draws {inked} pixels");
            let edge = drawn
                .rgba
                .chunks(drawn.pixels[0] as usize * 4)
                .next()
                .unwrap();
            assert!(edge.chunks(4).all(|p| p[3] < 64), "{latex} is cut off");
        }
    }

    #[test]
    fn unpremultiplies_like_tiny_skia() {
        // Every alpha with every channel value it allows.
        let data: Vec<u8> = (0..=255u8)
            .flat_map(|a| (0..=a).flat_map(move |c| [c, a - c, c / 2, a]))
            .collect();
        let size = resvg::tiny_skia::IntSize::from_wh(data.len() as u32 / 4, 1).unwrap();
        let pixels = Pixmap::from_vec(data, size).unwrap();
        assert_eq!(unpremultiply(pixels.clone()), pixels.take_demultiplied());
    }

    #[test]
    fn inline_math_is_shorter_and_errors_are_reported() {
        let sum = r"\sum_{k=1}^n k";
        let (inline, display) = (set(sum, Style::Inline), set(sum, Style::Display));
        assert!(inline.ascent + inline.descent < display.ascent + display.descent);
        assert!(formula(r"\frac{a", Style::Inline, 16.0, [0; 3]).is_err());
        assert!(formula(&"x".repeat(LIMIT + 1), Style::Inline, 16.0, [0; 3]).is_err());
    }
}
