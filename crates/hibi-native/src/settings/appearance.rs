//! The Appearance page: the window mode and the light and dark colorschemes.

use hibi_theme::{Appearance, Colorscheme, Mode, colorscheme_groups, metrics, type_scale};
use hibi_workspace::settings::Place;
use rune::{El, TextStyle, Tx, col, el, icon, row, spacer, text};
use rune_kit::{Kit, SegmentedControl, Select, SelectAppearance, SelectOption, Switch};

use super::{change, group, setting, subheading, toggle_row};
use crate::session::State;
use crate::{SANS, color, icons, ui};

fn set_mode(s: &mut State, mode: Mode, tx: &mut Tx) {
    if change(s, |prefs| prefs.mode = mode) {
        // Recolor the whole window in one frame. A tween would pass through muddy greys.
        tx.instant();
        let daily_notes = crate::daily::enabled(s);
        let selection = crate::history::selected(s);
        let update = s.update.waiting();
        s.ui.sync(daily_notes, selection, update, tx);
    }
}

fn choose(s: &mut State, appearance: Appearance, id: &str, tx: &mut Tx) {
    if change(s, |prefs| {
        prefs.set_scheme(appearance, id);
    }) {
        tx.instant();
    }
}

fn swatches(scheme: &Colorscheme) -> El {
    let c = &scheme.colors;
    let mut strip = row().key("swatches").gap(3.0).a11y_hidden();
    for (name, value) in [
        ("background", c.background),
        ("surface", c.surface),
        ("ink", c.ink),
        ("accent", c.accent),
    ] {
        strip = strip.child(
            el().key(name)
                .size(12.0, 12.0)
                .radius(metrics::RADIUS_CONTROL)
                .fill(color(value))
                .border(1.0, color(c.border)),
        );
    }
    strip
}

fn scheme_select(s: &State, k: &Kit, overlays: &mut Vec<El>, appearance: Appearance) -> El {
    let (key, state) = match appearance {
        Appearance::Light => ("light-scheme", &s.ui.light_select),
        Appearance::Dark => ("dark-scheme", &s.ui.dark_select),
    };
    let selected = s.ui.prefs.scheme_for(appearance);
    let mut options = Vec::new();
    for (group, list) in colorscheme_groups(appearance) {
        for scheme in list {
            let option = SelectOption::new(scheme.id, scheme.name);
            options.push(if group.is_empty() {
                option
            } else {
                option.group(group)
            });
        }
    }
    let select = Select::options(key, options)
        .label(ui::case_names(
            s.ui.prefs.lowercase_ui,
            format!("{} colorscheme", Mode::from(appearance).label()),
        ))
        .current(Some(selected.id))
        .appearance(SelectAppearance::Field)
        .width(200.0)
        .open_state(state, move |s: &mut State| match appearance {
            Appearance::Light => &mut s.ui.light_select,
            Appearance::Dark => &mut s.ui.dark_select,
        })
        .on_choose(move |s: &mut State, id: &str, tx: &mut Tx| choose(s, appearance, id, tx));
    let select = crate::ui::select(select, k, overlays);
    row()
        .key(format!("{key}-choice"))
        .gap(metrics::SPACE_2)
        .center_y()
        .child(swatches(selected))
        .child(select)
}

