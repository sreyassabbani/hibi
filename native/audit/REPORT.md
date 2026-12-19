# Hibi test-suite audit (for the native port)

All 727 test files were reviewed by 8 Gemini Hydrogen agents (read-only), then merged with a mechanical inventory and the full CI run's per-file durations. The per-file records are in `batch-*.jsonl` (purpose, area, kind, non-triviality 0–3, edge-case depth 0–3, overlaps, value to the port, whether cases can be pulled out as fixtures), merged in `all.json`. The batch summaries are `batch-*.md`.

Caveat: the model grades run generous (412 files scored 3/3 for non-triviality), and "overlap" was flagged on 624 files. Read the overlap as clusters, not as files safe to delete.

## What the tests are

| | Files | Declared tests | CI time |
|---|---|---|---|
| Launch real Electron via Playwright | 315 | 1,308 | ~8,500 s |
| Pure logic (node:test) | 412 | 3,423 | ~1,760 s |
| **Total** | **727** | 4,731 declared (7,716 actually ran) | ≈ 3.0 h summed, 44 min wall |

The biggest areas by file count:

| Area | Files |
|---|---|
| addon SDK | 94 |
| live-preview editor | 57 |
| Obsidian compatibility | 44 |
| workspace index | 24 |
| perf | 21 |
| dictionary | 21 |
| workspace | 19 |
| CI tooling | 18 |
| export | 18 |
| word count | 17 |
| markdown parsing | 17 |
| document model | 16 |
| source buffer | 16 |
| diagnostics | 14 |

There are 128 distinct areas.

