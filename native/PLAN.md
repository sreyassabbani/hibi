# Hibi native port

Branch `native-port`, cut from `dev` at `1a937d7f`.

## Runnable editor prototype

From `native/` in this checkout, run:

```nu
devenv --from path:/Users/sreysus/config/envs/rust shell -- cargo run --release -p hibi-native
```

The app follows the system appearance, using Catppuccin Frappé in dark mode.
Use **Open folder** for a workspace, ⌘O for loose Markdown or text files, and
⌘N to start a note. **Try sample notes** loads the built-in Field notes and
Reading list. Set `HIBI_NOTE` to start with one UTF-8 file, `HIBI_WORKSPACE` to
open a folder at startup, or `HIBI_THEME` to override the bundled theme by ID.

The buttons over the sidebar switch between the workspace tree, known
workspaces, the headings on this page, backlinks and workspace search (⌘⇧F).
Right-click a file, folder, tab, session note or workspace for its actions.
⌘P opens Quick Open and ⌘K the command palette. ⌘T adds a blank tab,
Ctrl+Tab and Ctrl+Shift+Tab cycle tabs, and ⌘⌥← and ⌘⌥→ also switch tabs.
⌘W closes a tab and ⌘/ toggles the sidebar. Reopening a closed
note restores its edits and undo history. ⌘S saves a note. Autosave checks the
file against the last saved copy before writing. Change shortcuts in
**Settings → Hotkeys**. Quitting with edits asks for confirmation, including
edits in closed tabs.

Drag a file or folder onto a folder to move it there, or below the last row to
move it to the workspace root. A file row stands for its folder. A move never
replaces anything, and open tabs keep their text and undo history. Unlike
Electron, a closed folder also opens when a dragged row rests on it.

⌘-click adds or removes a row, ⇧-click selects a range and ⇧ with the arrows
extends it, Space toggles the row under the cursor and ⌘A selects every row.
Dragging a selected row moves the whole selection, and its menu opens, copies,
moves, duplicates or trashes all of it. A group action stops at the first
failure and says how far it got. Unlike Electron, plain arrows select the row
they move to.

In Obsidian vaults, renaming or moving a note or folder rewrites wikilinks
(including aliases and headings), Markdown links, embeds, percent-encoded paths,
relative paths, and YAML front-matter links outside code, following the vault's
`alwaysUpdateLinks` setting or asking first. Notes open with unsaved edits take
the rewritten links as an undoable edit without losing those edits, and if a
file cannot be written, the move and earlier writes roll back (reporting any
file that changed again before rollback).

Drag the inner edge of the left or right sidebar to resize it between 152 and
480 pt (keeping room for the editor in narrow windows), double-click the edge to
reset it to 256 pt, or drag 48 pt past the minimum to collapse it. The splitter
also accepts keyboard focus (`←`/`→`, `⇧` for larger steps, `Home`, `End` and
`Enter` to reset), and both widths are saved in `preferences.json`.

Differences from Electron in the file explorer: **New file** creates the empty
file at once instead of keeping it in memory until the first save.

Side-by-side view (⌘⇧\) shows Markdown source next to formatted text, or a
`.typ` or `.tex` file's source next to its pages. The Markdown panes share
one note, synchronize scrolling by text, and the pane you aren't typing in
shows where the caret is. Changing views slides the panes and blinks their
content as Electron does, keeps your place, and is instant under reduced
motion. **Open to the right**, **Split right**, ⌘↵ in Quick Open, and dragging
a tab onto the right half of the page show a second tab beside the first, and
each side keeps its own view. A narrow window shows only the side in use. As in
Electron, the divider stays in the middle, no command moves between the sides,
and a file dragged from the sidebar doesn't open on the page. Compared with
Electron, a dragged tab leaves the strip while it is off it, and a note shown
on both sides has one caret and selection between them.