pub fn appearance(s: &State, active: &Colorscheme, k: &Kit, overlays: &mut Vec<El>) -> El {
    let theme = &active.colors;
    let lower = s.ui.prefs.lowercase_ui;
    let modes = Mode::ALL.map(|m| ui::case_names(lower, m.label()));
    let mode_labels: Vec<&str> = modes.iter().map(String::as_str).collect();
    let mode = SegmentedControl::new(
        &mode_labels,
        Mode::ALL.iter().position(|m| *m == s.ui.prefs.mode),
    )
    .label(ui::case_names(lower, "Appearance"))
    .width(Some(240.0))
    .segment_key(0, "mode-system")
    .segment_key(1, "mode-light")
    .segment_key(2, "mode-dark")
    .on_pick(|s: &mut State, i: usize, tx: &mut Tx| set_mode(s, Mode::ALL[i], tx))
    .build(k)
    .key("mode");

    let scheme_row = |appearance: Appearance, overlays: &mut Vec<El>| {
        let selected = s.ui.prefs.scheme_for(appearance);
        let label = ui::case_names(
            lower,
            format!("{} colorscheme", Mode::from(appearance).label()),
        );
        setting(
            theme,
            &format!("{}-row", appearance.id()),
            &label,
            format!("{} · {}", selected.author, selected.license.name),
            super::from_config::control(
                s,
                k,
                Place::General(match appearance {
                    Appearance::Light => "colorscheme.light",
                    Appearance::Dark => "colorscheme.dark",
                }),
                scheme_select(s, k, overlays, appearance),
            ),
        )
    };
    let rows = vec![
        setting(
            theme,
            "mode-row",
            &ui::case_names(lower, "Appearance"),
            ui::case_names(
                lower,
                "Match your computer’s appearance or choose light or dark.",
            ),
            super::from_config::control(s, k, Place::General("colorscheme.mode"), mode),
        ),
        scheme_row(Appearance::Light, overlays),
        scheme_row(Appearance::Dark, overlays),
    ];
    let zen_description = "Hide navigation, tabs and the status bar while writing.";
    let zen = Switch::new(s.zen)
        .label(ui::case_names(s.ui.prefs.lowercase_ui, "Zen mode"))
        .hide_label()
        .on_toggle(|s: &mut State| s.zen = !s.zen)
        .build(k)
        .key("zen-mode");
    let lower = s.ui.prefs.lowercase_ui;
    let row = |label: &str| ui::case_names(lower, label);
    col()
        .key("appearance")
        .w_full()
        .child(subheading(theme, &row("Interface text")))
        .child(
            group(
                theme,
                "interface-text-group",
                vec![
                    toggle_row(
                        s,
                        theme,
                        k,
                        "lowercase-interface",
                        "Lowercase interface",
                        "Show buttons, menus, and settings in lowercase. Note content keeps its casing.",
                        |p| &mut p.lowercase_ui,
                    ),
                    toggle_row(
                        s,
                        theme,
                        k,
                        "hide-md-extensions",
                        "Hide .md extensions",
                        "Show Markdown note titles without .md in tabs and sidebars.",
                        |p| &mut p.hide_md_extensions,
                    ),
                    toggle_row(
                        s,
                        theme,
                        k,
                        "hide-md-icons",
                        "Hide .md file icons",
                        "Show Markdown notes without a repeated page icon in tabs and sidebars.",
                        |p| &mut p.hide_md_icons,
                    ),
                ],
            )
            .mb(metrics::SPACE_5),
        )
        .child(subheading(theme, &row("Colors")))
        .child(group(theme, "appearance-group", rows))
        .child(license(s, active, k))
        .child(subheading(theme, &row("Window")))
        .child(group(
            theme,
            "window-group",
            vec![
                toggle_row(
                    s,
                    theme,
                    k,
                    "status-bar",
                    "Status bar",
                    "Show word and character counts under the note.",
                    |p| &mut p.status_bar,
                ),
                toggle_row(
                    s,
                    theme,
                    k,
                    "focus-outlines",
                    "Focus outlines",
                    "Show a border around focused buttons, links, and navigation.",
                    |p| &mut p.focus_outlines,
                ),
                toggle_row(
                    s,
                    theme,
                    k,
                    "smooth-cursor",
                    "Smooth cursor",
                    "Fade the cursor instead of blinking it.",
                    |p| &mut p.editor.smooth_cursor,
                ),
                setting(
                    theme,
                    "setting-zen-mode",
                    &row("Zen mode"),
                    row(zen_description),
                    zen,
                ),
            ],
        ))
}

/// Electron's collapsed "license and credits" details for the colorscheme in use.
fn license(s: &State, active: &Colorscheme, k: &Kit) -> El {
    let theme = &active.colors;
    let muted = TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8);
    let open = s.ui.license;
    let summary = row()
        .key("license-toggle")
        .role("button")
        .label(format!(
            "{} · {}",
            active.name,
            ui::case_names(s.ui.prefs.lowercase_ui, "license and credits")
        ))
        .focusable(true)
        .gap(metrics::SPACE_1)
        .center_y()
        .h(24.0)
        .radius(metrics::RADIUS_CONTROL)
        .on_press(|s: &mut State, _: &mut Tx| s.ui.license = !s.ui.license)
        .child(
            icon(
                if open {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(k.c.icon_muted)
            .a11y_hidden(),
        )
        .child(
            text(format!(
                "{} · {}",
                active.name,
                ui::case_names(s.ui.prefs.lowercase_ui, "license and credits")
            ))
            .font(muted)
            .color(color(theme.muted))
            .a11y_hidden(),
        )
        .child(spacer());
    let mut block = col()
        .key("license")
        .w_full()
        .mt(metrics::SPACE_3)
        .mb(metrics::SPACE_5)
        .child(summary);
    if open {
        block = block
            .child(
                text(format!("{} · {}", active.author, active.license.name))
                    .font(muted)
                    .color(color(theme.muted))
                    .mt(metrics::SPACE_3),
            )
            .child(
                col()
                    .key("license-text")
                    .w_full()
                    .mt(metrics::SPACE_3)
                    .padding(metrics::SPACE_3)
                    .fill(color(theme.surface))
                    .radius(metrics::RADIUS_CONTROL)
                    .child(
                        text(active.license.text.trim_end())
                            .font(
                                TextStyle::new(type_scale::XS, 400.0)
                                    .family(rune::Family::Named(type_scale::FONT_MONO))
                                    .lh(16.5),
                            )
                            .color(color(theme.ink))
                            .wrap(),
                    ),
            );
        if let Some(source) = active.license.source {
            block = block.child(
                text(source)
                    .font(muted)
                    .color(color(theme.muted))
                    .mt(metrics::SPACE_2)
                    .wrap(),
            );
        }
    }
    block
}
