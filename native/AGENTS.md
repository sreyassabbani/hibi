# Working on the native port

These rules apply to everything under `native/`. They extend the repository's
[development instructions](../docs/ai-agents/AGENTS.md); where the two differ
for native work, follow this file.

## What counts as done

A feature is done when someone can use it in the running app, not when its
library compiles.

1. **Test the whole interaction headlessly.** Add a test to
   `crates/hibi-native/src/tests.rs`, or a test module next to the feature, that
   drives the app through `Runtime`: click, type and use shortcuts the way a
   person would, then check the state and the rendered elements. Look at how
   the existing tests use `rt.click`, `rt.key`, `rt.ime`, `rt.elements()` and
   `settle`.
2. **Look at it.** Capture the state you built with `--snap` and open the PNG.
   Add a `scenes` entry in `main.rs` when no existing scene reaches it.
   Compare the result with the Electron app's styles in `../src`.
3. **Say what you didn't check.** A headless runtime can't open native dialogs
   or watch real file timing, and screenshots can't show motion or cursor shape.
   List anything that still needs a check in the live Mac window.
4. **Never hand back code that doesn't compile.** The last thing you run before
   reporting is the full native test suite, and your report quotes its result
   line.

## Building

Run every Cargo command from `native/` through the shared Rust environment:

```sh
devenv --from path:/Users/sreysus/config/envs/rust shell -- cargo test --release -p hibi-native
```

- `.cargo/config.toml` and `Cargo.lock` are ignored by Git. In a new worktree,
  run `sh /Users/sreysus/workflow/hibi-perf/targets/setup.sh <short-name>` from
  the repository root before building. It copies both, points Rune at the local
  checkout and gives the worktree its own copy-on-write build directory with
  Rune already compiled. Rebuilding and testing then takes seconds, and
  checkouts don't wait for each other.
- Delete `/Users/sreysus/workflow/hibi-perf/targets/<short-name>` with the
  worktree.
- Use the release profile for tests and captures. Our crates rebuild in
  seconds; Rune is already built.
- Native-only changes run the native checks above, not `npm run check`. If you
  change `native/tools/*.mjs`, also run `npm run lint`.
- Pipe-filtered output hides failures. Check Cargo's exit status or the
  `test result:` line, not just the absence of errors.

## Editors and panes

`panes.rs` owns which editors a page shows. A page can hold two fields over one
note, and a split has two pages, so never assume there is one editor:

- Use `s.editor()` for the key of the field in use and `s.pane().scroller()` for
  the column it scrolls in. Don't write `"note-editor"` in feature code.
- Use `s.in_source(index)` to ask whether the pane in use shows source.
- Rune records which field has the keyboard in the `TextEdit`. Only the pane in
  use may be given the live buffer's `focused` flag; `panes::editor` handles it.

## Use Rune and Rune Kit first

Rune is pinned, but its source is at `/Users/sreysus/workflow/hibi-perf/spike/rune`.
Before writing a widget, search `crates/rune-kit-core/src/shell`,
`crates/rune-kit-core/src/controls` and `examples/` for one that exists. Rune
Kit already has a tab strip, sidebar rows, trees, dialogs, menus, palettes and
text inputs. Style them with Hibi's tokens through `ui::kit`, instead of
building buttons out of rows.

## Where behavior comes from

- The Electron app in `../src` is the reference for behavior, wording and
  styling. Read the matching component and its CSS before building a feature.
  The [user guide](https://docs.hibi.garden/) says how features should work.
- Hibi's design tokens live in `crates/hibi-theme`. Use them rather than
  literal sizes and colors.
- When the owner's call differs from Electron, the owner wins. Record each
  difference under "Native design rules" below.

## Native design rules

- A selected row or tab stays selected through hover, press and pointer exit.
- Sidebar hover and selection fills have square corners and reach both
  edges. Pad the row contents only. Palette results keep rounded corners.
- A list has one selection highlight, and it glides between items. Draw it with
  `ui::selected`; never fill the selected item itself. The exception is a group
  of selected rows in the file tree, where each row is filled, as in Electron
  (`explorer::mark`).
- Every color comes from the colorscheme. `ui::kit` names each of Rune Kit's
  colors, so a Rune default showing through is a bug there, not at the caller.
- Files, folders, tabs and workspaces have context menus. Add actions in
  `menus.rs`, in Electron's order and wording.
- Settings show only what works natively. Add a setting with its behavior.
- Controls in bars and headers are icon buttons with tooltips, not text.
- The title bar keeps even spacing around the macOS traffic lights.
- Nothing flashes the window background during motion. Keep panes mounted
  and animate their size or clip.
- Use the system file and folder pickers for opening files and folders.

## Working beside other agents

- Several agents may work at once, each in its own worktree. Put a feature in
  its own module, and keep changes to shared files (`main.rs`, `session.rs`,
  `shell.rs` and `commands.rs`) small, so changes merge cleanly.
- Add a command as one row in `commands.rs`. The menu, shortcuts, palette and
  Hotkeys settings all read that table.
- Commit complete work on your branch with a message like
  `native/<area>: <what changed>`. Keep user notes and private files out of
  commits.
