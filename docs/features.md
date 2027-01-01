# What Hibi does

This page describes how the native app behaves today, including where it deliberately differs from the Electron app on `main`.

## Starting up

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
**Settings → Hotkeys**. In Settings, ⌘F or `/` moves to the search field. Quitting with edits asks for confirmation, including
edits in closed tabs.

⌘; shows the backlinks of the open note. With the sidebar open they are its
Backlinks view. With it closed, or in zen, they come up over the page instead:
every line that links here, under its note, beside a preview of that note with
the line in the middle. Type to filter, ↑ and ↓ to move, Page Up and Page Down
to read on, ↵ to open the note at the link and ⌘↵ to open it to the right.
When nothing links to the note, the panel explains how to add a link.

With the sidebar closed or in zen, ⌘⇧F opens workspace search over the page.
Type to search the notes, including unsaved changes. Use ↑ and ↓ to preview
each match, Page Up and Page Down to read around it, ↵ to jump to it, or ⌘↵ to
open it on the right.

Press Escape or the same shortcut again to return to the editor. Each panel
remembers its own last query until you switch workspaces or quit. Reopening
selects the query so you can type over it and refreshes the results against
the current notes.

## Updating

When the installed app is replaced while Hibi is open, by the installer, Nix or by hand,
**Restart to update** appears at the foot of the sidebar, or at the right of the status bar while
the sidebar is closed. It is also in the command palette and the app menu while it waits. It first
shows when you pause typing, and never opens a dialog. Hibi only looks at its own app on disk:
nothing is downloaded and no version is checked. Ignore it as long as you like; quitting and
opening Hibi normally runs the new version too.

Restarting brings back the window where it was, the workspace, tabs and splits, carets and scroll
positions, the sidebar and, where **Keep undo history** is on, undo history. Unsaved notes come back
unsaved, through crash recovery, without asking. Hibi stays open and says why if it can't keep an
unsaved note safely, for example with recovery turned off or a full disk, or if the new version
doesn't start when tried. If the new version fails after Hibi has quit, it is tried again without
the restored session, then the old version if Nix still has it, and otherwise you are told to open
Hibi again, which brings your tabs and unsaved notes back.

A build run with `cargo run` never offers a restart.

## Tabs

⌘-click a link to open its note in a tab next to the one you are reading, or
⌘⇧-click it to open it there without leaving. ⌘[ and ⌘] go back and forward
through open tabs and jumps within a note, restoring the selection and scroll
position. A new jump after going back replaces the forward history.

⌘-click a tab to add it to a selection and ⇧-click to select a range. ⌘⇧-click
adds a range, and ⌘⌥⇧← and ⌘⌥⇧→ grow or shrink one from the keyboard. The tab
on screen is always part of the selection, and selecting shows nothing else.
⌘-click the tab on screen to take it out and show its neighbor. A plain click,
Escape, typing or clicking in a note ends the selection.

⌘W closes the selection, dragging one of its tabs brings the others with it,
and its menu closes, copies the paths of, or shows two of them side by side.
⌘⇧T reopens what was closed last, all of a group at once, where it was. The
session notes in the sidebar take the same clicks.

Each workspace remembers its tabs, their order and pins, the one shown, splits,
views, expanded folders, and each note's caret and scroll position, and brings
them back when you open it again. The caret follows its line if the file changed
elsewhere. Switching workspaces puts one set away and opens the other. Tabs with
unsaved text, and files from outside the workspace, stay open. This is kept in
Hibi's app data, so nothing is added to the folder, and renaming or moving the
folder starts afresh.

Pin a tab from its menu. Pinned tabs lead the strip as their initial, and ⌘W,
"Close other tabs" and the tab limit leave them. Settings can limit tabs to 5,
10 or 20: past that, the saved tab used longest ago closes, and ⌘⇧T brings it
back.

