# Phase 0 spike results (2026-12-19, M4, macOS, Rune `98390fee`)

## Text parity: Electron (Chromium) vs Rune on the same page

Fixture: `spike/parity/page.html` (Hibi's type styles: H1 30/600/−0.6, H2 24/600/−0.48, body 16/26, small 13.6/22, Geist Mono 13/20; hibi-light and hibi-dark). Rendered at 600×400 points, 2×. The Electron side runs Hibi's own Electron with `-webkit-font-smoothing: antialiased` and `text-rendering: optimizeLegibility`. The Rune side is `crates/hibi-parity`, using the same Geist variable TTFs. Compared with `tools/pixel-diff.mjs` and `tools/ink-diff.mjs`.

| Check | Result |
|---|---|
| Block boxes (x, y, w, h) for all 6 blocks, Rune `--tree` vs Electron `getBoundingClientRect` | **Identical**, including line wrapping (same line counts and break points) |
| Line ink extents (first and last inked device pixel per line) | Identical, within ±1 device px |
| Total ink per line (stroke weight and gamma), light | ratio 0.994–1.003 (1.045 on the muted line) |
| Glyph placement drift per line, light, `windfoil-chromium` | centroid within 0.01–0.21 device px |
| Ink pixels within 32/255, light, `windfoil-chromium` | **97.2%** (identical 44%, within 8 77%) |
| Same, light, `off` (CoreGraphics without smoothing) | 77% (sub-pixel placement drifts 0.2–0.6 px) |
| Same, dark, `windfoil-chromium` | 78%: **light-on-dark gamma doesn't match yet** |
| Links line (`—`, `½`, curly quotes) | 3.8 px drift: glyph fallback or advance difference to chase |

Electron's reference is deterministic: two captures differ by 0 pixels.

**Read:** layout and line breaking already match. Glyph rasterization and placement match closely on light backgrounds in Rune's `WindfoilChromium` mode. Two concrete gaps: Skia's gamma for light text on dark backgrounds, and font fallback for characters Geist lacks. Both are narrow, fixable problems, either by tuning the mode or with a small pinned-fork patch or upstream issue. They don't block the port.

## Launch and footprint (real window, 7 launches, from process start)

| Milestone | Median |
|---|---|
| window created | ~160 ms |
| first frame presented | ~175 ms |
| input ready | ~280 ms |
| RSS at 1.2 s | **~89 MB** |

Electron Hibi today: 792 ms warm to editable, ~505 MB RSS (bare Electron: 452 ms, ~360 MB). This page is static text, not the full app, so Hibi's own startup work (workspace, document, editor) still has to be added on top.

Binary: 52 MB, **42 MB stripped**, with *all* Rune default features (media, PDF preview, spellcheck…). It needs feature pruning to reach ≤ 30 MB.

Build: cold release build of Rune ~7 min; incremental rebuild of the app crate **12.5 s**.

## Not measured yet

- Typing latency (input → present). It needs the editor viewport.
- IME and VoiceOver in a document-backed editor.
- KaTeX layout parity.

These are the first targets of Phase 1.
