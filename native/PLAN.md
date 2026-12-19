# Hibi native port: plan (awaiting your go-ahead)

Branch `native-port`, cut from `dev` at `1a937d7f`. Nothing is implemented yet.

## Why, in numbers

Electron baseline, measured 2026-12-19 on an M4:

| | Electron Hibi today | Target (native) | Rune's own stated targets |
|---|---|---|---|
| Warm launch → editable | 792 ms (Electron floor 452) | **≤ 200 ms** | cold p50 ≤ 150 ms |
| Memory, idle with a note open | ~505 MB RSS | **≤ 80 MB** | ≤ 50 MiB at rest |
| App size | ~280 MB | **≤ 30 MB** | — |
| Typing latency (input → present) | not measured | **p95 ≤ 16.7 ms** | p95 ≤ 16.7 ms |
| Clean build / incremental | 6.5 s (Vite 8) | release ≤ 3 min / incremental ≤ 10 s | hot reload 1–8 s |

## Framework: Rune (recommended) vs GPUI

- **Rune** ([anomalyco/rune](https://github.com/anomalyco/rune), MIT, pre-release, git-pinned, no outside PRs).
  - Its plan already lists as built most of what a markdown editor needs:
    - `rune-edit`: rich marks, atomic pills (wikilinks and tags), blocks, multi-caret, undo, HTML clipboard;
    - streaming Markdown and 17 Mermaid diagram types (`rune-kit`);
    - highlighting for 80 languages;
    - input-method bridges and AccessKit accessibility.
  - Headless `--snap`, `--script` and `--trace` give us screenshot tests and benchmarks without an app harness.
  - Plain `view(&State) -> El` functions, so agents find it easy to write.
  - Reportedly what OpenCode moved to from Electron and SolidJS this week.
- **GPUI** (Zed's framework, Apache-2.0, on crates.io as 0.2.x). Battle-tested for *code* editing at scale (rope, sum_tree, 60 fps), but it has no rich-text or markdown live-preview story. We'd build inline rendering of headings, links, images and tables on top of a code editor, which is a big custom text-layout job. It's also macOS/Windows/Linux only.
- **Pick Rune.** Hibi is a rich-text-ish markdown editor, not a code editor, and Rune's editing layer is closer to what Hibi needs. **Biggest risk:** Rune stores each document as one contiguous `String`; rope storage is still a target. Hibi's tests cover 50 MB notes, so large-file editing could be slow until that lands. Mitigations: hold the document in our own rope and feed Rune only the visible paragraphs, or fork Rune.

## Scope

What's dropped, per your call: Electron, the Playwright test suite, Obsidian plugin/theme compatibility, and the TS addon SDK.

| Tier | Features |
|---|---|
| **P0 (the spike + first usable build)** | Open a workspace folder; file tree; tabs; markdown live preview (headings, emphasis, lists and tasks, links, `[[wikilinks]]`, inline code, fenced code with highlighting, blockquotes, hr); edit, save and autosave; undo/redo; quick open (fuzzy); appearance (light/dark, catppuccin palettes) |
| **P1** | Workspace search, backlinks, outline, find/replace, tables, images, math (KaTeX → native math rendering), Mermaid (`rune-kit`), front matter, tags, word count, block drag, the hotkeys config, recent workspaces |
| **P2** | Typst (the `typst` crate natively, no Node bridge, a clear win), PDF/HTML export, the other markup flavors (org, rst, asciidoc…), vim mode, the slash menu, a plugin system rethought (WASM or Rust), Windows/Linux |

## Architecture

Rust workspace in `native/`:

- `hibi-doc`: document model (rope), edit operations, undo tree, markdown parsing. Port Hibi's `src/shared` semantics, or build on `pulldown-cmark`/`comrak`/`markdown-rs` plus Hibi's extensions (wikilinks, alerts, footnotes, tags).
- `hibi-workspace`: filesystem, file identity, watcher (`notify`), metadata index, full-text search, backlinks; replaces the 36k-line Electron main process and its workers (threads, no IPC).
- `hibi-render`: markdown → Rune `El` with marks, blocks and pills, i.e. the live-preview rules (show syntax on the caret line, hide it elsewhere).
- `hibi-app`: Rune views (sidebar, tabs, titlebar, palettes, settings) plus the app state.
- `hibi-bench`: launch-to-editable, RSS and typing latency, reusing Rune's `--trace` and `--script`.

## Oracle: how we know it's right without the old tests

This is what made Bun's 535k-line Zig→Rust port work: 99.8% of its existing suite passed. We keep a behavior oracle even after dropping Playwright.

1. **Logic test vectors.** Extract inputs and expected outputs from the pure-TS unit tests (parser, source model, word count, fuzzy match, outline, references) into JSON fixtures. The Rust crates must reproduce them.
2. **Golden corpus.** Your real vaults (`~/workflow/thoughts`, `math-3012`) plus the test fixtures. Parse, render the outline and round-trip every file, then compare against the Electron app's output, which we dump once as JSON.
3. **Visual diffs.** Rune `--snap` PNGs of key screens against Electron screenshots of the same notes. We look at differences rather than requiring pixel-equality.
4. **Scripted interaction.** Rune `--script` scenarios (type, select, undo, switch tabs, close tabs: the bugs we fixed tonight become scenarios).

## Agent setup

- **Phase 0 (me, about 1–2 h): spike and go/no-go.** Rune hello-world, then open `College · 3.md` in `rune-edit` with headings, lists, wikilink pills and code. Measure launch, RSS and typing latency.
  - **Gate:** launch ≤ 250 ms, RSS ≤ 100 MB, and typing that feels instant on a real note. If it fails, stop and report.
- **Phase 1 (parallel subagents, each in its own git worktree):**
  1. `hibi-doc` with the fixture vectors;
  2. `hibi-workspace` with the index, search and watcher;
  3. the fixture extractor plus the Electron golden dump;
  4. `hibi-render` live-preview rules.
  - Each agent owns one crate, checks itself against its fixtures, and returns a short report. I integrate and review.
- **Phase 2 (UI):** app shell, tabs, sidebar and quick open, built from Electron screenshots; the P0 features end to end.
- **Phase 3 (parity sweep):** P1 features, one agent each, gated on corpus and visual diffs; benchmarks after every merge.
- Every phase ends with the numbers table above re-measured, plus a short report to you.

## Risks

- **Rune is pre-release and closed to PRs:** pin a revision, and fork if we hit a blocker.
- **Large files** (contiguous `String`): see the mitigation above.
- **Math and Typst rendering quality** without the web stack.
- **IME and accessibility** for CJK users and screen readers.
- **Cost:** many agents over many files is real token spend. Phase 0 is cheap and tells us whether to continue.
