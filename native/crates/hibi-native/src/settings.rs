//! The Settings screen and the appearance state behind it.
//!
//! Electron's Settings is a full-window screen with a category sidebar and a content column of
//! grouped rows (`SettingsScreen.tsx`, `ColorschemeSettings.tsx`). Native keeps that layout: a
//! "Back to app" row and the categories on the left, rows in a bordered card on the right. Add a
//! category by extending [`Section`] and giving [`content`] an arm for it.

use std::cell::RefCell;
use std::path::PathBuf;

use hibi_theme::{Appearance, Colors, Colorscheme, Mode, colorscheme_groups, metrics, type_scale};
use rune::{ColorScheme, El, Icon, ScrollSpec, TextStyle, Tx, col, el, icon, row, spacer, text};
use rune_kit::shell::{Sidebar, SidebarRow};
use rune_kit::{
    Kit, SegmentedControl, Select, SelectAppearance, SelectOption, SelectState, Switch, glyphs,
};

use crate::prefs::{Autosave, Prefs};
use crate::session::State;
use crate::status::Counter;
use crate::{SANS, color};

static BACK: Icon = Icon {
    name: "hibi-arrow-left",
    view: 24.0,
    body: r#"<path d="m12 19-7-7 7-7M19 12H5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static PALETTE: Icon = Icon {
    name: "hibi-palette",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="13.5" cy="6.5" r=".5"/><circle cx="17.5" cy="10.5" r=".5"/><circle cx="8.5" cy="7.5" r=".5"/><circle cx="6.5" cy="12.5" r=".5"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"/></g>"#,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Editor,
}

impl Section {
    pub const ALL: [Self; 2] = [Self::Appearance, Self::Editor];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Appearance => "settings-appearance",
            Self::Editor => "settings-editor",
        }
    }

    fn icon(self) -> &'static Icon {
        match self {
            Self::Appearance => &PALETTE,
            Self::Editor => &glyphs::FILE_TEXT,
        }
    }
}

/// Everything the appearance feature keeps in [`State`].
pub struct Ui {
    pub prefs: Prefs,
    /// `HIBI_THEME` (or a capture scene) pins one scheme and ignores the saved choice.
    pub forced: Option<&'static str>,
    pub open: bool,
    pub section: Section,
    pub light_select: SelectState,
    pub dark_select: SelectState,
    autosave_select: SelectState,
    autosave_error: Option<String>,
    pub license: bool,
    /// The window appearance last handed to the platform, so it is only set when it changes.
    synced: Option<ColorScheme>,
    pub counter: RefCell<Counter>,
}

impl Ui {
    pub fn load(path: Option<PathBuf>) -> Self {
        Self::new(Prefs::load(path))
    }

    pub fn new(prefs: Prefs) -> Self {
        Self {
            prefs,
            forced: None,
            open: false,
            section: Section::Appearance,
            light_select: SelectState::new(),
            dark_select: SelectState::new(),
            autosave_select: SelectState::new(),
            autosave_error: None,
            license: false,
            synced: None,
            counter: RefCell::new(Counter::default()),
        }
    }

    /// The colorscheme the whole window paints with right now.
    pub fn scheme(&self, system_dark: bool) -> &'static Colorscheme {
        self.forced
            .and_then(hibi_theme::colorscheme)
            .unwrap_or_else(|| self.prefs.scheme(system_dark))
    }

    /// What the window frame, traffic lights and system menus should follow. A pinned scheme or
    /// an explicit mode decides it; System leaves it to the operating system.
    fn window_scheme(&self) -> ColorScheme {
        match (
            self.forced.and_then(hibi_theme::colorscheme),
            self.prefs.mode,
        ) {
            (Some(scheme), _) => match scheme.appearance {
                Appearance::Light => ColorScheme::Light,
                Appearance::Dark => ColorScheme::Dark,
            },
            (None, Mode::System) => ColorScheme::System,
            (None, Mode::Light) => ColorScheme::Light,
            (None, Mode::Dark) => ColorScheme::Dark,
        }
    }

    fn sync(&mut self, tx: &mut Tx) {
        let want = self.window_scheme();
        if self.synced != Some(want) {
            tx.set_color_scheme(want);
            self.synced = Some(want);
        }
    }
}

/// Keeps the window frame in step with the chosen appearance. Runs on the first frame and after
/// every handler.
pub fn poll(s: &mut State, _: f64, tx: &mut Tx) -> bool {
    s.ui.sync(tx);
    false
}

pub fn toggle(s: &mut State, tx: &mut Tx) {
    if s.ui.open {
        s.focus_active(tx);
    } else {
        s.find.hide();
        s.ui.open = true;
        tx.blur();
    }
}

fn save(s: &mut State) {
    if let Err(err) = s.ui.prefs.save() {
        s.error = Some(format!("Couldn’t save preferences. {err}"));
    }
}

fn set_mode(s: &mut State, mode: Mode, tx: &mut Tx) {
    // Recolor the whole window in one frame. A tween would pass through muddy in-between greys.
    tx.instant();
    s.ui.prefs.mode = mode;
    s.ui.sync(tx);
    save(s);
}

