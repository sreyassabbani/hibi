//! The look shared by every screen: Rune Kit dressed in Hibi's tokens, and the few pieces of
//! interface that more than one screen draws.

use std::ops::Range;

use hibi_theme::{Appearance, Colors, Colorscheme, Rgba8, metrics, motion, type_scale};
use rune::{
    Anim, Blend, Color, Curve, Easing, El, Icon, Shadow, Span, SpanBox, SpanStyle, TextStyle,
    Velocity, el, icon, row,
};
use rune_kit::{
    Button, ButtonVariant, DialogMetrics, KeybindMetrics, Kit, MenuMetrics, Palette,
    PopupRowMetrics, Select, StateColors,
};

use crate::{SANS, UI, color};

pub fn ease_out(ms: f32) -> Curve {
    let motion::CubicBezier(a, b, c, d) = motion::EASE_OUT_TOKEN;
    Curve::tween(ms / 1000.0, Easing::cubic(a, b, c, d))
}

fn status(value: Rgba8) -> StateColors {
    let ink = color(value);
    StateColors {
        bg: ink.alpha(0.12),
        fg: ink,
        border: ink.alpha(0.4),
        icon: ink,
    }
}

/// The fill under a hovered row or control. Frappé shares its hover and active tokens, so the
/// solid fill stays reserved for selection.
fn hover(theme: &Colors) -> Color {
    if theme.hover == theme.active {
        color(theme.active).alpha(0.5)
    } else if theme.hover == theme.surface {
        color(theme.active).alpha(0.4)
    } else {
        color(theme.hover)
    }
}

/// The opaque fills of a tab that isn't the current one, at rest and under the pointer. The
/// resting one is the usual hover colour, and hover goes halfway from it to the current tab's.
pub fn idle_tab(theme: &Colors) -> (Color, Color) {
    let rest = blend(color(theme.background), hover(theme), 1.0);
    (rest, blend(rest, color(theme.active), 0.5))
}

/// A see-through tint that turns a resting tab's fill into the current tab's, so it can
/// pass over other tabs without hiding their titles.
pub fn tab_tint(theme: &Colors) -> Color {
    let (under, to) = (idle_tab(theme).0, color(theme.active));
    let channels = [(under.r, to.r), (under.g, to.g), (under.b, to.b)];
    // The faintest tint that can still reach the colour, so what it passes over stays legible.
    let alpha = channels
        .iter()
        .map(|&(under, to)| {
            let room = if to > under { 1.0 - under } else { under };
            (to - under).abs() / room.max(f32::EPSILON)
        })
        .fold(0.08, f32::max)
        .min(1.0);
    let [r, g, b] = channels.map(|(under, to)| (under + (to - under) / alpha).clamp(0.0, 1.0));
    Color { r, g, b, a: alpha }
}

/// A range uses the same tint on every tab. A lighter accent needs less of
/// the mix on dark backgrounds to keep the titles legible.
pub fn picked_tab(theme: &Colors) -> Color {
    let rest = idle_tab(theme).0;
    let accent = color(theme.accent);
    let strength = if accent.luminance() > rest.luminance() {
        0.14
    } else {
        0.22
    };
    blend(rest, accent, strength)
}

/// `top` at `amount` of its alpha painted over the opaque `under`.
fn blend(under: Color, top: Color, amount: f32) -> Color {
    let a = top.a * amount;
    let mix = |under: f32, top: f32| under + (top - under) * a;
    Color {
        r: mix(under.r, top.r),
        g: mix(under.g, top.g),
        b: mix(under.b, top.b),
        a: 1.0,
    }
}

