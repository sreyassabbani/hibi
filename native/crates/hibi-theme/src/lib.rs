//! Hibi's design tokens: bundled colorschemes, motion, type scale and spacing.
//!
//! Ports `src/shared/colorschemes.ts`, `src/shared/color-palettes.ts` (via the generated
//! [`palettes`] module) and the `:root` tokens in `src/ui/tokens.css`. Values are copied exactly so
//! the native app paints and moves like the Electron one; change them in the TypeScript/CSS source
//! of truth and regenerate (`node native/tools/gen/theme.mjs`) while both apps exist.

#![forbid(unsafe_code)]

mod palettes;

pub use palettes::BUNDLED;

/// An sRGB colour with 8-bit channels, as Hibi's palettes store them (`#rrggbb[aa]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    /// `0xrrggbb`, opaque.
    pub const fn rgb(self) -> u32 {
        (self.r as u32) << 16 | (self.g as u32) << 8 | self.b as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Appearance {
    Light,
    Dark,
}

/// The licence a bundled colorscheme ships under, shown in Settings → Credits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct License {
    pub name: &'static str,
    pub text: &'static str,
    pub source: Option<&'static str>,
}

/// Every colour token a colorscheme resolves (`COLOR_TOKENS` in `colorschemes.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub background: Rgba8,
    pub surface: Rgba8,
    pub sidebar: Rgba8,
    pub ink: Rgba8,
    pub muted: Rgba8,
    pub accent: Rgba8,
    pub border: Rgba8,
    pub overlay: Rgba8,
    pub hover: Rgba8,
    pub active: Rgba8,
    pub selection: Rgba8,
    pub selection_ink: Rgba8,
    pub caret: Rgba8,
    pub code_background: Rgba8,
    pub code_ink: Rgba8,
    pub syntax_heading: Rgba8,
    pub syntax_link: Rgba8,
    pub syntax_code: Rgba8,
    pub syntax_meta: Rgba8,
    pub syntax_quote: Rgba8,
    pub syntax_strong: Rgba8,
    pub syntax_emphasis: Rgba8,
    pub syntax_keyword: Rgba8,
    pub syntax_string: Rgba8,
    pub syntax_number: Rgba8,
    pub syntax_comment: Rgba8,
    pub syntax_type: Rgba8,
    pub syntax_function: Rgba8,
    pub syntax_variable: Rgba8,
    pub syntax_operator: Rgba8,
    pub status_success: Rgba8,
    pub status_warning: Rgba8,
    pub status_danger: Rgba8,
    pub status_info: Rgba8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colorscheme {
    pub id: &'static str,
    pub name: &'static str,
    pub appearance: Appearance,
    pub author: &'static str,
    pub group: Option<&'static str>,
    pub license: License,
    pub colors: Colors,
}

/// A bundled colorscheme by id (`hibi-light`, `catppuccin-mocha`, …).
pub fn colorscheme(id: &str) -> Option<&'static Colorscheme> {
    BUNDLED.iter().find(|s| s.id == id)
}

/// The defaults Hibi starts with (`DEFAULT_THEME`): follow the system between these two.
pub const DEFAULT_LIGHT: &str = "hibi-light";
pub const DEFAULT_DARK: &str = "hibi-dark";

/// Motion tokens from `tokens.css`.
pub mod motion {
    /// A CSS `cubic-bezier(x1, y1, x2, y2)` timing function.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct CubicBezier(pub f32, pub f32, pub f32, pub f32);

    /// `--ease-out`: Hibi's own curve, used by most transitions and keyframes.
    pub const EASE_OUT_TOKEN: CubicBezier = CubicBezier(0.2, 0.8, 0.2, 1.0);
    /// CSS keywords, which some rules use directly (`ease-out` is *not* `--ease-out`).
    pub const EASE: CubicBezier = CubicBezier(0.25, 0.1, 0.25, 1.0);
    pub const EASE_IN: CubicBezier = CubicBezier(0.42, 0.0, 1.0, 1.0);
    pub const EASE_OUT: CubicBezier = CubicBezier(0.0, 0.0, 0.58, 1.0);
    pub const EASE_IN_OUT: CubicBezier = CubicBezier(0.42, 0.0, 0.58, 1.0);
    pub const LINEAR: CubicBezier = CubicBezier(0.0, 0.0, 1.0, 1.0);