fn choose(s: &mut State, appearance: Appearance, id: &str, tx: &mut Tx) {
    if s.ui.prefs.set_scheme(appearance, id) {
        tx.instant();
        save(s);
    }
}

pub fn screen(s: &State, scheme: &Colorscheme, k: &Kit, overlays: &mut Vec<El>) -> El {
    let theme = &scheme.colors;
    row()
        .key("settings")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(color(theme.background))
        .child(sidebar(s, theme, k))
        .child(content(s, scheme, k, overlays))
}

fn sidebar(s: &State, theme: &Colors, k: &Kit) -> El {
    let back = SidebarRow::new("Back to app")
        .icon(&BACK)
        .height(metrics::SIDEBAR_ROW_HEIGHT)
        .on_select(toggle)
        .build(k)
        .key("settings-back")
        .radius(metrics::RADIUS_CONTROL)
        .pl(metrics::SPACE_2)
        .pr(metrics::SPACE_1);
    let mut list = Sidebar::new()
        .label("Settings categories")
        .inset(metrics::SPACE_2)
        .header_padding(metrics::SPACE_2, metrics::SPACE_2)
        .header(back);
    for section in Section::ALL {
        let selected = s.ui.section == section;
        let mut row = SidebarRow::new(section.label())
            .icon(section.icon())
            .height(metrics::SIDEBAR_ROW_HEIGHT)
            .selected(selected)
            .on_select(move |s: &mut State, _: &mut Tx| s.ui.section = section)
            .build(k)
            .key(section.key())
            .radius(metrics::RADIUS_CONTROL)
            .pl(metrics::SPACE_2)
            .pr(metrics::SPACE_1);
        if selected {
            row = row
                .hover(rune::Color::TRANSPARENT)
                .press(rune::Color::TRANSPARENT);
        }
        list = list.child(row);
    }
    row()
        .key("settings-sidebar")
        .h_full()
        .w(metrics::SIDEBAR_WIDTH)
        .fill(color(theme.sidebar))
        .child(list.build(k).w(metrics::SIDEBAR_WIDTH))
}

fn content(s: &State, scheme: &Colorscheme, k: &Kit, overlays: &mut Vec<El>) -> El {
    let theme = &scheme.colors;
    let heading = |label: &str| {
        text(label)
            .font(TextStyle::new(type_scale::HEADING, 500.0).family(SANS))
            .color(color(theme.ink))
            .mb(metrics::SPACE_4)
    };
    let page = match s.ui.section {
        Section::Appearance => col()
            .key("settings-page")
            .w_full()
            .child(heading("Appearance"))
            .child(appearance(s, scheme, k, overlays)),
        Section::Editor => col()
            .key("settings-page")
            .w_full()
            .child(heading("Saving"))
            .child(saving(s, theme, k, overlays)),
    };
    col()
        .key("settings-content")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(color(theme.background))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .items_center()
        .child(
            col()
                .w_full()
                .max_w(800.0 + 2.0 * 28.0)
                .px(28.0)
                .pt(metrics::SPACE_5)
                .pb(36.0)
                .child(page),
        )
}

fn set_autosave(s: &mut State, autosave: Autosave) {
    let mut prefs = s.ui.prefs.clone();
    prefs.autosave = autosave;
    match prefs.save() {
        Ok(()) => {
            s.ui.prefs = prefs;
            s.ui.autosave_error = None;
        }
        Err(err) => {
            s.ui.autosave_error = Some(format!("Couldn’t change autosave settings. {err}"));
        }
    }
}

fn saving(s: &State, theme: &Colors, k: &Kit, overlays: &mut Vec<El>) -> El {
    let autosave = s.ui.prefs.autosave;
    let toggle = Switch::new(autosave.enabled)
        .label("Autosave")
        .hide_label()
        .on_toggle(|s: &mut State| {
            let current = s.ui.prefs.autosave;
            set_autosave(
                s,
                Autosave {
                    enabled: !current.enabled,
                    ..current
                },
            );
        })
        .build(k)
        .key("autosave-enabled");
    let delay = Select::options(
        "autosave-delay",
        Autosave::DELAYS.map(|seconds| {
            let suffix = if seconds == 1 { "second" } else { "seconds" };
            SelectOption::new(seconds.to_string(), format!("{seconds} {suffix}"))
        }),
    )
    .label("Save after")
    .current(Some(&autosave.delay.to_string()))
    .disabled(!autosave.enabled)
    .appearance(SelectAppearance::Field)
    .width(144.0)
    .open_state(&s.ui.autosave_select, |s: &mut State| {
        &mut s.ui.autosave_select
    })
    .on_choose(|s: &mut State, id: &str, _: &mut Tx| {
        if let Ok(delay) = id.parse()
            && Autosave::DELAYS.contains(&delay)
        {
            set_autosave(
                s,
                Autosave {
                    delay,
                    ..s.ui.prefs.autosave
                },
            );
        }
    })
    .build(k, overlays);
    let mut group = col()
        .key("saving-group")
        .w_full()
        .px(metrics::SPACE_4)
        .fill(color(theme.surface))
        .border(1.0, color(theme.border))
        .radius(metrics::RADIUS_CONTROL)
        .child(setting(
            theme,
            "autosave-row",
            "Autosave",
            "Save new drafts once before using autosave.".into(),
            toggle,
        ))
        .child(divider(theme, "saving-divider".into()))
        .child(setting(
            theme,
            "save-after-row",
            "Save after",
            String::new(),
            delay,
        ));
    if let Some(error) = &s.ui.autosave_error {
        group = group.child(
            text(error)
                .key("autosave-error")
                .role("status")
                .color(color(theme.status_danger))
                .wrap(),
        );
    }
    group
}

