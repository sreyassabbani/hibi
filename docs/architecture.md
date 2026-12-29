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

Each note has one Rune `TextEdit` in `Note.edit`. Every pane that shows the note
shares it, so they share a selection and an undo stack. The formatted view never
changes the text. `preview` turns the parsed nodes into decorations on the field:
hidden ranges, styles, line positions and widgets.

`State::edited` is the only path after a change. It reparses and updates search,
backlinks and autosave, whether the edit came from typing or a command.

Notes over 12 KB draw full decorations only around the viewport, caret and
selection, with spacers of known height elsewhere.

## Links and navigation

`links::Paths` resolves names for following links, suggestions and backlinks.
`wiki_menu` ranks workspace paths while the suggestion list is open.
It uses names and folders without reading the candidate files. `destinations`
resolves a heading against the same parsed labels as the outline. A missing
wikilink asks for confirmation, validates the destination again and uses
exclusive creation to avoid overwriting a file that arrived in the meantime.

`navigation` keeps up to 512 tab visits with byte offsets and scroll positions.
It records the place before parking a tab and before a jump in the same note.
Back and Forward skip closed tabs and clamp offsets to UTF-8 boundaries after
an edit. Workspace search shares the sidebar matcher with the preview in
`peek`. The matcher supplies absolute byte ranges so a result can open while
its preview is still loading. Dismissing a panel drops its workers’ result
channels. Only the two query strings stay in memory until the workspace changes.

## Memory

The undo cursor and saved text share an immutable snapshot until an edit.
Rune supplies splice coordinates for consecutive edits on the same model.
Its history group ID distinguishes a new step from continued typing even when
trimming keeps the number of undo steps unchanged.
Grouped edits and history transitions can require a text comparison.

When a file leaves both visible panes, Hibi drops derived Markdown data.
For a clean file, it also releases the editor string, keeping Rune's selection
and undo state. Inactive clean snapshots have a 4 MiB soft heap budget.
Above that budget, snapshots of at least 16 KiB can use read-only mappings of
private temporary files. These copies live until their last reference goes
away. This trades temporary disk space and synchronous writes for reclaimable
memory. A failed write or mapping leaves the text in memory. Drafts, conflicts
and unsaved edits retain their buffers.

See [Measuring native Hibi](performance.md) for the benchmarks.

## The parser

Hibi reads Obsidian's Markdown: wikilinks, callouts, tags, math and highlights.
`hibi-lezer-md` is a Rust port of the parser the Electron app uses, Lezer's
Markdown grammar with Hibi's extensions, so notes read the same in both.
Notes parse on first use. An edit inside a top-level paragraph with a blank line
on each side reparses that paragraph and shifts the following spans
(`incremental.rs`). This covers typing, deleting, replacing a selection, Enter
in or after the paragraph, and a new paragraph below one. Anything that could
change how other text reads parses the whole note, as do undo, redo and edits in
headings, lists, quotes, code and tables. Preview and block editing share one
parent index and a flat array of children.

`random_edits_match_a_full_parse` compares the two paths on random edits.
`HIBI_FUZZ` sets how many and `HIBI_SEED` picks another run.

`tests/oracle.rs` compares it with the original JavaScript, node for node, on
random notes. To try more of them, and a folder of your own:

```sh
HIBI_FUZZ=200000 HIBI_CORPUS=~/notes cargo test --release -p hibi-lezer-md --test oracle
```

The one known difference is front matter that isn't valid YAML, where the two
YAML libraries can disagree on whether it is a mapping.

Two things still run JavaScript, in an embedded QuickJS that starts when one is
first used: exporting Markdown as HTML, and reading or editing YAML properties.
It loads only the bundles in this repository and never runs anything from a
workspace. Rebuild them with `npm ci && npm run build` in `tools/parser`.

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
