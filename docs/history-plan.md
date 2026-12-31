# History redesign plan

Turns Version History from a list of commits into **one timeline where you pick a stretch of time
and see what changed in it**. Base: `dc1ef921`. Implemented by `claude-sonnet-5-6` subagents.
Read `AGENTS.md` first; its rules (design, headless tests, `--snap` captures, "what counts as
done") apply to every task here.

## Why

Measured on a real note, `YouTube.md`: 58 versions, 49 of them automatic backups.

- A version changes a median of 27 words from the one before it, but differs from the latest text
  by 353 (of ~600). "Compared with now" is mostly noise for older versions.
- Today's diff runs from now back to the old version, so newer writing shows red.
- Reading all 58 versions with one `git cat-file --batch` takes 22 ms. Git never needs to do the
  comparing: load texts once and diff in the app, which also covers local snapshots and undo
  points, which Git can't see.

## Behavior

### Words used here

- **Moment**: one text the note had: a Git commit, a local snapshot, an undo point, or **Now**
  (the live buffer, unsaved edits included).
- **Named moment**: a Git commit whose message isn't an automatic `vault backup: <date>` one.
  This is decided by the message, never by the author.
- **Run**: neighboring unnamed moments of one day, with no named moment between them.
- **Span** `(base, shown]`: what the preview compares. `base` is always the older text.

### Timeline

1. One list, newest first. The "Local snapshots" and "Git commits" headings go away.
2. **Now** is the first row. Restore is disabled on it.
3. Moments sort by time. Commits keep Git's own order even when their clocks disagree: a commit's
   time in the timeline is never later than that of the commit listed above it.
4. Neighboring moments with identical texts merge into one. A named commit always survives (two
   named ones both stay); otherwise the oldest survives, since that is when the text arrived. A
   moment identical to Now is not merged into Now.
5. A run is one **day row**: `Tue, Oct 13`, with `3 edits` at the right. A run of one shows its
   time (`7:11 PM`) instead and has no children. The labels are `Today` and `Yesterday` where they
   fit, and include the year when it isn't this year. A day ends at 4 AM local time, so
   late-night work stays with its evening.
6. Day rows start collapsed. The chevron, or → / ← on the selected row, expands and collapses
   them. Arrow keys do that only while the filter is empty or focus is in the list, so the caret
   still moves in typed text. ← on a child goes to its day row. Child rows show the time, and a
   short reason at the right for undo points that have one (as `points::Reason` labels it).
7. Named rows show the message in medium weight, truncated, with the short date at the right.
8. Hash, author, full date, old path and the original message are in the row's tooltip and stay
   searchable. Rows are one line, about 30 pt high.
9. On opening, the newest row below Now is selected. When Git's moments arrive later, the
   selection moves to the new first row only if the person hasn't picked anything yet.

### What the preview compares

| Selection | `Consecutive diff` | `Net diff` |
|---|---|---|
| A moment | the moment before it → it | it → Now |
| A day row | the moment before its first → its last | its last → Now |
| Now | the newest moment below → Now | nothing: "This is the note now." |
| The first moment ever | nothing → it | it → Now |

- **Green is always the newer text and red the older**, everywhere, the undo tree included.
- The footer holds two segmented controls of icons, each with one gliding thumb, and neither
  changes the other. **Compare with**: `Consecutive diff` (the default; a δ drawn for Hibi on
  Lucide's grid) or `Net diff` (Lucide `triangle`, a Δ). **Show as**: `Rendered` (`file-text`) or
  `Source` (`code-xml`, the default). Both are kept across versions and reopening. They are radio
  groups: Tab reaches each, ← and → choose within it. Tooltips and accessibility labels give the
  name, and there are no shortcuts. A note with nothing to render has only the first. The
  unmodified-lines button sits before them and shows for `Source` only.
- `Source` is the line diff. `Rendered` is the span's newer text, formatted, marked from the same
  diff: added words tinted, a red mark with a tooltip where text was taken, edge bars beside
  widgets, rules and fences. Marks never move text. Put back is offered there too, and never where
  the older side is nothing.
- A **rail**, a 3 pt accent bar at the list's left edge, runs beside the rows whose edits the
  span holds. It is one element that glides, like the selection. It is hidden while filtering.
- The footer's caption replaces the `Navigate` hint and names both ends:
  `Oct 12, 3:32 PM → Oct 13, 11:29 PM · 601 words`. The words are the shown text's. No header
  goes above the diff; it was removed on request. The caption is dropped first when space is short.
- `Restore` puts back the selected moment (for a day row, its last), whichever diff is showing.
- If the commit list was cut at its limit, the oldest listed commit still needs a base: ask Git
  for one more than is listed and use it only as the base.

### Comparing any two

- Shift-click, or Shift+↑/↓, picks a second row. The preview compares **the two texts
  themselves**, older → newer. A day row stands for its last moment.
- Both rows are filled (AGENTS.md allows it for a group). The rail joins them. Neither
  comparison is chosen; Show as still works.
- A plain click, a plain arrow, or choosing δ or Δ ends it. Restore is disabled
  while comparing.
- There's no button for this. Each row's tooltip mentions Shift.

### Undo tree

It keeps its own list. `Consecutive diff` is the parent step → the step, and `Net diff` is the step →
the current text. There are no day rows, rail or two-row compare in it.

### Panel

- Only History grows: width `min(window − 32, 1240)`, total height 85% of the window, centered.
  Backlinks, workspace search and both palettes keep their size and position exactly.
- `palette::dialog` anchors every panel at 12% from the top. Give it a way to place a tall panel
  without changing the other callers' results.
- The list is a fixed 224 pt, or 38% of the panel when the panel is under 590 pt wide.
- The panel must not change size between loading, empty, filtered and full states.

### Finding lost text

- The filter keeps matching message, date, author, hash and path. A query of 3 or more characters
  also finds moments where that phrase **appeared or vanished**: its count in the moment's text
  differs from the count in the moment before. Listing every version that contains it would list
  nearly all of them.
- Matching ignores case and treats any whitespace as one space.
- While filtering, the list is flat: each match is a moment with its date and time, no day rows. A
  text match shows `added` or `removed` at the right in the status colors.
- Selecting a text match scrolls the diff to the phrase and marks it there.
- The placeholder is `Filter history or find lost text…`.

### Putting back one change

- Hovering or focusing a changed block in either diff shows one icon button (Lucide `undo-2`,
  tooltip `Put this back`), which makes the current note hold the **older** side of that block.
- The block is located in the live text by mapping its newer side through the diff newer → Now. If
  that part of the note changed since, there's no safe place for it: the button is disabled and
  its tooltip says `This part changed again since`. It never guesses.
- It is one undoable edit. The panel stays open, Now and the timeline refresh, the selection and
  scroll position stay, and Restore still works (`revision` must be refreshed, or everything reads
  as stale). It is offered when comparing two rows as well.

### History of a selection

- `History of selection` is a command (palette and File menu, no default shortcut) and an editor
  context-menu item if the editor has such a menu. It is enabled when text is selected.
- It opens History scoped to that passage. The passage is followed back from Now, moment by
  moment, through the diffs. Edits touching it are part of it.
- Only moments that changed the passage are listed. The diff shows the passage alone. Where it
  first appeared, its older side is empty and the list ends.
- A chip beside the filter says `Selection` with a close button that returns to the whole note.
- Restore becomes `Restore passage` and replaces only the passage.

## Edge cases every task must respect

- Notes without Git, untracked notes, unsaved notes, notes with no history, plain-text notes.
- Renamed files (each commit has its own path), commits that deleted the file, non-UTF-8 or
  over-2-MiB versions: show the existing message for that row, and use the nearest readable older
  moment as a base for its neighbors.
- Two commits in the same second; commits with odd clocks; duplicate messages.
- A note edited, reloaded or closed while History is open or loading. Never write to a stale
  target; keep the existing `STALE` behavior for edits that come from outside the panel.
- Git output is untrusted: keep `is_hex`, never pass text through a shell, bound every read.
- No work per frame that grows with the number of versions, except building visible rows.

## Structure

`history.rs` is already 1,700 lines, so logic goes in new modules and `history.rs` shrinks.

| File | Holds |
|---|---|
| `hibi-workspace/src/git.rs` | `read_files_at`, the batch read |
| `history_timeline.rs` | moments, merging, runs, rows, spans, labels. No UI, no `State` |
| `history_text.rs` | phrase search, passage tracking, mapping, put-back. No UI, no `State` |
| `history_list.rs` | drawing the timeline list, rail and tooltips |
| `history_load.rs` | reading saved versions and commits off the UI thread |
| `history_apply.rs` | putting back one change of the diff in the preview |
| `history_compare.rs` | the second row of a comparison: picking, extending and resolving it |
| `history_preview.rs` | what the preview holds for the selection |
| `history_find.rs` | which moments gained or lost the filter's phrase, and where to mark it |
| `history_tips.rs` | the tooltips of the four preview buttons |
| `history_controls.rs` | the two segmented controls |
| `history_marks.rs` | where the formatted view marks changes. No UI |
| `history_selection.rs` | the passage of a selection, following it and the timeline of it alone |
| `history_restore.rs` | the Restore button and its write |
| `history_scenes.rs` | the `--snap` scenes |
| `history_view.rs`, `history_diff.rs` | the preview |
| `history.rs` | the panel's state, loading, keys, actions |

## Tasks

### Wave 1: pure code, in parallel, each in its own worktree

**A. Batch read** (`hibi-workspace/src/git.rs` only)

`pub fn read_files_at(root: &Path, files: &[(&str, &str)], max_each: u64, max_total: u64) -> io::Result<Vec<io::Result<String>>>`,
hash and path per file, results in the same order, from a single `git cat-file --batch`.
Write stdin from another thread so a full pipe can't deadlock. Skip the body of an oversized file
without holding it. Past `max_total`, later files get a distinguishable "not read" error
(`ErrorKind::WouldBlock` or a small enum; document it). Reject non-hex hashes and paths with
newlines per file, not for the batch. Handle `missing`, non-blob objects, an early exit, and
invalid UTF-8. Test each, plus renames and several hundred versions. Also let `file_history`
callers tell that the limit cut the list.

**B. Timeline** (new `history_timeline.rs` + its tests, one `mod` line in `main.rs`)

Rules 2–7 and 9 of Timeline, and the span table, as pure functions over
moments `{ id, time, named, title, text: Option<Arc<str>> , … }` where `id` is generic or a small
`Copy` type that can hold today's `history::Target`. Rows carry which moments they stand for, so a
span, the rail's covered rows, and "previous readable moment" are simple index work. Takes the
expanded days as input. Local-time conversion goes through one injectable function so tests don't
depend on the machine's zone. Reuse `history_points`'s time helpers.

**C. Text** (new `history_text.rs` + its tests, one `mod` line in `main.rs`)

- Phrase search: a folded, whitespace-normalized form of a text that maps back to byte ranges, a
  count, and the ranges. Must be cheap to keep per moment and reuse per keystroke.
- `put_back(older, newer, older_range, newer_range, current) -> Option<(Range<usize>, String)>`.
  An insertion or removal point counts as intact only if the text on both sides of it is.
- Passage tracking: given texts newest to oldest and a byte range in the newest, the range in each,
  ending where the passage first appears. Test splits, joins, moves, repeated sentences, emoji and
  other multi-byte text, and an empty older text.
- Look at `undo_tree::{Change, Hunk}` and Rune's diff before writing another diff. All ranges are on
  character boundaries, and nothing panics on any input: add a randomized test.

### Wave 2: the app, one after another on `native-port`

**D. Comparison.** Load every commit's text with A on the Git thread. Put Git, snapshots, undo points
and Now into B's timeline. Consecutive diff / Net diff, the color direction, the four segments, the
caption, undo-tree spans, and removal of the per-commit preview job where the batch replaces it
(texts past the total cap still load on demand). Keep the current list looks for now.

**E. List and panel.** `history_list.rs`: day rows, expanding, named rows, the rail, tooltips, keys.
The larger panel. Captures at 1440×900, 1100×700 and 700×500, dark and light.

**F. Compare, find, put back.** Two-row compare, lost-text search and marking, put back.

**G. Selection history.** The command, menu item, chip, passage diff and passage restore.

### Wave 3: review

**H.** A fresh reviewer reads the whole diff against this plan and the edge cases, and tries to break
it. Findings are fixed, then the full suite runs again.

## Done means

- Every behavior above has a test driving the app through `Runtime`, beside the existing ones in
  `tests/workspace/history.rs` (split that file if it gets unwieldy).
- Existing tests change only where this plan changes behavior, and the report names each one.
- `docs/features.md` and `docs/architecture.md` describe what shipped.
- Scenes exist for: the timeline, an expanded day, Net diff, two-row compare, a text search, and a
  passage. Their captures were opened and looked at.
- `cargo fmt --all --check` and `cargo test --release --workspace` pass, with the result line quoted.
- No warnings and no leftover `allow(dead_code)`.
