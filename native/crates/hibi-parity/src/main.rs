//! Phase 0 spike: draws the same text block as `native/spike/parity/page.html` renders in Hibi's
//! Electron, so the two can be compared pixel by pixel and box by box.
//! `cargo run -p hibi-parity -- --snap light.png --scene light --size 600x400 --scale 2 --settle`

use rune::{AppSpec, Color, Cx, El, Family, Span, TextStyle, col, rich, text};

const GEIST: &[u8] = include_bytes!("../../../assets/fonts/Geist-Variable.ttf");
const GEIST_MONO: &[u8] = include_bytes!("../../../assets/fonts/GeistMono-Variable.ttf");

#[derive(Default)]
struct State {
    dark: bool,
}

struct Palette {
    bg: Color,
    ink: Color,
    muted: Color,
    accent: Color,
}

/// Hibi's bundled `hibi-light` / `hibi-dark` tokens.
fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color::srgb(0x181818),
            ink: Color::srgb(0xe4e9e9),
            muted: Color::srgb(0x96a1a1),
            accent: Color::srgb(0x81cdd1),
        }
    } else {
        Palette {
            bg: Color::srgb(0xffffff),
            ink: Color::srgb(0x1b2021),
            muted: Color::srgb(0x596363),
            accent: Color::srgb(0x066166),
        }
    }
}

const SANS: Family = Family::Named("Geist");
const MONO: Family = Family::Named("Geist Mono");
/// `text-rendering: optimizeLegibility` turns on kerning and ligatures, as Parley does by default.
const H1: TextStyle = TextStyle::new(30.0, 600.0)
    .family(SANS)
    .lh(40.0)
    .tracking(-0.6);
const H2: TextStyle = TextStyle::new(24.0, 600.0)
    .family(SANS)
    .lh(32.0)
    .tracking(-0.48);
const BODY: TextStyle = TextStyle::new(16.0, 400.0).family(SANS).lh(26.0);
const SMALL: TextStyle = TextStyle::new(13.6, 400.0).family(SANS).lh(22.0);
const CODE: TextStyle = TextStyle::new(13.0, 400.0).family(MONO).lh(20.0);

const LINKS: &str = "YouTube v2 (see this ChatGPT rating umm) — 0123456789 ½ “quotes”";

fn view(s: &State, _: &mut Cx<State>) -> El {
    let p = palette(s.dark);
    let block = |content: &'static str, style: TextStyle, color: Color| {
        text(content).w_full().wrap().font(style).color(color)
    };
    let links = rich(
        LINKS,
        vec![
            Span::new(0, 10).color(p.accent),
            Span::new(36, 39).color(p.accent),
        ],
    )
    .w_full()
    .wrap()
    .font(BODY)
    .color(p.ink);
    col()
        .w_full()
        .h_full()
        .px(24.0)
        .py(24.0)
        .gap(8.0)
        .fill(p.bg)
        .child(block("College · 3", H1, p.ink).key("h1"))
        .child(block("it's seems best to either:", H2, p.ink).key("h2"))
        .child(
            block(
                "go deeper with pedagogy (maybe connect to physics, beyer? - idk how i'd do it...) and fix Wave AV ffi",
                BODY,
                p.ink,
            )
            .key("p1"),
        )
        .child(
            block(
                "prior to this, we talked abt complex exponentials and i think this video was a minor detour",
                SMALL,
                p.muted,
            )
            .key("p2"),
        )
        .child(links.key("p3"))
        .child(block("fn view(s: &State) -> El { col().gap(16.0) }", CODE, p.ink).key("code"))
}

fn main() {
    let age = rune::process_age().unwrap_or_default();
    let main_at = rune::time::now();
    rune::marks::mark("main.entered");
    let spec = AppSpec::<State> {
        scenes: &[("light", |s| s.dark = false), ("dark", |s| s.dark = true)],
        fonts: &[GEIST, GEIST_MONO],
        families: ("Geist", "Geist Mono"),
        ..AppSpec::new("Hibi parity", (600.0, 400.0), State::default, view)
    };
    let app = rune::App::new(spec);
    let handle = app.handle();
    // HIBI_LAUNCH_REPORT=1: print Rune's launch marks (µs since the process started) 300 ms after the
    // first frame, then quit after HIBI_QUIT_MS (if set), so a harness can time and sample the launch.
    let app = app.on_ready(move |_| {
        if rune::env::var("HIBI_LAUNCH_REPORT").is_none() {
            return;
        }
        let handle = handle.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            for (name, at) in rune::marks::marks() {
                println!(
                    "launch-mark {name} {}",
                    (age + at.saturating_duration_since(main_at)).as_micros()
                );
            }
            if let Some(ms) = rune::env::var("HIBI_QUIT_MS").and_then(|v| v.parse::<u64>().ok()) {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                handle.quit();
            }
        });
    });
    app.run();
}
