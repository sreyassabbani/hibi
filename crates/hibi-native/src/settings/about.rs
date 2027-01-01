//! The About and Credits pages (`HibiSettings.tsx`, `LicenseSettings.tsx`).

use hibi_theme::{BUNDLED, Colors, metrics, type_scale};
use rune::{El, Family, TextStyle, Tx, col, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, Kit};

use super::group;
use crate::session::State;
use crate::{SANS, UI, color, icons, ui};

const LINKS: [(&str, &str); 4] = [
    ("Docs", "https://docs.hibi.garden"),
    (
        "Report an issue",
        "https://github.com/schmayterling/hibi/issues",
    ),
    ("Contribute", "https://github.com/schmayterling/hibi"),
    ("Join the Discord", "https://discord.gg/v9r4cABUP2"),
];

/// The short revision of Rune this build is pinned to.
fn rune_revision() -> &'static str {
    include_str!("../../../../Cargo.toml")
        .split_once("rev = \"")
        .and_then(|(_, rest)| rest.get(..7))
        .unwrap_or("unknown")
}

pub fn about(theme: &Colors, k: &Kit, low: bool) -> El {
    let case = |text: &str| ui::case_names(low, text);
    let small = TextStyle::new(type_scale::SM, 400.0).family(SANS).lh(18.0);
    let identity = col()
        .w_full()
        .py(metrics::SPACE_4)
        .gap(metrics::SPACE_1)
        .child(
            text("Hibi")
                .font(
                    TextStyle::new(type_scale::HEADING, 600.0)
                        .family(SANS)
                        .lh(20.0),
                )
                .color(color(theme.ink)),
        )
        .child(
            text(format!(
                "{} {} · Rune {}",
                case("Native preview"),
                env!("CARGO_PKG_VERSION"),
                rune_revision()
            ))
            .key("about-version")
            .font(small)
            .color(color(theme.muted)),
        );
    let links = row()
        .key("about-links")
        .w_full()
        .py(metrics::SPACE_3)
        .gap(metrics::SPACE_2)
        .flex_wrap()
        .children(LINKS.map(|(label, url)| {
            Button::new(case(label))
                .variant(ButtonVariant::Ghost)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if let Err(err) = tx.open_url(url) {
                        s.ui.error = Some(format!("Couldn’t open {url}. {err:?}"));
                    }
                })
                .build(k)
        }))
        .child(
            Button::new(case("Credits and licenses"))
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State, _: &mut Tx| s.ui.section = super::Section::Credits)
                .build(k)
                .key("about-credits"),
        );
    group(theme, "about-group", vec![identity, links])
}

struct Credit {
    name: &'static str,
    license: &'static str,
    text: &'static str,
}

fn all() -> Vec<Credit> {
    let mut credits = vec![
        Credit {
            name: "Geist and Geist Mono",
            license: "OFL-1.1",
            text: include_str!("../../../../assets/fonts/Geist-OFL.txt"),
        },
        Credit {
            name: "Lucide",
            license: "ISC",
            text: include_str!("../../../../assets/Lucide-LICENSE.txt"),
        },
        Credit {
            name: "New Computer Modern",
            license: "GUST Font License",
            text: include_str!("../../../../assets/NewComputerModern-LICENSE.txt"),
        },
        Credit {
            name: "Lezer Markdown",
            license: "MIT",
            text: include_str!("../../../hibi-lezer-md/LEZER-LICENSES.txt"),
        },
    ];
    // Schemes of one family share a license, so each family is listed once.
    for scheme in BUNDLED {
        if !credits.iter().any(|c| c.text == scheme.license.text) {
            credits.push(Credit {
                name: scheme.group.unwrap_or(scheme.name),
                license: scheme.license.name,
                text: scheme.license.text,
            });
        }
    }
    credits
}

pub fn credits(s: &State, theme: &Colors, k: &Kit) -> El {
    let rows = all()
        .into_iter()
        .map(|credit| credit_row(s, credit, theme, k));
    group(theme, "credits-group", rows.collect())
}

fn credit_row(s: &State, credit: Credit, theme: &Colors, k: &Kit) -> El {
    let name = credit.name;
    let open = s.ui.credit == Some(name);
    let summary = row()
        .key(format!("credit-{name}"))
        .role("button")
        .label(format!("{name}, {}", credit.license))
        .focusable(true)
        .expanded(open)
        .w_full()
        .h(44.0)
        .gap(metrics::SPACE_2)
        .center_y()
        .on_press(move |s: &mut State, _: &mut Tx| {
            s.ui.credit = (s.ui.credit != Some(name)).then_some(name);
        })
        .child(
            icon(
                if open {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                },
                metrics::ICON_SIZE,
            )
            .color(k.c.icon_muted)
            .a11y_hidden(),
        )
        .child(text(name).font(UI).color(color(theme.ink)))
        .child(spacer())
        .child(text(credit.license).font(UI).color(color(theme.muted)));
    let mut entry = col().w_full().child(summary);
    if open {
        entry = entry.child(
            text(credit.text.trim_end())
                .key("credit-text")
                .font(
                    TextStyle::new(type_scale::XS, 400.0)
                        .family(Family::Named(type_scale::FONT_MONO))
                        .lh(16.5),
                )
                .color(color(theme.muted))
                .pb(metrics::SPACE_4)
                .wrap(),
        );
    }
    entry
}