/// A row of the grouped card: label and description on the left, the control on the right.
fn setting(theme: &Colors, key: &str, label: &str, description: String, control: El) -> El {
    row()
        .key(key)
        .w_full()
        .min_h(68.0)
        .py(14.0)
        .gap(metrics::SPACE_5)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(label)
                        .font(TextStyle::new(type_scale::UI, 500.0).family(SANS).lh(18.0))
                        .color(color(theme.ink)),
                )
                .children((!description.is_empty()).then(|| {
                    text(description)
                        .font(TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8))
                        .color(color(theme.muted))
                        .wrap()
                })),
        )
        .child(control)
}

fn divider(theme: &Colors, key: String) -> El {
    el().key(key)
        .w_full()
        .h(1.0)
        .fill(color(theme.border))
        .a11y_hidden()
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
        .label(format!("{} colorscheme", Mode::from(appearance).label()))
        .current(Some(selected.id))
        .appearance(SelectAppearance::Field)
        .width(200.0)
        .open_state(state, move |s: &mut State| match appearance {
            Appearance::Light => &mut s.ui.light_select,
            Appearance::Dark => &mut s.ui.dark_select,
        })
        .on_choose(move |s: &mut State, id: &str, tx: &mut Tx| choose(s, appearance, id, tx))
        .build(k, overlays);
    row()
        .key(format!("{key}-choice"))
        .gap(metrics::SPACE_2)
        .center_y()
        .child(swatches(selected))
        .child(select)
}

fn appearance(s: &State, active: &Colorscheme, k: &Kit, overlays: &mut Vec<El>) -> El {
    let theme = &active.colors;
    let modes = Mode::ALL.map(Mode::label);
    let mode = SegmentedControl::new(&modes, Mode::ALL.iter().position(|m| *m == s.ui.prefs.mode))
        .label("Appearance")
        .width(Some(240.0))
        .segment_key(0, "mode-system")
        .segment_key(1, "mode-light")
        .segment_key(2, "mode-dark")
        .on_pick(|s: &mut State, i: usize, tx: &mut Tx| set_mode(s, Mode::ALL[i], tx))
        .build(k)
        .key("mode");

    let scheme_row = |appearance: Appearance, overlays: &mut Vec<El>| {
        let selected = s.ui.prefs.scheme_for(appearance);
        let label = format!("{} colorscheme", Mode::from(appearance).label());
        setting(
            theme,
            &format!("{}-row", appearance.id()),
            &label,
            format!("{} · {}", selected.author, selected.license.name),
            scheme_select(s, k, overlays, appearance),
        )
    };
    let card = col()
        .key("appearance-group")
        .w_full()
        .px(metrics::SPACE_4)
        .fill(color(theme.surface))
        .border(1.0, color(theme.border))
        .radius(metrics::RADIUS_CONTROL)
        .child(setting(
            theme,
            "mode-row",
            "Appearance",
            "Match your computer’s appearance or choose light or dark.".into(),
            mode,
        ))
        .child(divider(theme, "divider-1".into()))
        .child(scheme_row(Appearance::Light, overlays))
        .child(divider(theme, "divider-2".into()))
        .child(scheme_row(Appearance::Dark, overlays));
    col()
        .key("appearance")
        .w_full()
        .child(card)
        .child(license(s, active, k))
}

/// Electron's collapsed "license and credits" details for the colorscheme in use.
fn license(s: &State, active: &Colorscheme, k: &Kit) -> El {
    let theme = &active.colors;
    let muted = TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(16.8);
    let open = s.ui.license;
    let summary = row()
        .key("license-toggle")
        .role("button")
        .label(format!("{} · license and credits", active.name))
        .focusable(true)
        .gap(metrics::SPACE_1)
        .center_y()
        .h(24.0)
        .radius(metrics::RADIUS_CONTROL)
        .on_press(|s: &mut State, _: &mut Tx| s.ui.license = !s.ui.license)
        .child(
            icon(
                if open {
                    &glyphs::CHEVRON_DOWN
                } else {
                    &glyphs::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(k.c.icon_muted)
            .a11y_hidden(),
        )
        .child(
            text(format!("{} · license and credits", active.name))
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