**They are not mostly trivial.** Only 3 files score 0 for non-triviality (`addon-formatted-contract`, `dev-bridge-production`, `formatted-engine-gaps`), and 57 score ≤ 1. The suite is heavy on deep invariants:
- seeded fuzzing against a reference implementation (e.g. 20,000 replacement cases, 35,000 toolbar-state checks, a 1,221-state word-count corpus);
- CRLF and Unicode seams (Greek and Turkish case folding, surrogate pairs);
- 50 MiB notes with O(viewport) work budgets;
- races (busy queues, IPC holds, saves in flight);
- crash safety (fsync'd recovery journal, atomic renames).

## How the suite splits for the port

| Value to the port | Files | Tests | CI time | Meaning |
|---|---|---|---|---|
| **spec-logic** | 265 | 2,370 | 1,889 s | Pure behavior the Rust core must match. **238 of all files can be mechanically turned into JSON input→output vectors.** |
| **spec-ui** | 166 | 808 | 4,848 s | Exact geometry, styling, interaction and motion. This is the "not a pixel changes" spec. |
| perf | 35 | 140 | 876 s | Budgets to re-express as native benchmarks. |
| dropped-feature | 198 | 1,131 | 1,924 s | Addon SDK, Obsidian plugins and themes, dictionary packs, importers, MCP server, Mermaid, Discord presence… |
| electron-only | 43 | 176 | 411 s | IPC, preload, diagnostics, process plumbing; disappears. |
| tooling | 20 | 106 | 342 s | CI and build scripts. |

**So ~466 files (64%) carry knowledge the port must keep, and ~261 (36%) go away with the dropped features and Electron.**

## Where the redundancy is (clusters)

- **Addon SDK:** trust, fault isolation, manifests, activation (≈59 files). All of it is dropped.
- **Obsidian:** host, store, theme sanitizing, vault API, each as a unit plus Electron pair (≈44). Dropped, except `obsidian-formatted` (wikilinks, embeds, highlight syntax are core Hibi) and `obsidian-workspace-session`.
- **Dictionary** (≈21, dropped) and **local-diagnostics** (12, Electron-only).
- **Word count:** 17 files; the canonical ones are `corpus`, `formatted`, `brackets`, `definitions`, `local`, `source`.
- **Block drag:** 9 files across `block-drag-*` and `formatted-block-drag-*`.
- **Source/outline/find/search:** `source-*` (41 files) overlap the `formatted-*` and `find` suites.
- **Workspace index:** the legacy index cluster overlaps the reference/text index suites.
- **`marked-*` perf guards:** 7 near-identical anti-backtracking budgets.

## The single most valuable asset: frozen oracles

`tests/fixtures/frozen/` holds 34 JSON files (1.9 MB) recorded from the earlier editor:
- **computed styles and element boxes**, light and dark, in a 1000×606 pane, for live preview, tables, math, tags, callouts, Obsidian syntax, blocks and text extras;
- **behavior oracles**: editor input, clipboard, formatting actions, atom matrix, toolbar state, word-count corpus.

They're already language-neutral. For a pixel-identical port they are the spec: the native renderer must produce the same boxes (±0.5–1 px) and styles for the same notes and widths.

## Top files to turn into the port's oracle

- **Logic:**
  - `editor-input`, `formatted-commands`, `formatted-clipboard`, `formatted-actions-native`, `formatted-toolbar-state`, `formatted-text-runs`, `formatted-multiline-regressions`;
  - `chunked-markdown`, `marked-block-boundaries`, `markdown-semantics-native`, `markdown-source-model` (+ line endings), `note-cache-parser`, `math-formatted`;
  - `source-buffer`, `source-session`, `source-projection`, `source-outline` (+ semantics), `source-frontmatter`, `source-references`;
  - `rendered-replace` (+ replacement-proof), `rendered-window`, `undo-tree`, `undo-history-storage`, `history-points`, `recovery-journal-storage`, `atomic-writes`;
  - `word-count-corpus` (+ formatted, brackets), `workspace-reference-index`, `workspace-text-index`, `workspace-metadata-linear`, `block-drag-integrity` (+ structure, formatted), `completion-broker`, `autocomplete-model`.
- **UI:**
  - `live-preview`, `formatted-tables` (7.6k lines, the largest), `formatted-split`, `formatted-math`, `formatted-callout-paint`, `formatted-blocks-preview`, `formatted-tags`, `formatted-obsidian`;
  - `cursor`, `motion`, `document-tabs`, `palette`, `toolbar`, `dialogs`, `sidebar-layout`, `sidebar-window`, `right-sidebar`, `workspace`;
  - `list-style-invalidation`, `math-accent-selection`, `markdown-markers`, `formatted-link-controls`, `formatted-find`, `colorschemes`.

## UI constants already pinned by the tests (and the CSS)

- **Motion tokens:** `--ease-out: cubic-bezier(0.2, 0.8, 0.2, 1)`; durations `--motion-fast` 120 ms, `--motion-feedback` 160 ms, `--motion-selection` 180 ms, `--motion-pane` 240 ms. The CSS has 92 transition declarations and 16 keyframe animations, plus about 57 places in code that drive animation from JavaScript.
- **Animation details:**
  - cursor blink 1 s normal, 1.6 s slow; smooth caret 0.6 s;
  - tab open/close: translateX −10…0 with fade (sampled at 80 ms);
  - toast close 160 ms; toast progress 1,200 ms, pausing on hover;
  - the sidebar slides with a 240 ms `transform`;
  - reduced motion sets every duration to 0 s.
- **Layout:**
  - window 1000×720, minimum 480×360, editor pane 1000×606;
  - titlebar 36 px; status bar 32 px;
  - sidebar 256 px (minimum 152, 8 px keyboard step, overlay at ≤700 px);
  - sidebar rows 28 px (44 px touch), section headers 36 px;
  - editor content padding 48 px, width 800 px (clamped 320–1600);
  - lists indent 24 px; quotes indent 21 px, with a 3 px callout bar;
  - tag radius 6 px; focus ring 2 px at −2 px offset; table row estimate 61 px.
- **Type:**
  - Geist 16 px body; H1 30 px/600/−0.6 px; H2 24 px/600/−0.48 px; small text 13.6 px;
  - Geist Mono 13 px in source mode;
  - KaTeX at 19.36 px.
- **Colors** (hibi-light / hibi-dark):

  | Token | hibi-light | hibi-dark |
  |---|---|---|
  | ink | rgb(27,32,33) | rgb(228,233,233) |
  | muted | rgb(89,99,99) | rgb(150,161,161) |
  | accent | rgb(6,97,102) | rgb(129,205,209) |
  | background | #ffffff | #181818 |

  10 bundled palettes, all WCAG ≥ 4.5 contrast.
- **Timings:** autosave 2 s; typing undo grouping 500 ms; link hover hysteresis 300 ms; flavor detection 200 ms.

## Verdict

- **The tests are good, not bloat.** The useless part is small: 3 trivial files plus the duplicated layers. The suite's weight comes from the features being dropped, and from every core behavior being tested at three layers (unit, worker and Electron end-to-end).
- **For the port, don't run the old tests. Mine them:**
  1. convert the 238 extractable files plus the 34 frozen oracles into a language-neutral fixture corpus;
  2. use the spec-ui files as the parity checklist, with Electron itself as the live reference: render the same note in both and diff boxes, styles and screenshots;
  3. re-express the 35 perf files as native benchmarks.