// Every field is named, without a `..` fallback: a colour left to Rune's neutral theme shows up
// as an off-palette grey box, so a colour Rune adds later has to be chosen here too.
fn palette(theme: &Colors) -> Palette {
    let background = color(theme.background);
    let surface = color(theme.surface);
    let ink = color(theme.ink);
    let muted = color(theme.muted);
    let accent = color(theme.accent);
    let border = color(theme.border);
    let active = color(theme.active);
    let hover = hover(theme);
    Palette {
        page: background,
        bg_base: background,
        bg_deep: surface,
        layer_01: surface,
        layer_02: background,
        layer_03: background,
        layer_04: border,
        bg_inverse: ink,
        bg_contrast: ink,
        bg_button_neutral: surface,
        bg_icon_button_contrast: ink,
        bg_accent: accent,
        submit_highlight: background.alpha(0.2),
        submit_hover: background.alpha(0.12),
        submit_fg: background,
        submit_icon: background,
        text_base: ink,
        text_muted: muted,
        text_faint: muted,
        text_inverse: background,
        text_contrast: background,
        text_accent: accent,
        icon_base: ink,
        icon_muted: muted,
        icon_faint: muted,
        icon_inverse: background,
        icon_contrast: background,
        icon_accent: accent,
        border_muted: border,
        border_base: border,
        border_strong: border,
        border_focus: accent,
        hover,
        pressed: active,
        contrast_hover: background.alpha(0.1),
        contrast_pressed: background.alpha(0.2),
        scrim: color(theme.overlay),
        depth_top: Color::TRANSPARENT,
        depth_bottom: Color::TRANSPARENT,
        white: Color::WHITE,
        black: Color::BLACK,
        knob: ink,
        knob_on: background,
        success: status(theme.status_success),
        warning: status(theme.status_warning),
        danger: status(theme.status_danger),
        info: status(theme.status_info),
        surface_base: surface,
        surface_weak: surface,
        surface_hover: hover,
        surface_raised: surface,
        surface_raised_base: surface,
        surface_raised_hover: hover,
        surface_float: surface,
        surface_disabled: surface,
        border_weak: border,
        border_hover: border,
        border_active: accent,
        border_disabled: border,
        text_strong: ink,
        text_weak: muted,
        text_invert_strong: background,
        icon_weaker: muted,
        std_border: border,
        std_icon: muted,
        std_icon_invert: background,
        std_icon_strong: ink,
        std_text: ink,
    }
}

/// Rune Kit's controls in Hibi's metrics and the active colorscheme.
pub fn kit(scheme: &Colorscheme) -> Kit {
    let theme = &scheme.colors;
    let border = color(theme.border);
    let mut k = Kit::neutral(scheme.appearance == Appearance::Dark);
    k.c = palette(theme);
    k.glyph = crate::icons::GLYPHS;
    k.ty.ui = UI;
    k.ty.ui_compact = UI;
    k.ty.ui_medium = UI;
    k.radius.md = metrics::RADIUS_CONTROL;
    k.radius.lg = metrics::RADIUS_CONTROL;
    // Menus and dialogs cast one soft shadow in the theme's overlay colour. Their outline is a
    // real border, so no ring sits in the shadow.
    let shadow = vec![Shadow {
        y: 8.0,
        blur: 24.0,
        color: color(theme.overlay),
        ..Shadow::default()
    }];
    k.elevation.floating = shadow.clone();
    k.elevation.md = shadow.clone();
    k.elevation.overlay = shadow;
    // Fields and buttons sit flat inside a one-pixel outline.
    let outline = vec![Shadow {
        spread: 1.0,
        color: border,
        ..Shadow::default()
    }];
    k.elevation = k.elevation.with_input(outline.clone());
    k.elevation.button_neutral = outline.clone();
    k.elevation.raised = outline;
    k.elevation.button_contrast = Vec::new();
    k.metrics.keybind = Some(KeybindMetrics {
        height: metrics::KEY_HEIGHT,
        padding_x: 5.0,
        border_width: 1.0,
        border_color: border,
        radius: metrics::RADIUS_CONTROL,
        label: TextStyle::new(type_scale::XS, 400.0).family(SANS).lh(14.0),
        fill: Some(color(theme.background)),
        text_color: Some(color(theme.muted)),
    });
    k.metrics.menu = Some(MenuMetrics {
        padding: metrics::MENU_PADDING,
        separator_above: metrics::SPACE_1,
        separator_below: metrics::SPACE_1,
        border_width: 1.0,
        border_color: Some(border),
        ..MenuMetrics::kit(&k)
    });
    k.metrics.popup_row = Some(PopupRowMetrics {
        height: metrics::CONTROL_HEIGHT,
        radius: metrics::RADIUS_CONTROL,
        ..PopupRowMetrics::kit(&k)
    });
    k.metrics.dialog = Some(DialogMetrics {
        radius: metrics::RADIUS_POPOVER,
        border_width: 1.0,
        border_color: Some(border),
        ..DialogMetrics::kit(&k)
    });
    k
}

