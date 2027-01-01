# Architecture

Hibi is one Rust workspace. The window, text layout and controls come from
[Rune](https://github.com/anomalyco/rune), pinned to an exact revision in
`Cargo.toml`.

| Crate | What it owns |
| --- | --- |
| `hibi-native` | The app: views, editing, commands, settings, export |
| `hibi-workspace` | Files and settings: scanning, watching, atomic writes, moves, link rewriting, finding tools, Git history and backups |
| `hibi-semantics` | Outline, word count and fuzzy matching |
| `hibi-lezer-md` | The Markdown parser |
| `hibi-typeset` | LaTeX math, and running Typst, Tectonic and Pandoc |
| `hibi-theme` | Colorschemes, type scale, spacing and motion |

## Settings

`hibi_workspace::settings` declares every setting once (`table`), reads `config.json` (`config`),
keeps `preferences.json` and `state.json` (`store`) and each folder's settings (`workspaces`), and
decides which value wins (`over`, and [the plan](settings-plan.md)). It has no Rune, so
`hibi-backup` reads the same values. In the app, `prefs` adds what needs commands and themes,
`config_file` watches the file on a thread, and `settings/from_config` marks what came from it.
`settings::took_effect` applies a change that didn't come from a control.
`settings::export` spells settings as JSON or Nix, and `settings/copy` puts them on the clipboard.
The flake (`flake.nix`, `nix/`) builds the app and generates `programs.hibi` from
`nix/options.json`. After moving Rune's revision, change `runeRev`, its hash and, if Rune asks for
another Rust, the toolchain in `flake.nix`.
A setting with options is one row whose sentence names them: `settings/sentence` draws the words
as inline links that open a Rune Kit menu or do one thing. Search marks a word by its setting, and
`from_config::beside_word` puts the way back to the config file beside the row's switch.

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

## Version history

`history_timeline` merges commits, saved versions, undo points and the live
buffer into one list of rows and says which two texts each row compares. It has
no UI. `history` owns the panel, and `history_load` reads for it off the UI
thread: the saved versions one by one, and apart from them the Git log and every
commit's text in one batch (`hibi_workspace::git::read_files_at`), up to 32 MiB,
with older commits read when a row needs them. Opening waits up to 12 ms for the
saved versions so a small note's list appears whole. The timeline is rebuilt only
when moments or texts arrive, never per frame. `history_list` draws the rows as a
virtual list, with one selection highlight and one rail pinned over it (two
highlights while two rows are compared; `history_compare` holds those keys and
clicks). `history_find` folds each moment's text once, on the first search that
needs it, and compares the phrase's count with the moment before; typing then
costs a scan of those folded texts. `history_apply` works out whether a changed
block of the diff can be put back once the pointer or keyboard asks, and does it
as one edit. `history_preview` puts the selected version, or the two compared, in
the preview. One version as source is drawn by `history_source`, line by line in a
virtual list; a comparison by `history_diff`; and `history_view` draws the
formatted page of either. For two versions `history_compose`, which is pure,
parses neither again: it aligns their parsed blocks and words and lays out one
page of stretches taken from each, with what was removed, added, moved and
restyled, and one region for each change that can be put back.
`preview/splice.rs` remaps both previews' decorations and widgets onto that page,
and `history_view` paints the marks and lays over each region its name and
put-back button. `history_controls` holds the footer's
one segmented control, and `history_tips` its two tooltips, on Rune's tooltip
machine. The undo tree keeps its own list. `history_scenes` sets up the captures.

History of a selection is the same panel over a second timeline.
`history_selection` turns the selection into a passage, follows it back through
the note's timeline with `history_text::follow` off the UI thread (opening waits
up to 12 ms for it), and builds a `Timeline` of the passage's slices, holding only
the moments that changed it. It stops at the first commit not yet read and reads
on from there. Each slice remembers its whole text, for real line numbers and for
the fences or table header a part needs to render. After a put-back the passage
is found from the edit made, never by searching. `history_restore` owns the
**Restore** button and writes: for a passage, only while the note is still the
text the range was found in.

## Backups

`hibi_workspace::backup` does the work and knows nothing of the app: a run, the
status file and lock in the Git folder, and a read-only summary.
[Backups](backups-plan.md) gives the design: one engine, woken by the app or by
`hibi-backup` (`src/bin`), which builds without Rune. `daily/past` writes the
lists of finished days for both. `backups` in the app decides
when: once a minute it asks each enabled workspace whether it is due, on a
thread. A run is given `Saved` only after every open note of the workspace is on
disk. The view and Settings read the last summary, taken again after a save, a
change in the workspace or in the Git folder, and a run. Changes to Git's
objects are ignored there, since reading the folder touches them. `backups/words`
holds every sentence a state is said in, `split_button` the joined button, and
`backups/scenes` the captures, which make their data up and run nothing.

Connecting is split the same way. `backup/address` reads what was typed, `backup/connect` looks at
the remote and writes the choice, and `backup/github` runs `gh`; every outcome is a value, which
`backups/connect` words and runs off the UI thread. `agent` makes, removes and finds launchd jobs,
and `backups/closed` keeps the app's job in step with the settings. `ssh`, `gh` and `launchctl` are
paths or variables that tests replace, so they reach no network and no launchd.

## Restart to update

`update` watches the bundle the process was started from, through the same kqueue loop as
`config_file`. A build is identified by its code signature's hash: the running one is read from the
kernel, the one on disk with `codesign`, and it is offered only once its signature verifies.
`update/mod.rs` lists the order of a restart. `update/handover` writes the session one Hibi leaves
for the next (unsaved text stays in `recovery`'s copies), and `update/helper.sh` outlives the old
process to start the new one and fall back if it doesn't come up. `nix/Info.plist`'s `HibiHandover`
marks a build that can take a session up.

`tools/install-native` swaps the new bundle in with one rename (`hibi-native swap-bundles`), so
there is never no app or half of one. The launchd job for closed backups keeps pointing at the same
path, and Hibi checks it at launch as always.

The tests use stub bundles, real processes and temporary homes. `stays_open` is their stand-in app
and is ignored on its own.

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