**Group tab** in a tab's menu, or **Group tabs** for a selection, puts tabs
together behind a colored header and asks for its name. It suggests the folder
they share, and a group without a name shows a dot. Click the header to fold the
group. The tab on screen stays beside it and the header marks unsaved text
among the hidden tabs. Ctrl+Tab and ranges pass over folded tabs.

Drag a tab between two tabs of a group to add it, or past the end to take it out;
the colored line shows which before you let go. Drag the header to move the whole
group. Its menu changes the color, renames, adds a tab, ungroups or closes it, and
⌘⇧T brings a closed group back whole. A note opened from a link joins the group of
the note it came from, both halves of a split stay in one group, and pinning a tab
takes it out. Each workspace remembers its groups.

⌘-click or middle-click a search hit or backlink to open it behind the tab you
are reading. With nothing typed, ⌘P lists open tabs from the last one used, so
Return goes back to it, and ⌘W there closes the selected row's tab.

"Save tabs as note…" writes the selected tabs, or all of them, as a list of
wikilinks, and asks for its name. Any note of links opens the same way: "Open
linked notes" adds them as tabs in the note's order, and "Switch to linked
notes" also closes the other tabs, except pinned and unsaved ones, as one step
that ⌘⇧T undoes. With text selected in the note, only its links count, so one
note can hold several sets. At most 50 open at once.

"Copy as wikilinks" copies `[[name]]`, with folders when two files share the
name. "Export as one PDF…" puts the selected files in one document, each on a new
page. Typst, LaTeX and pictures are left out, and Hibi says which.

## Command line

`hibi-native open` shows the tabs you name, for scripts and agents. It uses the
Hibi that is running, or starts one:

```sh
hibi=~/Applications/"Hibi Native.app"/Contents/MacOS/hibi-native
"$hibi" open -w ~/notes "Reading list" 2026/12/22 --show 2026/12/22
```

A name is a path or a note's name as its tab shows it. A name that fits several
notes, or none, is an error that lists the choices, and nothing on screen
changes. Only the named tabs are shown, except pinned and unsaved ones; `--add`
keeps them all. `--check` prints the files the names stand for without opening
anything. The command prints what it did and exits non-zero if it couldn't.

The tabs appear at once, with a bar along the bottom to undo them, which also
goes back to the workspace you were in. The bar takes no keyboard, waits while
the window is in the background, and leaves when its time runs out or you change
tabs. ⌘⇧T brings back the tabs that were closed. If you are typing, the tabs
wait for a second's pause, and behind a dialog they wait until it closes.
`--background` doesn't bring Hibi forward.

The command reaches the app through a socket in its data folder that only your
account can open, and the socket accepts nothing but `open`. A Hibi from before
this can't be reached: quit it first.

## Page title

The title above a note is its file name. Press Enter or click anywhere else to
rename it. The file is renamed at once and unsaved text is written with it.
Escape cancels. In a workspace, naming a new note creates `<title>.md` in the
workspace folder, and never replaces a file. Without a workspace, a new note
takes the name and waits for ⌘S.

## Files and the sidebar

Drag a file or folder onto a folder to move it there, or below the last row to
move it to the workspace root. A file row stands for its folder. A move never
replaces anything, and open tabs keep their text and undo history. Unlike
Electron, a closed folder also opens when a dragged row rests on it.

⌘-click adds or removes a row, ⇧-click selects a range and ⇧ with the arrows
extends it, Space toggles the row under the cursor, ⌘A selects every row and
Escape goes back to one.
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
reset it to 256 pt, or drag 48 pt past the minimum to collapse it. In a
workspace with backups the left sidebar is at least 283 pt, so the extra button
fits; a narrower saved width is kept for other workspaces. The splitter
also accepts keyboard focus (`←`/`→`, `⇧` for larger steps, `Home`, `End` and
`Enter` to reset), and both widths are saved in `state.json`.

Differences from Electron in the file explorer: **New file** creates the empty
file at once instead of keeping it in memory until the first save.

## Views and splits