/// A copy of `k` for floating menus so their outer frame is concentric with their padded rows:
/// `RADIUS_POPOVER (10) = RADIUS_CONTROL (6) + MENU_PADDING (4)`. A border takes no room of its
/// own, so it is inside the padding.
pub fn menu_kit(k: &Kit) -> Kit {
    let mut menu = k.clone();
    menu.radius.md = metrics::RADIUS_POPOVER;
    menu.radius.lg = metrics::RADIUS_POPOVER;
    menu
}

/// The mark of a note with unsaved changes in a list, the size of the one Rune Kit puts on a tab.
pub fn unsaved_dot(k: &Kit) -> El {
    let side = k.text_size(7.0);
    el().size(side, side)
        .radius(side / 2.0)
        .fill(k.c.bg_accent)
        .label("Unsaved changes")
}

/// A copy of `k` for toasts. Rune Kit draws a toast without a border, so this one takes its
/// outline from the elevation, and sits on the page colour: the surface colour is darker than the
/// page, which makes a card read as a smudge inside its shadow.
pub fn toast_kit(k: &Kit, theme: &Colors) -> Kit {
    let mut toast = k.clone();
    toast.c.layer_01 = color(theme.background);
    let ring = Shadow {
        spread: 1.0,
        color: color(theme.border),
        ..Shadow::default()
    };
    let soft = Shadow {
        y: 4.0,
        blur: 12.0,
        color: color(theme.overlay).alpha(0.18),
        ..Shadow::default()
    };
    toast.elevation.floating = vec![soft, ring];
    toast
}

pub fn select(control: Select, k: &Kit, overlays: &mut Vec<El>) -> El {
    let mut listbox = k.clone();
    // Rune insets the options by four points and draws the listbox without a border.
    listbox.radius.md = metrics::RADIUS_CONTROL + metrics::MENU_PADDING;
    control
        .build(&listbox, overlays)
        .radius(metrics::RADIUS_CONTROL)
}

/// Destructive buttons share the theme's danger ink and a tinted hover surface.
pub fn danger_button(k: &Kit, label: &str) -> Button {
    let danger = k.c.danger;
    Button::new(label)
        .variant(ButtonVariant::Danger)
        .skin_with(move |skin| skin.hover(danger.bg).pressed(danger.border))
}

/// Transforms interface copy to lowercase when the **Lowercase interface** setting is on.
pub fn case(lower: bool, text: impl Into<String>) -> String {
    let text = text.into();
    if lower { text.to_lowercase() } else { text }
}

/// Words that keep their capitals in the lowercase interface: names of things.
pub const NAMES: &[&str] = &[
    "Discord", "Finder", "GB", "Git", "GitHub", "HTML", "HTTPS", "Helix", "Hibi", "JSON", "LaTeX",
    "MB", "Mac", "Markdown", "Nix", "PDF", "Pandoc", "Rune", "SSH", "TeX", "Tectonic", "Typst",
    "URL", "Vim", "macOS",
];
/// Names of more than one word.
const PHRASES: &[&str] = &["Login Items", "System Settings"];

