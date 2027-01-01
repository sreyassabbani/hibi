# Working on hibi

This branch is the native macOS app. The Electron app lives on `main`; nothing
here depends on it. [What Hibi does](docs/features.md) describes the behavior and
[Architecture](docs/architecture.md) describes the code.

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
3. **Say what you didn't check.** A headless runtime can't open native dialogs
   or watch real file timing, and screenshots can't show motion or cursor shape.
   List anything that still needs a check in the live Mac window.
4. **Never hand back code that doesn't compile.** The last thing you run before
   reporting is the full native test suite, and your report quotes its result
   line.

## Building

```sh
cargo run --release -p hibi-native
cargo test --release --workspace
cargo fmt --all
```

- Use the release profile for tests and captures. Rune is slow in debug.
- To capture a scene, run `cargo run --release -p hibi-native -- --scene samples --snap /tmp/hibi.png --scale 1 --at 1`.
  Add `--chrome` to include the traffic lights.
- Set `HIBI_NOTE` to open one file, `HIBI_WORKSPACE` to open a folder, or
  `HIBI_THEME` to override the theme.
- Set `HIBI_NATIVE_DATA_DIR` to a temporary folder when running the app for a
  check, so it can't touch your own settings.
- Pipe-filtered output hides failures. Check Cargo's exit status or the
  `test result:` line, not just the absence of errors.
- Machine-specific build settings go in `.cargo/config.toml`, which Git ignores.
- The README's recordings are scripted in `tools/demo/clips.py`. After a change they
  show, record them again with `tools/demo/record.py`, which explains how.

## Editors and panes

`panes.rs` owns which editors a page shows. A page can hold two fields over one
note, and a split has two pages, so never assume there is one editor:

- Use `s.editor()` for the key of the field in use and `s.pane().scroller()` for
  the column it scrolls in. Don't write `"note-editor"` in feature code.
- Use `s.in_source(index)` to ask whether the pane in use shows source.
- Rune records which field has the keyboard in the `TextEdit`. Only the pane in
  use may be given the live buffer's `focused` flag; `panes::editor` handles it.

## Use Rune and Rune Kit first

Cargo keeps Rune's source under `~/.cargo/git/checkouts/`. Before writing a
widget, search `crates/rune-kit-core/src/shell`, `crates/rune-kit-core/src/controls` and `examples/` for one that exists. Rune
Kit already has a tab strip, sidebar rows, trees, dialogs, menus, palettes and
text inputs. Style them with Hibi's tokens through `ui::kit`, instead of
building buttons out of rows.

## Design rules

- A selected row or tab stays selected through hover, press and pointer exit.
- Sidebar hover and selection fills have square corners and reach both
  edges. Pad the row contents only. Palette results keep rounded corners.
- A list has one selection highlight, and it glides between items. Draw it with
  `ui::selected`; never fill the selected item itself. The exception is a group
  of selected files or tabs, where each is filled (`explorer::mark`,
  `ui::picked_tab`). `picked.rs` holds the Shift and ⌘ clicks of a flat list.
- Every color comes from the colorscheme. `ui::kit` names each of Rune Kit's
  colors, so a Rune default showing through is a bug there, not at the caller.
- Every icon is a Lucide one from `icons.rs`, copied as Lucide draws it, except
  Typst's own mark and the TeX logo, which Lucide lacks. Rune Kit's own `glyphs`
  are another set, so don't use them; `icons::GLYPHS` replaces the ones its controls draw.
- Files, folders, tabs and workspaces have context menus. Add actions in
  `menus.rs`.
- Settings show only what works natively. Add a setting with its behavior.
- Controls in bars and headers are icon buttons with tooltips, not text.
- A control that needs a tooltip to be understood is a sign it may not be needed. Prefer
  selecting things over switching modes, and look for a gesture that already covers it.
- The title bar keeps even spacing around the macOS traffic lights.
- Nothing flashes the window background during motion. Keep panes mounted
  and animate their size or clip.
- Nothing fades unless it names a transition. The app view sets
  `cx.default_transition(rune::Transition::none())` for the whole tree, including virtual rows.
- Use the system file and folder pickers for opening files and folders.
- Moving the caret or selecting text never moves other text. Revealed syntax goes
  in space that is already there.
- Destructive actions are red, with a soft red hover, and ask first when they
  can't be undone.
- Settings get a label, not a paragraph. Add help text only when the label can't
  say what would surprise someone.
- Code inside a sentence is a chip, drawn by `ui::code`. A path beside the name or label it
  belongs to is small grey monospace with no chip, drawn by `ui::path`, with `~` for the home
  folder. Don't draw a chip with `Span::bg`: it reserves no room and touches the words around it.

## Keeping changes small

- Put a feature in its own module, and keep changes to shared files (`main.rs`, `session.rs`,
  `shell.rs` and `commands.rs`) small, so changes merge cleanly.
- Add a command as one row in `commands.rs`. The menu, shortcuts, palette and
  Hotkeys settings all read that table.
- Commit complete work on your branch with a message like
  `<area>: <what changed>`. Keep user notes and private files out of
  commits.
