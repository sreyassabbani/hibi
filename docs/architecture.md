# Architecture

Hibi is one Rust workspace. The window, text layout and controls come from
[Rune](https://github.com/anomalyco/rune), pinned to an exact revision in
`Cargo.toml`.

| Crate | What it owns |
| --- | --- |
| `hibi-native` | The app: views, editing, commands, settings, export |
| `hibi-workspace` | Files: scanning, watching, atomic writes, moves, link rewriting, finding tools |
| `hibi-semantics` | Outline, word count and fuzzy matching |
| `hibi-lezer-md` | The Markdown parser |
| `hibi-typeset` | LaTeX math, and running Typst, Tectonic and Pandoc |
| `hibi-theme` | Colorschemes, type scale, spacing and motion |

## The editor

A note is one `Note.edit`, a Rune `TextEdit`. Every pane that shows the note
shares it, so they share a selection and an undo stack. The formatted view never
changes the text. `preview` turns the parsed nodes into decorations on the field:
hidden ranges, styles, line positions and widgets.

`State::edited` is the only path after a change. It reparses and updates search,
backlinks and autosave, whether the edit came from typing or a command.

Notes over 12 KB draw full decorations only around the viewport, caret and
selection, with spacers of known height elsewhere.

## The parser runs in QuickJS

Hibi reads Obsidian's Markdown: wikilinks, callouts, tags, math and highlights.
Those rules already exist as extensions to Lezer and Marked, two JavaScript
parsers, and swapping in a stock Rust parser would change how notes render. So
`hibi-lezer-md` embeds QuickJS, a small JavaScript engine, and runs the parsers
in it. It loads only the two bundles in this repository and never runs anything
from a workspace.

The editor's parser keeps its last tree and reads back only the blocks that
changed. Math and code highlighting don't use it. Rebuild the bundles with
`npm ci && npm run build` in `tools/parser`.

## Typesetting

LaTeX math is laid out by RaTeX, in process. Typst, Tectonic and Pandoc are
programs on your computer, so versions match the project and the app stays small.
They run on a worker against staged copies, and Hibi never runs a program stored
in a workspace. Open `.typ` documents reuse one `typst watch` process.

## Measuring typing

Set `HIBI_NOTE` to a note and run:

```sh
cargo test --release -p hibi-native typing_cpu_sample -- --ignored --nocapture
```

`editing_cost_breakdown` times the parts. Both measure headless input plus CPU
frame work, and leave out event delivery and the GPU. Compare runs of the same
note on the same machine.