The source and live-preview modes share a Rune text model and its undo history.
The preview uses the embedded Lezer Markdown grammar with Hibi's Obsidian
extensions and conceals supported markers outside the active line. It renders
headings H1 to H6, emphasis, strong, strikethrough, `==highlight==`, inline
code, links, wikilinks, bullet, numbered and task lists, quotes and callouts,
horizontal rules, and fenced code with token colors from the theme. Block
margins follow Electron's collapsed margins: blank lines between blocks fold
into gaps. A plain click flips a task checkbox as one undo step; ⌘-click opens a
link or a wikilink, and so does Shift+Enter with the caret in one. Enter continues
a list or quote, and Tab nests items. Hover over a block in a formatted pane
to show its drag handle. Drag to reorder it, or choose **Move block up** or
**Move block down** from the handle or command palette. A move keeps list
numbering in order and takes one undo step. The formatting toolbar provides
headings, emphasis, lists, links, images and other Markdown actions. Type
`/` at the start of a line in either Markdown view to insert a snippet.
Use the arrows and Enter or Tab, or click a result. Both controls can be
turned off in **Settings → Editor**. GFM tables use accessible row and cell
widgets. Clicking
a cell reveals its table's Markdown with the caret at the cell. Local inline
Markdown image links render as image widgets below their source line. VoiceOver
reads both as Markdown source, because Rune presents a text field as text only.
`$…$` and `$$` LaTeX is typeset by RaTeX, a Rust port of KaTeX, from Hibi's own
math grammar, and ```` ```typst ```` fences by the installed Typst. A paragraph
with inline math is drawn whole, so the caret brings back its full source rather
than one formula's. Normal view shows a `.typ` document's typeset pages and Source
view edits it. LaTeX documents use the installed Tectonic compiler and render
its PDF pages with Core Graphics. Both compilers run on a worker and use
staged copies of project files, so the preview includes unsaved text and
build output stays out of the original project. **Settings → Dependencies**
shows the compiler paths and lets you choose them.
In formatted Markdown, **Properties** edits text, number and Boolean values,
adds those properties or empty lists and objects, and offers a YAML editor for
nested data. **Add frontmatter** and `/frontmatter` insert a mapping as one undo
step. Shift-click an inline hashtag or choose **View → Tags** to browse tags
from Markdown and YAML metadata, including unsaved edits. HTML and
footnotes show as source. What a Rune text input can't express,
and so differs from Electron:
list text hangs in its indent but quote text can't; a code block's padding is drawn outside its text
(the box hangs 16px past the column); heading line boxes use 1.75, not 1.3
(gaps are trimmed so the text sits where Electron puts it); a quote draws one
bar however deep it nests; code blocks don't scroll sideways.
The shell uses Rune Kit's tab strip and sidebar with Hibi's theme tokens.
The Electron reference capture covers light and dark with a formatted note,
workspace tree, and three tabs.

### Checking a shell change

Test a complete interaction before marking a feature ready. For example, open
a note, hover and press the selected row and tab, edit the note, close its tab
from the focused editor, reopen it from the sidebar and undo the edit.

- Run `cargo test --release -p hibi-native` in the Rust shell. The tests check
  rendered selection colors, motion, keyboard dispatch and tab overflow at
  the minimum window size.
- Compare the same state and dimensions with the Electron reference from
  `tools/electron-reference/capture.mjs`. For a repeatable native capture,
  run `cargo run --release -p hibi-native -- --scene samples --snap /tmp/hibi-samples.png --scale 1 --at 1`.
  Add `--chrome` to inspect traffic-light placement. Use `--scene light` and
  `--scene dark` for the reference themes.
- Check the live Mac window too. Exercise the native file picker on a disposable
  file, shortcuts with editor focus, sidebar reversal during motion and quit
  cancellation. Headless dialog responses bypass the platform file picker.

### Editor progress

The document crate has a versioned, immutable UTF-16 rope with TypeScript oracle
tests. The running app uses Rune's text model. The outline and word count
derive from the open buffer through the native Markdown parser and semantics
code.

Typing cost, measured on 2026-12-19 in release mode as headless input dispatch
plus CPU frame work over 200 alternating inserts and backspaces:

| Note | Before | After |
| ---: | ---: | ---: |
| 6 KB | 17.4 ms median, 19.5 ms p95 | 3.4 ms median, 3.7 ms p95 |
| 64 KB | 320 ms median, 326 ms p95 | 39 ms median, 42 ms p95 |

The later native-port build, on an Apple M4, took 4.8 ms median and 6.9 ms p95
on a 6,272-byte Markdown sample. On a 66,640-byte sample it took 97.2 ms
median and 120.9 ms p95. Rebuilding the larger sample with no edit took
66.2 ms in formatted view and 0.35 ms in source view. Compare runs on the
same fixture when measuring a regression.

Lezer now reuses its last tree and reads only changed top-level blocks from
QuickJS (instead of walking the whole tree on every key), block gaps and
widgets go on the field before its spans, and notes of 12 KB or more draw full
decorations only around the viewport, caret and anchor while merging offscreen
gaps and measured widgets into height-preserving spacers. Measured back to back
against the pre-branch baseline binary on the same mixed fixtures (release
mode, 200 alternating inserts and backspaces):

| Note | Baseline CPU/key | After CPU/key | Baseline wall (p50 / p95) | After wall (p50 / p95) |
| ---: | ---: | ---: | ---: | ---: |
| 6 KB | 6.50 ms | 5.89 ms | 7.68 ms / 9.20 ms | 16.83 ms / 50.08 ms (load spike) |
| 66 KB | 81.15 ms | 18.05 ms | 80.25 ms / 95.42 ms | 17.55 ms / 19.96 ms |

On the 66 KB fixture, `parse after typing` is 7.32 ms and
`rebuild without an edit` is 12.40 ms (down from 66.2 ms). Short notes skip
viewport tracking entirely. These samples were collected while other builds
were running (load average ~23) and exclude operating-system event delivery,
GPU presentation and display latency. To reproduce, set `HIBI_NOTE` and run
this, or `editing_cost_breakdown` for the parts:

```nu
devenv --from path:/Users/sreysus/config/envs/rust shell -- cargo test --release -p hibi-native typing_cpu_sample -- --ignored --nocapture
```

### Workspace tools

Open **Settings → Workspace settings** and choose a workspace, or right-click
a workspace in the sidebar and choose **Workspace settings…**. Compiler
overrides and Build, Export PDF, and Clean recipe selections are saved on this
Mac. With `just` installed, run configured recipes from the workspace settings
or the command palette. Recipes read the files on disk. A recipe that takes
an argument receives the active note’s folder relative to the workspace.

Standalone Typst previews use installed `typst watch`. Hibi stages unsaved
edits in a temporary project, retains the last good pages during a compile
error and releases the watch process after the preview worker is idle. Typst
fences and PDF export still compile on demand.

### Architecture audit

- **The formatted viewport is the performance bottleneck.** Both panes share
  `Note.edit`, a Rune `TextEdit`. The versioned rope in `hibi-doc` is still
  separate. A large note rebuilds its formatted widgets and text layout
  across the document. The source pane bypasses those widgets. Profile
  `editing_cost_breakdown` before changing parsers or buffer representations.
  Virtualizing the formatted viewport is the change most directly supported
  by that profile. Keep shared undo, IME, and accessibility in its acceptance
  tests.
- **Preview geometry and pointer actions share parsed data.** Node ancestry
  and click targets (checkboxes and links) are now cached per parse revision so
  mouse actions look up a byte offset directly without rebuilding the preview.
- **Edits now have one notification path.** `State::edited` updates parsed
  spans, open views, workspace search, backlinks and autosave after mutating
  the text model. Typing and programmatic actions use the same path, including
  task checkbox clicks. The panes continue to share the same undo stack.
- **Typesetting runs outside the UI thread.** Compile cancellation follows the
  document, so typing in one pane leaves the other document's job eligible to
  complete. The external compiler worker processes jobs serially. The drawing
  cache counts entries, while each entry can own several raster pages. Track
  total pixel bytes as well as entry count before enabling previews in more
  document formats.
- **Alternate markup.** An installed Pandoc converts Org, reStructuredText,
  AsciiDoc, Djot, MediaWiki, Textile, and Creole for preview and export.
  Their source remains editable in Source or Side-by-side view. Use
  **Settings → Dependencies → Pandoc** to choose a program if automatic
  discovery fails. Workspace HTML includes these documents when Pandoc is
  available. All seven readers were verified with Pandoc 3.15.
- **Export and history.** **File → Export as PDF** exports the current
  Markdown, text, Typst or LaTeX buffer. Website exports open an options dialog
  matching Electron’s documentation add-on: single HTML file or static folder,
  title, description, author, language, home page, theme and mode, wide layout,
  outline, pagination, footer, custom CSS, logo/favicon/social image, canonical
  URL with meta tags, `robots.txt` and `sitemap.xml`, navigation and search,
  optional site graph, and PBKDF2-HMAC-SHA-256 / AES-256-GCM password
  protection (never saving the password). Options are saved per workspace in
  Electron’s shared addon storage format while preserving unknown keys. Large
  static folders share one sidebar via `hibi-assets/nav.js`, and math renders
  as vector images that invert on dark themes.
  **File → History** opens saved snapshots and an undo tree with **Points**
  (saves and automatic restore points grouped from unsaved editing, including
  abandoned branches) and **All steps**, with a preview of changes from the
  current text. Restoring a snapshot or returning to an earlier state or branch
  is an undoable buffer edit; both panes of a split and Vim's `u`/`Ctrl-r` share
  the same stack. Saved files keep a bounded undo tree across restarts (loading
  older linear history files too) unless disabled in
  **Settings → Editor → Undo history**, which also provides **Clear undo
  history**. Unsaved edits are written atomically off the UI thread to crash
  recovery copies in `Hibi Native`, offered on relaunch without overwriting a
  file that changed on disk, and configurable in **Settings → Editor**.
- **Vim.** **Settings → Editor → Vim** enables normal, insert, character
  visual and line visual modes in source panes. Common motions, edit
  operators, the unnamed register, basic file commands and ranged Ex
  substitutions use the same buffer as formatted view. The Electron
  integration also supports Vim configuration imports, blockwise selections,
  and macros.
- **Helix.** **Settings → Editor → Keybindings** selects between Standard,
  Vim and Helix. Existing saved `vim: true` settings read as Vim. Helix mode
  provides selection-first normal, insert and select (`v`) modes in both source
  and formatted panes, sharing text helpers, registers, the command line, the
  status label and file commands with Vim. It supports counts, word/find/goto/
  view motions (including cross-line `f`/`F`/`t`/`T`), match mode (`mm`,
  `mi`/`ma`, `ms`/`mr`/`md`), multiple selections (`C`/`Alt-C`, `s`, `S`,
  `Alt-s`, `(`, `)`, `,`, `Alt-,`, `&`) applied as one undo step, smart-case
  regex search (`/`, `?`, `n`, `N`, `*`), macros (`Q`/`q`), the pending-key
  hint popup, `gn`/`gp`/`ga` tab cycling, `Space` bindings for Hibi actions
  (`f`, `/`, `?`, `s`, `e`, `y`, `p`, `P`, `R`), and `:w`, `:q`, `:wq`, `:o`,
  `:bn`, `:bp`. It differs from full Helix by having no tree-sitter text
  objects or syntax-aware motions, no jump list, no LSP/picker UI beyond
  Hibi's own palettes and outline, and no soft-wrap or multi-pane Helix
  window commands.

## Decisions (2026-12-19)

- **Framework:** Rune. **Platform:** macOS first.
- **Test notes:** synthetic fixtures and local read-only copies of selected notes.
- **The initial port changes no UI.** Same layout, colors, fonts, interactions, transitions and easing curves. Parity is the acceptance bar, not "close enough".
- **Dropped:** Electron, the Playwright suite as a runner, Obsidian plugins/themes, the addon SDK, Mermaid.
- **Must keep:** KaTeX output and LaTeX macro/package compatibility, Typst, and a CodeMirror-grade editor core.

## Architecture decisions after Phase 0 (2026-12-19)

Sources: `spike/RESULTS.md` and the research reports (`~/workflow/hibi-perf/research/`: `rune.md`, `editor-architecture.md`, `js-embed-typst.md`, `pixel-parity.md`).

1. **Rune is confirmed for the shell.**
   - Its Electron feature map covers windows, the custom titlebar with traffic lights at (12, 11), native menus, dialogs, the clipboard, drag and drop, updates and bundling.
   - Layout and line breaking matched Chromium exactly in the spike.
   - Text uses `FontSmoothing::WindfoilChromium`, which models Skia's text gamma. Two known gaps to close with a fork patch or an upstream issue: gamma for light text on dark backgrounds, and font fallback.
2. **The editor is a custom viewport, not `rune-edit`'s `TextEdit`.**
   - It's built on Rune's text layout and inline boxes, with a small Zed-style display map: hide/reveal syntax, inline atoms, block widgets, wrapping.
   - One immutable rope snapshot is shared by both panes; each pane keeps its own selection, wrapping and geometry.
   - Every mutation (typing, formatting commands, widget actions, IME commits) goes through one versioned transaction API: one source change, one history entry.
   - `TextEdit` stays for small fields (find, rename, palette).
   - Document-backed IME and VoiceOver get prototyped first; they're the riskiest part of the custom viewport.
3. **Two parsers, each ported with its own fixtures.** Hibi uses Lezer for the formatted view's syntax and boundaries, and a customized Marked lexer for source semantics (outline, word count, references). Both are ported 1:1 to Rust, and their output is checked differentially against the TypeScript originals running in Node.
4. **Storage:** Hibi's summarized piece-tree contract (UTF-16, normalized and UTF-8 offsets, CRLF seams, BOM, lone surrogates). Benchmark `crop` against Zed's standalone `gpui_sum_tree` as the index.
5. **KaTeX and code highlighting:** one lazy `rquickjs` (QuickJS-ng) worker running Hibi's exact KaTeX and Lezer bundles. KaTeX output is drawn by a formula-specific native renderer (vertical lists, struts, rules, the KaTeX fonts), not a general CSS engine, and it's gated by a Chromium formula oracle at 0.5 px. Grammars load on demand. `katex-rs` and RaTeX get benchmarked later as JavaScript-free replacements behind the same oracle.
   *Changed on 2026-12-19:* math uses RaTeX instead, which lays out with KaTeX's
   fonts and metrics without a second JavaScript bundle or an HTML renderer. The
   Chromium formula comparison above is still to be done.
6. **Typst:** the exact compiler fork Hibi bundles today, with SVG export drawn natively. It runs in a separate helper process that can be killed. Size is watched: today's Typst addon alone is bigger than 30 MB.
   *Changed on 2026-12-19:* Hibi ships no compiler. It runs the `typst` command on this
   computer, so the version matches the project, packages download on first use and
   the app is 40 MB smaller. `hibi_workspace::tools` looks at the path chosen in
   **Settings → Dependencies**, then the project's environment, then `PATH` and the
   usual package managers' folders. It never runs a program stored in the workspace.
   Tectonic for `.tex` documents uses the same lookup.
7. **Binary size:** prune Rune's default features to what Hibi uses. The spike's 42 MB stripped binary includes media, PDF preview and spellcheck.

## Pixel parity: how "not a pixel changes" is enforced

1. **Reference renderer: the Electron app itself.** A dump tool opens each corpus note at fixed sizes (1000×720 and the narrow breakpoints) and themes, and records:
   - every block and inline box;
   - computed styles (font, size, weight, letter spacing, color, background, radius, border);
   - caret and selection rectangles;
   - a screenshot.
2. **The native app emits the same JSON**, through a Rune `--tree` dump, plus a `--snap` PNG.
3. **Gates:**
   - boxes within ±0.5 px;
   - styles exactly equal;
   - screenshots under a per-pixel difference threshold (text antialiasing is the one place literal pixels can differ; see the risk below).
4. **Motion:** port the tokens verbatim (`--ease-out: cubic-bezier(0.2, 0.8, 0.2, 1)`; 120/160/180/240 ms; blink 1 s / 1.6 s; tab open/close; toast 160 ms / 1,200 ms; 240 ms sidebar slide; reduced motion → 0). Rune animates with springs by default, so we add a cubic-bezier timing driver and test it by sampling frames at fixed times against Chromium's sampled values.
5. **Existing goldens:** the 34 frozen oracles in `tests/fixtures/frozen/` (styles and boxes, light and dark, 1000×606) are already this format.

**Risk:** glyph rasterization. Chromium draws text with Skia on top of CoreText fonts; Rune has its own text stack. Layout and metrics can match exactly with the same fonts and shaping. Antialiased glyph pixels may not. The spike measures this first. If it fails, we make Rune's text rasterizer use CoreText, which is our fork's call.

## Components

- **Editor core (the CodeMirror equivalent).** Hibi's real editor logic is already its own, and the audit shows it's spec'd in depth:
  - `src/shared` source buffer (B+ tree), sessions and undo tree;
  - formatted commands; live-preview rules; chunked incremental markdown parsing.
  CodeMirror supplies the view: viewport virtualization, selection and caret drawing, input/IME, and decorations. Port the logic 1:1 to Rust against the fixture vectors. Rebuild the view on Rune text layout, with viewport-only layout, Hibi's custom caret, and IME through Rune's bridges. The document stays in our own rope, so Rune never sees one huge string.
- **KaTeX.** To keep output identical, run real KaTeX inside an embedded JS engine (QuickJS via `rquickjs`). Same version, same macros, same LaTeX package support. Translate its HTML+CSS span tree (em offsets and vlists) into Rune elements drawn with the bundled KaTeX fonts. This matches today's output by construction. A pure-Rust port of KaTeX's layout is a later optimization, behind the same oracle.
- **Typst.** The preview worker runs the configured or detected compiler as a
  child process. It compiles from a staged project with the editor's current
  source and loads the resulting PNG pages. The compiler resolves dependencies
  and manages its package cache.
- **LaTeX documents.** The same worker runs Tectonic in untrusted mode and uses
  Rune's macOS PDF rasterizer with a pixel budget for the page sequence.
- **Mermaid:** not ported.

### Which Rust libraries the editor core uses

There's no Rust port of CodeMirror. We port Hibi's own logic wherever it decides **what the user sees**, and use libraries only where they can't change output:

| Piece | Choice | Why |
|---|---|---|
| Markdown parsing, live-preview rules, formatting commands, word count, outline, find/replace | **Port Hibi's code 1:1** | Hibi deliberately differs from stock parsers: Obsidian syntax, alerts, subtext, chunked incremental parsing. Swapping in `pulldown-cmark`, `comrak` or `tree-sitter-markdown` would change rendering. The fixture vectors gate it. |
| Text buffer | Port Hibi's B+ tree source buffer, or back it with `crop`/`ropey`, provided the `source-buffer` vectors pass | internal detail |
| Grapheme, word and line boundaries | `unicode-segmentation`, ICU4X | must match Chromium; checked by caret and word-motion fixtures |
| Case folding for find | ICU4X | the Greek, Turkish and accent cases in `rendered-replace` |
| Text shaping, layout and IME | Rune (`rune-edit` and the platform input bridges) | the drawing layer |
| Code-block highlighting | **lezer grammars run in the same embedded QuickJS as KaTeX**, or `rune-highlights`/tree-sitter only if token classes come out identical | each token's color comes from lezer's tokenization; a different highlighter recolors code |
| File watching, hashing, SQLite full-text search | `notify`, `sha2`, `rusqlite` (FTS5, as today) | same semantics |

### KaTeX in the Rust app

- **No Node or Electron involved.** QuickJS is a small JavaScript engine written in C, compiled into the binary through the `rquickjs` crate. KaTeX's `renderToString` needs no DOM. (The existing `katex` crate takes exactly this approach and is a useful reference.)
- **Same KaTeX version, macros and packages** as today, so it produces the same HTML.
- **We translate that HTML into Rune elements.** KaTeX's output relies on a small, fixed slice of CSS (inline-block vlists, `vertical-align`, em offsets, struts, rules), drawn with the bundled KaTeX fonts. Implementing just that slice gives identical layout. The gates are `formatted-math`, `math-accent-selection` and `outline-math`.
- **Cost (estimate):** loading KaTeX in QuickJS takes ~20–40 ms once, lazily and off the UI thread, only when a note contains math. After that, ~0.1–1 ms per formula, with the formula cache Hibi already has (8 M characters).

## Licenses

- **The app stays GPL-3.0-only.** `LICENSE` is kept as is, with the same copyright line.
- **Settings → Credits keeps working:**
  - Rust dependencies via `cargo-about` (or `cargo-deny`'s license report) replacing `scripts/licenses.ts`;
  - plus the bundled JavaScript (KaTeX, lezer, QuickJS);
  - plus fonts (Geist, Geist Mono and KaTeX: SIL OFL);
  - plus the existing hand-written notices in `docs/licenses/`.
- **A license check in CI:** `cargo-deny` fails the build on any license incompatible with GPL-3.0. Rune is MIT; Typst and the Typst assets are Apache-2.0, QuickJS and KaTeX MIT, fonts OFL. All of these are compatible.
- **Ported code keeps its origin.** Every file ported from TypeScript carries a pointer to its source path.

## Why, in numbers

Electron baseline, measured 2026-12-19 on an M4:

| | Electron Hibi today | Target (native) | Rune's own stated targets |
|---|---|---|---|
| Warm launch → editable | 792 ms (Electron floor 452) | **≤ 200 ms** | cold p50 ≤ 150 ms |
| Memory, idle with a note open | ~505 MB RSS | **≤ 80 MB** | ≤ 50 MiB at rest |
| App size, uncompressed arm64 bundle | 375 MB | **≤ 30 MB** | — |
| Typing latency (input → present) | not measured | **p95 ≤ 16.7 ms** | p95 ≤ 16.7 ms |
| Clean build / incremental | 6.5 s (Vite 8) | release ≤ 3 min / incremental ≤ 10 s | hot reload 1–8 s |

The current native arm64 distribution bundle is 48.0 MB. The two app sizes
are sums of file sizes before compression. The native bundle uses separately
installed compilers and their caches.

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
- **Pick Rune.** Hibi is a rich-text-ish markdown editor, not a code editor, and Rune's editing layer is closer to what Hibi needs. **Storage:** Rune keeps each text field as one contiguous `String`. We never hand it the whole document: our rope (`hibi-doc`) is the source of truth, and Rune only gets the visible paragraphs. It's an implementation detail we design around, and our pinned fork can change it if needed.

## Scope

What's dropped, per your call: Electron, the Playwright test suite, Obsidian plugin/theme compatibility, and the TS addon SDK.

| Tier | Features |
|---|---|
| **P0 (the spike + first usable build)** | Open a workspace folder; file tree; tabs; markdown live preview (headings, emphasis, lists and tasks, links, `[[wikilinks]]`, inline code, fenced code with highlighting, blockquotes, hr); edit, save and autosave; undo/redo; quick open (fuzzy); appearance (light/dark, catppuccin palettes) |
| **P1** | Workspace search, backlinks, outline, find/replace, tables, images, math (KaTeX → native math rendering), front matter, tags, word count, block drag, the hotkeys config, recent workspaces |
| **P2** | Typst (the installed `typst` command), PDF/HTML export, the other markup flavors (org, rst, asciidoc…), vim mode, the slash menu, a plugin system rethought (WASM or Rust), Windows/Linux |

### Differences from the fork’s dev branch

Compared with `origin/dev` at `1a937d7f`, the macOS port covers the document
workflow above with a few different implementations. The `dev` branch still
offers these behaviors that the native port lacks:

- Workspace graph and sidebar resizing. The separate right sidebar supports
  outline, backlinks, search and tags. Each of these views opens on one side
  at a time.
- Branched undo history and automatic points from unsaved edits.
- Vim config imports, macros, and blockwise selections.
- Alternate markup exports use Pandoc’s Markdown conversion.
- Component-based formats such as MDX and MDsveX, and the Electron addon catalog.

## Architecture

Rust workspace in `native/`:

- `hibi-doc`: document model (rope), edit operations, undo tree, markdown parsing. Port Hibi's `src/shared` semantics, or build on `pulldown-cmark`/`comrak`/`markdown-rs` plus Hibi's extensions (wikilinks, alerts, footnotes, tags).
- `hibi-workspace`: filesystem, file identity, watcher (`notify`), metadata index, full-text search, backlinks; replaces the 36k-line Electron main process and its workers (threads, no IPC).
- `hibi-render`: markdown → Rune `El` with marks, blocks and pills, i.e. the live-preview rules (show syntax on the caret line, hide it elsewhere).
- `hibi-app`: Rune views (sidebar, tabs, titlebar, palettes, settings) plus the app state.
- `hibi-bench`: launch-to-editable, RSS and typing latency, reusing Rune's `--trace` and `--script`.

## Oracle: how we know it's right without the old tests

Full audit: `~/workflow/hibi-perf/test-audit/REPORT.md` (727/727 files).

| Value to the port | Files |
|---|---|
| spec-logic | 265 |
| spec-ui | 166 |
| perf | 35 |
| dropped | 198 |
| Electron-only | 43 |
| tooling | 20 |

238 files can be mechanically extracted into input→output vectors.

This is what made Bun's 535k-line Zig→Rust port work: 99.8% of its existing suite passed. We keep a behavior oracle even after dropping Playwright.

1. **Logic test vectors.** Extract inputs and expected outputs from the pure-TS unit tests (parser, source model, word count, fuzzy match, outline, references) into JSON fixtures. The Rust crates must reproduce them.
2. **Golden corpus.** Use synthetic fixtures and explicitly approved copies of notes. Parse, render the outline and round-trip the copies, then compare against Electron's JSON output.
3. **Visual diffs.** Rune `--snap` PNGs of key screens against Electron screenshots of the same notes. We look at differences rather than requiring pixel-equality.
4. **Scripted interaction.** Rune `--script` scenarios (type, select, undo, switch tabs, close tabs: the bugs we fixed tonight become scenarios).

## Agent setup

- Give each worktree a complete user interaction and name the Electron behavior
  it should match. A typical brief covers the entry point, the action and what
  the user should see afterward, including failure and undo where applicable.
- Keep shared app changes small. Integrate command and state changes together
  and rerun the interaction tests on the merged checkout.
- Follow [the native verification instructions](AGENTS.md). Review captured
  interaction states and use the live app for checks that depend on macOS.
  Report which checks ran and which still need a live pass.

## Risks

- **Rune is pre-release and closed to PRs:** pin a revision, and fork if we hit a blocker.
- **Large files** (contiguous `String`): see the mitigation above.
- **Math and Typst rendering quality** without the web stack.
- **IME and accessibility** for CJK users and screen readers.
- **Cost:** many agents over many files is real token spend. Phase 0 is cheap and tells us whether to continue.