    /// Durations in milliseconds.
    pub const FAST_MS: f32 = 120.0;
    pub const FEEDBACK_MS: f32 = 160.0;
    pub const SELECTION_MS: f32 = 180.0;
    pub const PANE_MS: f32 = 240.0;
}

/// Type scale and families from `tokens.css` (sizes in CSS px = points).
pub mod type_scale {
    pub const FONT_UI: &str = "Geist";
    pub const FONT_MONO: &str = "Geist Mono";
    pub const XS: f32 = 11.0;
    pub const SM: f32 = 12.0;
    pub const UI: f32 = 13.0;
    pub const HEADING: f32 = 14.0;
    pub const EDITOR: f32 = 16.0;
}

/// Spacing, radii and control metrics from `tokens.css` (CSS px).
pub mod metrics {
    pub const SPACE_1: f32 = 4.0;
    pub const SPACE_2: f32 = 8.0;
    pub const SPACE_3: f32 = 12.0;
    pub const SPACE_4: f32 = 16.0;
    pub const SPACE_5: f32 = 24.0;
    pub const SPACE_6: f32 = 32.0;
    pub const RADIUS_CONTROL: f32 = 6.0;
    pub const RADIUS_ROUND: f32 = 999.0;
    pub const MENU_PADDING: f32 = SPACE_1;
    /// `calc(var(--radius-control) + var(--menu-padding) + 1px)`: concentric with menu items.
    pub const RADIUS_POPOVER: f32 = RADIUS_CONTROL + MENU_PADDING + 1.0;
    pub const CONTROL_HEIGHT: f32 = 28.0;
    pub const CONTROL_PADDING_X: f32 = SPACE_2;
    pub const CONTROL_PADDING_Y: f32 = SPACE_1;
    pub const STATUS_BAR_HEIGHT: f32 = 32.0;
    pub const TITLEBAR_EDGE_INSET: f32 = 12.0;
    pub const WINDOW_CORNER_RADIUS: f32 = RADIUS_CONTROL;
    pub const SIDEBAR_ROW_HEIGHT: f32 = 28.0;
    pub const SIDEBAR_SECTION_HEIGHT: f32 = 36.0;
    pub const ICON_SIZE: f32 = 16.0;
    pub const KEY_HEIGHT: f32 = 20.0;
    pub const KEY_MIN_WIDTH: f32 = 20.0;
    /// `styles.css` `:root`.
    pub const SIDEBAR_WIDTH: f32 = 256.0;
    pub const EDITOR_PADDING: f32 = 48.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_resolve_like_the_electron_app() {
        let light = colorscheme(DEFAULT_LIGHT).unwrap();
        let dark = colorscheme(DEFAULT_DARK).unwrap();
        // Computed colours recorded from Electron (tests/fixtures/frozen/*.json).
        assert_eq!(light.colors.ink.rgb(), 0x1b2021);
        assert_eq!(light.colors.muted.rgb(), 0x596363);
        assert_eq!(light.colors.accent.rgb(), 0x066166);
        assert_eq!(dark.colors.background.rgb(), 0x181818);
        assert_eq!(dark.colors.ink.rgb(), 0xe4e9e9);
        // `selection` is accent mixed 22% into background, rounded per channel.
        assert_eq!(light.colors.selection, Rgba8 { r: 0xc8, g: 0xdc, b: 0xdd, a: 255 });
    }

    #[test]
    fn every_bundled_scheme_has_a_licence_and_a_unique_id() {
        let mut ids: Vec<_> = BUNDLED.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), BUNDLED.len());
        assert!(BUNDLED.iter().all(|s| !s.license.text.trim().is_empty()));
    }
}