Side-by-side view (⌘⇧\) shows Markdown source next to formatted text, or a
`.typ` or `.tex` file's source next to its pages. The Markdown panes share
one note, synchronize scrolling by text, and the pane you aren't typing in
shows where the caret is. Changing views slides the panes and blinks their
content as Electron does, keeps your place, and is instant under reduced
motion. **Open to the right**, **Split right**, ⌘↵ in Quick Open, and dragging
a tab onto the right half of the page show a second tab beside the first, and
each side keeps its own view. The two tabs of a split stand joined in the strip,
in the order of their pages. Dragging one brings the other along, and dragging
it past the other swaps the pages. **Close split** in a tab's menu or the View
menu leaves the side in use. A narrow window shows only the side in use.
A note shown on both sides shares one caret and selection.

Drag the divider between two tabs to resize the split. Double-click to reset it.
With the divider focused, use ← and → for small steps, hold ⇧ for larger steps,
use Home or End to move to a limit, and press ↵ to reset. Each workspace remembers
the proportions of each pair. ⌃⌘← and ⌃⌘→ focus the left and right editors.

## The formatted view

The formatted view and the source share one text buffer and one undo history.
Source shows every character, colored by the theme, with code, math and
frontmatter in monospace. Unlike Electron, its prose keeps the reading font.
Markers such as `**` hide until the caret is on their line.

- **Text.** Headings, emphasis, strong, strikethrough, `==highlight==`, inline
  code, links, wikilinks, rules, and fenced code colored by the theme.
- **Lists.** A plain click flips a checkbox as one undo step. ⌘L turns a line
  into an open task, then a done one, then a plain line. Enter continues a list
  or quote and Tab nests items.
- **Links.** ⌘-click or press ⇧↵ inside a link. Hibi follows relative Markdown
  links to workspace notes and jumps to headings such as `[[Garden#Soil]]`
  and `[[#Soil]]`. An alias such as `[[Garden#Soil|read more]]` changes the label.
- **Wikilink suggestions.** Type `[[` and part of a name or folder. Use ↑ and ↓
  to choose a match, ↵ or Tab to insert it, and Escape to dismiss. Hibi includes
  enough of the folder path to identify the note. Following a missing wikilink
  asks before creating a Markdown note. New notes go in the workspace root unless
  you name an existing folder or use `./` for the current note’s folder.
- **Blank lines.** Every blank line in the file is a line you can click, select
  and type on. Moving the caret or selecting never shifts other text.
- **Quotes.** The `>` marks stay hidden and the text wraps clear of the bar.
  Backspace at the start of a quoted line takes it out of the quote. Vim and
  Helix modes show the marks on the caret's line.
- **Blocks.** Hover over a block to show its grip. Click the grip to select the
  block, or drag it to move the block. Vim and Helix modes leave the grip out.
- **Slash menu.** Type `/` at the start of a line to insert a snippet.
- **Tables and images.** Clicking a table cell shows the table's Markdown with
  the caret in that cell. Local images show below their source line.
- **Math.** `$…$` and `$$` LaTeX is typeset by RaTeX, a Rust port of KaTeX. A
  `typst` fence uses the Typst on your computer, and a workspace can make `$$`
  mean Typst.
- **Properties.** Front matter opens in a panel that edits text, numbers and
  Boolean values, with a YAML editor for nested data. **Add frontmatter** and
  `/frontmatter` insert it.
- **Tags.** Shift-click a hashtag or choose **View → Tags** to browse them.

`.typ` documents show their typeset pages and `.tex` documents use the installed
Tectonic. Both include unsaved text, and build output stays out of your folder.
**Settings → Dependencies** shows which compilers were found.

HTML and footnotes show as source. VoiceOver reads tables and images as their
Markdown.

## Daily notes

Turn on **Daily notes** on a workspace’s page in Settings. It is off by
default. Daily notes keep the layout the workspace already uses, such
as `Journal/YYYY/MM/DD.md` or `YYYY-MM-DD.md`, and `YYYY/MM/DD.md` when there
are none.

