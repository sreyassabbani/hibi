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

/// Which appearance the app follows (`ColorschemePreferences.mode` in `src/shared/colorschemes.ts`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    /// The stable id stored in preferences.
    pub const fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.id() == id)
    }

    /// The appearance this mode resolves to, given whether the system is dark.
    pub const fn appearance(self, system_dark: bool) -> Appearance {
        match self {
            Self::Light => Appearance::Light,
            Self::Dark => Appearance::Dark,
            Self::System if system_dark => Appearance::Dark,
            Self::System => Appearance::Light,
        }
    }
}

impl From<Appearance> for Mode {
    fn from(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Light => Self::Light,
            Appearance::Dark => Self::Dark,
        }
    }
}

impl Appearance {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// A bundled colorscheme by id, only if it has the requested appearance. Electron's picker lists
/// each appearance separately and falls back to the default when an id doesn't match.
pub fn colorscheme_for(appearance: Appearance, id: &str) -> Option<&'static Colorscheme> {
    colorscheme(id).filter(|scheme| scheme.appearance == appearance)
}

/// `colorschemeGroups` from `src/ui/colorscheme-groups.ts` over the bundled schemes of one
/// appearance: ungrouped schemes first (group `""`), then each group in the order it appears.
/// Group names that are blank or longer than 60 characters count as none.
pub fn colorscheme_groups(
    appearance: Appearance,
) -> Vec<(&'static str, Vec<&'static Colorscheme>)> {
    let mut found: Vec<(&'static str, Vec<&'static Colorscheme>)> = vec![("", Vec::new())];
    for scheme in BUNDLED.iter().filter(|s| s.appearance == appearance) {
        let group = scheme
            .group
            .filter(|g| !g.trim().is_empty() && g.chars().count() <= 60)
            .unwrap_or("");
        match found.iter_mut().find(|(name, _)| *name == group) {
            Some((_, list)) => list.push(scheme),
            None => found.push((group, vec![scheme])),
        }
    }
    found
}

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
        assert_eq!(
            light.colors.selection,
            Rgba8 {
                r: 0xc8,
                g: 0xdc,
                b: 0xdd,
                a: 255
            }
        );
    }

    #[test]
    fn modes_resolve_against_the_system_appearance() {
        assert_eq!(Mode::System.appearance(true), Appearance::Dark);
        assert_eq!(Mode::System.appearance(false), Appearance::Light);
        assert_eq!(Mode::Light.appearance(true), Appearance::Light);
        assert_eq!(Mode::Dark.appearance(false), Appearance::Dark);
        for mode in Mode::ALL {
            assert_eq!(Mode::parse(mode.id()), Some(mode));
        }
        assert_eq!(Mode::parse("sepia"), None);
    }

    #[test]
    fn colorschemes_are_only_found_for_their_own_appearance() {
        assert!(colorscheme_for(Appearance::Dark, "catppuccin-frappe").is_some());
        assert!(colorscheme_for(Appearance::Light, "catppuccin-frappe").is_none());
        assert!(colorscheme_for(Appearance::Light, "missing").is_none());
    }

    #[test]
    fn groups_list_every_scheme_of_the_appearance_once() {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let groups = colorscheme_groups(appearance);
            assert_eq!(groups[0].0, "");
            let listed: usize = groups.iter().map(|(_, list)| list.len()).sum();
            let expected = BUNDLED
                .iter()
                .filter(|s| s.appearance == appearance)
                .count();
            assert_eq!(listed, expected);
            assert!(listed > 0);
        }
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
