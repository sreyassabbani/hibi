# History

What Version History is and the rules it keeps. [What Hibi does](features.md) says it to the
person using it; [Architecture](architecture.md) says how the code is laid out.

## The model

- **One row selected is that version, exactly as it was**, formatted or as source. Nothing is
  marked and there is no rail.
- **Two rows are the difference between those two texts**, older to newer. Shift-click or
  Shift+↑/↓ picks the second. **Now** is a row like any other, so "against now" is Shift-clicking
  Now. The rail joins the two.
- There is nothing else to choose. A plain click or plain arrow ends a comparison.

The page / source control is the only switch, and it is remembered.

## Words

- **Moment**: one text the note had: a Git commit, a saved version, an undo point, or **Now**
  (the live buffer, unsaved edits included).
- **Named moment**: a Git commit whose message isn't an automatic `vault backup: <date>` one,
  decided by the message, never by the author.
- **Run**: neighboring unnamed moments of one day, with no named moment between them.

## Timeline

- One list, newest first, with **Now** first.
- Moments sort by time. Commits keep Git's own order even when their clocks disagree.
- Neighbors with the same text merge. A named commit always survives; otherwise the oldest does,
  since that is when the text arrived. A moment identical to Now is not merged into it.
- A run is one **day row** (`Tue, Oct 13`, `3 edits`), closed at first. It stands for its last
  moment. A run of one is a plain row. A day ends at 4 AM.
- The chevron, or → and ← on the selected row, opens and closes a day. Arrows do that only while
  the filter is empty or the list has the keyboard.
- Named rows show their message. Hash, author, full date, old path and message are in the
  tooltip and stay searchable.
- On opening, the newest row below Now is selected. It follows what Git brings until the person
  picks a row.

## The preview

- **One version**: a plain page. As source it is Markdown colored as the editor colors source,
  with line numbers.
- **Two**: as source, the line diff, where unmodified lines fold, with a button that keeps them
  showing; formatted, one page of both versions (below). Green is the newer text and red the
  older, everywhere.
- The footer's caption is the version's date and word count, or `older → newer`, beside the
  counts of added and removed lines. Until two rows have been compared once (kept as state, not a
  setting), one version's caption is followed by `⇧ click another to compare`.
- **Restore** brings back what is on screen, so it is off while two are compared. It names its
  version: `Restore Oct 13`.

## The formatted comparison

The page is built from both versions' parsed blocks, aligned, never by splicing Markdown.

- Removed words stay in place, struck through in soft red; added words are tinted green, and
  underlined too where the tint is too faint on the colorscheme.
- Word by word, cleaned up: changes kept apart by at most two short words (8 characters) or by
  punctuation join into one old phrase then one new one. A word is cut only where just its
  ending changed, and a hyphenated word is replaced whole.
- A paragraph, heading, item or row is **rewritten**, old whole then new whole, when it has six
  words or more and under 40% of them were kept, or under 55% with changes in more than one
  place per four words.
- New and removed blocks get the light green background with an edge, or are struck and soft.
- A paragraph of eight words or more that only moved is shown once, marked `moved`. It has no put-back button
  here; the source view has them.
- Writing that only looks different is tinted lightly and names what changed in a tooltip.
- Math, tables, images, embeds, HTML and front matter show the old block, then the new one. Code
  blocks are compared by line. Text that can't be shown in halves falls back to the same.
- **Invariant:** the page without what is shown as added reads as the older version, and without
  what is shown as removed as the newer one. Random edits test it.

## Filtering and lost text

- The filter matches message, date, author, hash and path. From three characters it also finds
  moments where the phrase **appeared or vanished**, marked `added` or `removed`. Matching
  ignores case and treats any whitespace as one space. The list is flat while filtering.
- An `added` result shows that version, with the phrase marked. A `removed` one doesn't hold the
  phrase, so it opens the comparison with the version before, at the phrase. That needs one
  commit past the list's limit for the oldest row.

## Putting back one change

- Only in comparisons. Hovering or focusing a changed block shows an `undo-2` button, which
  makes the note hold the older side of that block.
- The block is found in the live text by mapping its newer side forward. If that part changed
  since, the button is off and says so. It never guesses.
- It is one undoable edit. The panel, the selection and the scroll position stay.

## The undo tree

Its own list. One step is the text at that step; Shift-click compares any two steps, ordered by
when they were made.

## History of a selection

The same model on one passage, followed back through the differences. Only moments that changed
it are listed. One selected shows the passage as it was then. Restore becomes
`Restore passage` and replaces only the passage. A chip returns to the whole note.

## From Backups

Opening History on a file that would be backed up compares the last backup with Now.

## Rules every change keeps

- Notes without Git, untracked, unsaved, plain-text, and with no history all work.
- Renames, commits that deleted the file, and versions that aren't UTF-8 or are over 2 MiB say
  why on their own row.
- A note edited, reloaded or closed while History is open is never written over.
- Git output is untrusted: keep `is_hex`, never pass text through a shell, bound every read.
- No work per frame grows with the number of versions or the length of a version beyond
  building the rows on screen.
- The panel keeps its size between loading, empty, filtered and full.