- **`@2026.12.20`** is a link to that day's note. The `@` hides until the caret
  is on its line. Open it like any link, with ⌘-click or ⇧↵. A day without a
  note gets an empty one, and the day lists the notes that mention it under
  backlinks. In code, math, front matter and other links it is only text.
- **`@`.** After a space, an opening bracket or quote, or at the start of a line,
  `@` suggests Today, Yesterday and Tomorrow. Keep typing a day's name in plain
  English, such as `fri`, `last fri`, `day before yesterday`, `two weeks ago`,
  `in 3 days` or `dec 14`, or a date such as `12.20`. Accepting writes the date.
- **Quick Open** finds days by the same names, and opens or creates their notes.
  A note whose name starts with what you typed comes first.
- **Open today’s daily note** (`⌘D`) creates the note empty if it is missing.
  It is available and shown on a new tab while the open workspace has daily
  notes, and its shortcut can be changed in **Settings → Hotkeys**. The
  shortcut is the same in every workspace.

**Daily log** ends today's note with the notes created, modified and deleted
today, as `%% LIST CREATED %%`, `%% LIST MODIFIED %%` and `%% LIST DELETED %%`
blocks closed by `%% END %%`. Only those blocks change.

- In a Git repository, today's changes are what differs from the last commit
  before midnight, including untracked files and leaving out ignored ones.
  Nothing in the repository is written. Outside Git, file creation and
  modification times are used, and deletions are seen only while Hibi runs.
- Hidden folders and daily notes aren't listed. A link is the note's name, or
  its path when the name is shared or the note is deleted.
- The lists update about two seconds after the folder changes. An open note
  takes them into its buffer, after you stop typing in it.
- When a workspace opens and at midnight, finished days get their lists from
  Git history, also days Hibi was never open. The latest earlier day that has
  lists gains what it lacks, and each day after it gets its lists if anything
  changed, back to 60 days; without any lists, only yesterday. Nothing is
  removed.

In the formatted view the lists show under small **Created**, **Modified** and
**Deleted** labels, and empty ones don't show. Put the caret in a list to see its
source. This applies to any note with these blocks.

## Backups

Turn on **Backups** on a workspace's page in Settings. It is off by default and
the setting stays on this Mac, so a folder from someone else never starts
pushing by itself. While Hibi is open, the workspace is committed and pushed
every 15, 30 or 60 minutes, and shortly after launch if a run is overdue. The
first run comes a whole period after you turn backups on. The
workspaces in your recent list that have backups on are included, not only the
open one.

The sidebar gains a **Backups** view. It shows when the next run is, what it
will hold (unsaved typing counts), and one line when something is wrong: not
pushed and why, a conflict, a merge under way, or no repository, with a button
to make one. A dot on its button says there is trouble while it is closed.
**Back up now** runs at once; the chevron beside it takes a message, which
becomes a named version in History. Click a note to open its history; a deleted
file opens nothing.

Open notes are saved first. With autosave off only **Back up now** saves them: a
scheduled run backs up what is on disk, and unsaved notes stay unsaved and stay
listed. A scheduled run waits while you are typing or composing, and stops if a
note that it had to save can't be. A conflict with
the remote merges nothing. A file that looks like a secret, is over 100 MB or is
an embedded repository is listed as `left out`, with why in its tooltip; a secret
can be included from its menu. When more than 20
files and more than a quarter of the workspace are gone, nothing is committed
until you agree. Quitting lets a commit finish and leaves the push for next
time.

### A remote