/// [`case`] for a line that may name something: a name, and the key of a shortcut, stay as written.
pub fn case_names(lower: bool, text: impl Into<String>) -> String {
    let text = text.into();
    if !lower {
        return text;
    }
    let mut cased = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(first) = rest.chars().next() {
        let word = rest
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(rest.len());
        if word == 0 {
            cased.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let (word, after) = rest.split_at(word);
        if NAMES.contains(&word) || cased.ends_with(['⌘', '⇧', '⌥', '⌃']) {
            cased.push_str(word);
        } else {
            cased.push_str(&word.to_lowercase());
        }
        rest = after;
    }
    for phrase in PHRASES {
        cased = cased.replace(&phrase.to_lowercase(), phrase);
    }
    cased
}

/// Shows `range` of a text element as code inside a sentence: small monospace in a chip.
///
/// The chip is a [`SpanBox`], whose padding takes up room in the line. A `Span::bg` only paints
/// wider than its text, so its chip covers the space on each side and touches the next word.
pub fn code(text: El, range: Range<usize>, theme: &Colors) -> El {
    let chip = SpanBox::new()
        .bg(color(theme.muted).alpha(0.14))
        .pad(4.0)
        .radius(4.0);
    monospace(text, &range, color(theme.ink)).span_box(range, chip)
}

/// Shows `range` of a text element as a path: small grey monospace, with no chip. For a path that
/// is there for reference, beside the name or label it belongs to.
pub fn path(text: El, range: Range<usize>, theme: &Colors) -> El {
    monospace(text, &range, color(theme.muted).alpha(0.75))
}

fn monospace(text: El, range: &Range<usize>, ink: Color) -> El {
    text.spans([Span::new(range.start, range.end)
        .mono()
        .size(type_scale::XS)
        .color(ink)])
        .span_styles([SpanStyle::new(range.start, range.end).family(type_scale::FONT_MONO)])
}

/// How a highlight moves: a CSS transition. An interrupted one starts again from where it is.
/// Rune's default adds each new glide to the unfinished ones, so under a wiggling pointer the
/// highlight keeps leaning the old way and feels like it's on a spring.
pub fn glide() -> Anim {
    Anim {
        velocity: Velocity::Zero,
        blend: Blend::Proportional,
        ..Anim::new(ease_out(motion::SELECTION_MS))
    }
}

/// Puts the shared selection highlight behind `item`, the selected one of a list.
///
/// Every list in the app keeps one highlight per `name`. When the selection moves, that highlight
/// slides from the old item to the new one over 180 ms (`--motion-selection`) instead of each
/// item blinking its own fill. The selected item paints before its siblings so the moving
/// highlight passes under every other label. Reduce Motion places it directly.
pub fn selected(item: El, name: &'static str, fill: Color, radius: f32) -> El {
    item.fill(Color::TRANSPARENT)
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .paint_order(-1)
        .child(
            el().key(name)
                .matched(name)
                .matched_in_place()
                .matched_motion(glide())
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .paint_order(-1)
                .radius(radius)
                .fill(fill)
                .a11y_hidden()
                .inert(),
        )
}

/// Whether `name` is a Markdown file ending in `.md` (ASCII case-insensitive).
pub fn is_md(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.len() > 3 && base[base.len() - 3..].eq_ignore_ascii_case(".md")
}

/// The name shown in tabs and sidebars, stripping `.md` when `hide_md` is on.
pub fn display_name(name: &str, hide_md: bool) -> &str {
    if hide_md && is_md(name) {
        &name[..name.len() - 3]
    } else {
        name
    }
}

/// An icon button for bars and headers, with its label as the tooltip.
pub fn tool(key: &str, label: &str, glyph: &'static Icon, on: bool, k: &Kit) -> El {
    untipped_tool(key, label, glyph, on, k).help(label)
}

/// [`tool`] for a caller that draws its own tooltip.
pub fn untipped_tool(key: &str, label: &str, glyph: &'static Icon, on: bool, k: &Kit) -> El {
    let button = row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(26.0, 26.0)
        .center()
        .radius(metrics::RADIUS_CONTROL)
        .child(
            icon(glyph, metrics::ICON_SIZE)
                .color(k.c.icon_base)
                .a11y_hidden(),
        );
    if on {
        button.fill(k.c.pressed).a11y_selected(true)
    } else {
        button.hover(k.c.hover).press_fill(k.c.pressed)
    }
}