Where the view says `Saved on this Mac only`, **Connect to a remote…** (also **Connect…** in the
workspace's Backups sentence) takes `you/notes`, a link to a repository's page, or any HTTPS, SSH or folder
address. Hibi finds by itself whether SSH or HTTPS works, without prompting you, checks that it
could push without changing anything there, and then backs up. `via SSH` or `via HTTPS` beside the
last push, or the remote's name in Settings, opens it again, with a way to switch. With the GitHub CLI installed and signed in, the
same dialog makes a new private repository for you.

It asks before connecting to a repository anyone can read. It never pushes over what is already
there: a repository with a history of its own, or with a README your notes don't have, is refused,
and an `origin` you already set is only replaced if you agree. A password in a pasted address is
left out and never saved. [The plan](settings-plan.md#connecting-to-a-remote) lists each case.

### While Hibi is closed

In the workspace's Backups sentence, choose **even when Hibi is closed**, and macOS runs the
`hibi-backup` inside the app. It appears once in System Settings under Login Items, and logs to
`~/Library/Logs/Hibi/backup.log`. Turning it off, turning backups off or removing the workspace
from your list stops it. If another launchd job already backs the folder up, the words' tooltip
says which and Hibi adds nothing. One that reads your settings, such as the [Nix module](#nix)'s,
does what the sentence says. It needs the installed app.

### Without Hibi open

`hibi-backup` is the same backup in a small program, for a terminal or a timer of your own.
It shares Hibi's lock and schedule, so the two never run at once, and Hibi shows
what it did. Build it with
`cargo install --locked --path crates/hibi-workspace --bin hibi-backup`.

    hibi-backup ~/notes                    # back up now
    hibi-backup -m "Before the trip" ~/notes
    hibi-backup --due --notify ~/notes     # only when due, for a timer
    hibi-backup --pull ~/notes             # bring the remote's commits in first

With cron, waking every minute and keeping a log:

    * * * * * "$HOME/.cargo/bin/hibi-backup" --due --notify "$HOME/notes" >>"$HOME/Library/Logs/hibi-backup.log" 2>&1

With launchd, save this as `~/Library/LaunchAgents/local.hibi-backup.plist`,
with your own paths, and `launchctl load` it:

    <plist version="1.0"><dict>
      <key>Label</key><string>local.hibi-backup</string>
      <key>ProgramArguments</key><array>
        <string>/Users/you/.cargo/bin/hibi-backup</string>
        <string>--due</string><string>--notify</string>
        <string>/Users/you/notes</string>
      </array>
      <key>StartInterval</key><integer>60</integer>
      <key>StandardOutPath</key><string>/Users/you/Library/Logs/hibi-backup.log</string>
      <key>StandardErrorPath</key><string>/Users/you/Library/Logs/hibi-backup.log</string>
    </dict></plist>

A second job with `RunAtLoad` and `--pull` brings the other computer's work in
at login (`hibi-backup --closed --pull` does it for every folder that is backed up while Hibi is
closed). It reads your config file and Hibi's preferences, so the interval and
committer match the app, and `--committer "Name <email>"` overrides the latter. With `--due` it
does nothing for a folder whose backups you turned off; one you never set up runs every 30 minutes. It backs up what is saved to disk, not what
is only typed. `hibi-backup --help` lists the exit codes, and
[Backups](backups-plan.md) says the rest.

## History and recovery

**File → History** (⌘G, or **Version history…** from a file, tab, or page title's
right-click menu; in a workspace with backups, ⌘G with the left sidebar open
shows the Backups view instead, and pressed again goes back) opens **Versions** and the **Undo tree** in a large panel, with
a filter field and a preview. **Versions** is one timeline, newest
first: **Now** (the note as it is, unsaved edits included), then Git commits,
saved versions and undo checkpoints together, one line each. A commit with a
message of its own is listed by that message. Automatic `vault backup: <date>`
commits and local snapshots are grouped by day, a day ending at 4 AM. Days start
closed; the chevron, or `→` and `←`, opens and closes one (while the filter is
empty, so the arrows still move the caret in typed text). Neighbors holding the
same text are listed once. A row's tooltip has the full date, hash, author, old
path, message or a summary of the edit. While filtering, the list is flat, each
match with its date and time.

The filter also finds lost text. From three characters on it lists the versions
where that phrase **appeared or vanished**, marked `added` or `removed`, and Now
if unsaved edits did either. Case and line breaks don't matter. A version that
only moved the phrase isn't listed. Choosing a match scrolls the diff to the
phrase and rings it, opening unmodified lines if it is inside them. Where the
phrase was removed, the version no longer holds it, so choosing it compares it
with the version before. Versions
whose text isn't loaded aren't searched, and the list says how many.

To bring back one change without restoring a whole version, compare, point at a
change, or Tab to it, and press its **Put this back** button: the note then holds
the older side of that change. It's one edit you can undo, and History stays
open. Where that part of the note changed again since, the button is off and
says so.

Selecting one row shows that version exactly as it was, with nothing marked.
**Shift**-click a second row, or press `⇧↑` / `⇧↓`, to compare any two: the
preview shows what changed from the older to the newer, a bar at the list's left
edge joins the rows, and the footer names both. **Now** is a row like any other,
so Shift-clicking it compares a version with the note as it is. A day stands for
its last version. A plain click or a plain arrow goes back to one. In the filter
field `⇧←`, `⇧→`, `⇧Home` and `⇧End` still select text.

A pair of icon buttons in the footer chooses how to show it, and the choice is
kept. **Source** (the default) shows one version as Markdown, colored as in the
editor, with line numbers; two are shown as a line-by-line diff, green for the
newer text and red for the older, with a button that keeps unmodified lines
showing. **Rendered** shows one version as a formatted page. For two it shows both in
one page: removed words stay where they were, struck through in soft red, and
added words are tinted green. Small edits are marked word by word. A paragraph
with little in common with what it replaced is shown whole, the old one struck
and then the new one on a light green background, as are new and removed blocks.
A paragraph that only moved is shown once, marked `moved`. Writing that only
looks different is lightly tinted and says what changed when you point at it.
Tables, math, images and front matter show the old block, then the new one; code
blocks are compared line by line. Plain-text notes have no
Rendered view, and very long versions are shown only as source.

**Restore** puts back the version on screen (for a day, its last). It is off
while two are compared. A version that can't be read says why instead. Returning
to a version is itself an edit you can undo. Saved files keep their undo tree
across restarts unless you turn it off in **Settings → Editor → Undo history**.
Unsaved edits are copied to crash recovery files and offered on the next launch,
and never overwrite a file that changed on disk.

The button names that version by its date, as in `Restore Oct 13`, and adds the
time for one of several in a day: `Restore Oct 12, 5:39 PM`. Where it is off, or
in a narrow window, it just says **Restore**; its accessible name always gives
the date and time. The controls beside it stay where they are as you move
through versions.

**History of selection** asks what happened to one passage. Select some text and
choose it from the palette, the **File** menu or the editor's right-click menu;
it is off with nothing selected, and works in formatted and source panes, on
either side of a split. A selection stands for whole words, along with any
Markdown syntax that formats all of what it covers, so picking a bold word in
the formatted view takes its `**` too. Selecting the whole note opens plain
History.

History then lists only the versions that changed the passage, down to the one
where it first appears, and shows the passage alone, with its line numbers in
the note. Source and Rendered, comparing two rows, the filter and **Put this
back** all work on the passage. **Restore passage** replaces only the
passage, as one edit you can undo, and leaves it selected; this button keeps
its date even in a narrow window. The **Selection** chip
beside the filter closes to the whole note on the same version. The **Undo tree**
keeps showing the whole note.

Following a passage back is a best guess from the differences between versions.
It goes through edits and follows a passage that moved as it was. It stops where
the whole of a passage was written anew, or where the passage is missing from a
version, even if it came back later. A guess is only ever shown: before writing,
Hibi checks that the note is still the one the passage was found in.

## Exporting

**File → Export as PDF** exports the current Markdown, text, Typst or LaTeX
note. Website export writes one HTML file or a static folder with navigation,
search, a site graph and optional password protection. The password is never
saved.

## Vim and Helix

**Vim.** **Settings → Editor → Vim** enables normal, insert, character
visual and line visual modes in source panes. Common motions, edit
operators, the unnamed register, basic file commands and ranged Ex
substitutions use the same buffer as formatted view. The Electron
integration also supports Vim configuration imports, blockwise selections,
and macros.

**Helix.** **Settings → Editor → Keybindings** selects between Standard,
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

## Settings

A setting with options is one row: its name, a sentence, and its switch. The underlined words in
the sentence are the options: *Saves 2 seconds after you stop typing*, or *Every 30 minutes to
you/notes, even when Hibi is closed*. Press a word, by pointer or with Tab and Return, to choose
from a menu, or to open a dialog for a name or address. With the switch off, the sentence says what
happens instead, and the values are kept. Search finds an option by what it is and marks its word.
Nix and the config file keep the same setting names.

## Config file

Hibi reads `~/.config/hibi/config.json` if you make one, and never writes it. Use it to keep
settings in a dotfiles repository or set them from Nix. It takes the same names as
`preferences.json`; [`nix/options.json`](../nix/options.json) lists every one with its values.

    {
      "colorscheme": { "mode": "dark", "dark": "nord" },
      "editor": { "keybindings": "vim" },
      "backups": { "committer": "Notes backup <me@example.com>" },
      "hotkeys": { "quick-open": "super+j" },
      "workspaces": {
        "~/notes": { "backups": true, "backupMinutes": 15 }
      }
    }

Changes to the file apply while Hibi runs. A shortcut there needs ⌘, ⌃, ⌥ or a function key.

Nothing in it is locked. Change a setting in Settings and your value applies until the file's
value for it changes. Such a row has an icon that goes back to the file, and Settings shows how
many differ, with a list. If the file can't be read, a notice names the line and Hibi keeps the
last good values. An unknown name or a wrong value is ignored and named in Settings.

**Settings → General → Config file** copies every setting that isn't a default, as Nix or as JSON,
and the list of differences copies just those. Paste them into your file and they leave the list.

**Settings → General → Backups** says who backups commit as (or `backups.committer`): each
repository's own name unless you give one. A workspace's Backups row offers it from its menu.

## Nix

The repository is a flake with the app, `hibi-backup` and a Home Manager module, `programs.hibi`.
It writes only the settings you state into `config.json`, fails the build on a wrong name or value,
and declares the backup job for folders that state `backupsWhenClosed`. [Hibi with Nix](nix.md)
has the whole of it.

## Workspace tools

Workspaces are listed at the foot of the Settings sidebar. Pick one, or
right-click a workspace and choose **Workspace settings…**. Its page has daily
notes, backups, the language of `$$` blocks, the justfile choices and what it answers
differently from the app, such as keybindings or a compiler. Keybindings, math
and justfile choices are saved in the folder, in `.hibi/workspace.json`, so they
travel with it. Compiler overrides stay on this Mac: a folder never chooses
which program runs. Settings saved by earlier versions move into the folder the
first time they are read. The file is read when the workspace opens and when
Settings shows, not while it is open.

With `just` installed, run recipes from the workspace's page or the command
palette. A recipe called `build`, `export` or `clean` is used as is. Otherwise
the palette asks which one, once. Recipes read the files on disk. A recipe that
takes an argument receives the active note's folder relative to the workspace.

When a note on screen has Typst math in a `$$` block that is read as LaTeX, a
notice offers to switch the workspace to Typst. It shows once for each
workspace until Hibi restarts, and leaves after five seconds.

Standalone Typst previews use installed `typst watch`. Hibi stages unsaved
edits in a temporary project, retains the last good pages during a compile
error and releases the watch process after the preview worker is idle. Typst
fences and PDF export still compile on demand.

## Other document formats

**Alternate markup.** An installed Pandoc converts Org, reStructuredText,
AsciiDoc, Djot, MediaWiki, Textile, and Creole for preview and export.
Their source remains editable in Source or Side-by-side view. Use
**Settings → Dependencies → Pandoc** to choose a program if automatic
discovery fails. Workspace HTML includes these documents when Pandoc is
available. All seven readers were verified with Pandoc 3.15.

## Not here yet

Compared with the Electron app, this branch has no addons, workspace graph, Vim configuration imports, or component formats such as MDX. It runs on macOS only.
