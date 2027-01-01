# Hibi with Nix

The flake at the root of this repository has the app and a Home Manager module. This is all it
takes:

```nix
inputs.hibi.url = "github:sreyassabbani/hibi/native-port";
```

```nix
imports = [ inputs.hibi.homeModules.default ];

programs.hibi = {
  enable = true;
  settings = {
    window.lowercaseUi = true;
    colorscheme.dark = "catppuccin-frappe";
  };
  workspaces."~/notes" = {
    backups = true;
    backupsWhenClosed = true;
  };
};
```

That installs Hibi Native and `hibi-backup`, writes `~/.config/hibi/config.json`, and adds a
launchd job that backs `~/notes` up every 30 minutes while Hibi is closed. It works with Home
Manager on its own and as a module of nix-darwin, where `imports` goes in your
`home-manager.users.<you>`.

**The first build takes several minutes**: the app is compiled on your Mac, with
[Rune](https://github.com/anomalyco/rune) and the Rust toolchain it asks for.

## What it does

- **Only what you write is written.** An option you leave unset isn't in `config.json`, and
  Hibi's Settings decide it. With nothing set, there is no file.
- **Settings still works.** Nothing is locked. A change made there over your config holds until
  your config says something else, and Settings lists what differs.
- **Mistakes fail the build**, with what the setting is for and what it accepts.
- **Names are those of `config.json`**, so `window.lowercaseUi` is `{"window": {"lowercaseUi": …}}`.
  A program's path may start with `~/`.

## Copying your settings out

**Settings → General → Config file** copies every setting that isn't a default, as Nix or as
JSON. Where Settings differs from your config file, its list of differences copies just those.
Paste into your config, rebuild, and they leave the list. Where a copied line says `null`, you went
back to Hibi's default: delete the line in your config, or leave the `null`, which states
nothing. What a folder keeps in its own `.hibi/workspace.json`, such as daily notes, travels
with the folder and isn't copied.

## Options

| option | default | |
|---|---|---|
| `programs.hibi.enable` | `false` | |
| `programs.hibi.package` | the app | `null` installs no app, if you use `tools/install-native` |
| `programs.hibi.backupPackage` | `hibi-backup` | put on PATH and run by the jobs |
| `programs.hibi.settings` | `{ }` | [general settings](#general-settings) |
| `programs.hibi.workspaces.<folder>` | `{ }` | [a folder's settings](#workspace-settings), by a path that starts with `/` or `~/` |
| `programs.hibi.backup.pullAtLogin` | `false` | bring in the remote's commits at login |
| `programs.hibi.backup.path` | Git | what the jobs find on PATH, before `/usr/bin` and `/bin` |

## Backups

A folder that states `backupsWhenClosed = true` (with `backups = true`) is what declares the
job, `org.nix-community.home.hibi-backup`. Hibi sees that it does the work and adds none of its
own. The job runs `hibi-backup --closed`, which reads the settings each time, so:

- Turning backups off for a folder in Settings stops the job backing it up, over your config,
  until the config says something else.
- Turning **Keep backing up when Hibi is closed** on in Settings for another folder works too:
  the same job picks it up.
- `backups.pullAtLogin` adds a second job, `…hibi-backup-login`, which pulls at login.

Both log to `~/Library/Logs/Hibi/backup.log` and show a notification when a new problem turns
up. Git comes from Nix (`programs.git.package` if you use it, with git-lfs if that is on), and
SSH is `/usr/bin/ssh`, which reads your key from the Keychain.

## Finding the app

Home Manager puts Hibi Native in `~/Applications/Home Manager Apps`. Spotlight and the Dock
find it there when Home Manager copies apps, which is its default from
`home.stateVersion = "25.11"`. With an older one it only links them, and the module warns; add:

```nix
targets.darwin.copyApps.enable = true;
targets.darwin.linkApps.enable = false;
```

Copying apps needs App Management permission for your terminal, which macOS asks for on the
first switch.

## Building

`nix build github:sreyassabbani/hibi/native-port` builds the app, and `#hibi-backup` the backup
program alone. Both are for Apple silicon and Intel Macs.

The app is signed ad hoc, like the one `tools/install-native` makes. macOS treats each build as
a new app for permissions, such as access to Documents.

The flake follows nixpkgs' release branch, and takes its Rust from
[rust-overlay](https://github.com/oxalica/rust-overlay), since Rune needs a newer one. To share
your own nixpkgs, add `inputs.hibi.inputs.nixpkgs.follows = "nixpkgs";`.

## General settings

Under `programs.hibi.settings`.

<!-- general -->
| setting | accepts | default | what it does |
|---|---|---|---|
| `colorscheme.mode` | `"system"`, `"light"`, `"dark"` | `"system"` | Light, dark, or the same as macOS. |
| `colorscheme.light` | `"hibi-light"`, `"vscode-light"`, `"catppuccin-latte"` | `"hibi-light"` | The colorscheme used when light. |
| `colorscheme.dark` | `"hibi-dark"`, `"hibsy"`, `"vscode-dark"`, `"catppuccin-frappe"`, `"catppuccin-macchiato"`, `"catppuccin-mocha"`, `"nord"` | `"catppuccin-frappe"` | The colorscheme used when dark. |
| `autosave.enabled` | `true`, `false` | `true` | Save notes as you write. |
| `autosave.delay` | `1`, `2`, `5`, `10`, `30` | `2` | Seconds after the last edit before a note is saved. |
| `recovery.keep` | `true`, `false` | `true` | Keep a copy of unsaved text in case Hibi quits unexpectedly. |
| `recovery.days` | `7`, `14`, `30`, `90`, `365`, `0` | `30` | Days an unclaimed copy is kept. 0 keeps it until the space is needed. |
| `recovery.megabytes` | `128`, `256`, `512`, `1024`, `4096` | `512` | The most space recovery copies may take, in megabytes. |
| `recovery.openAtLaunch` | `true`, `false` | `false` | Open recovered text at launch without asking. |
| `startup.reopenWorkspace` | `true`, `false` | `true` | Open the last workspace at launch. |
| `editor.spellCheck` | `true`, `false` | `true` | Underline misspelled words. |
| `editor.inlineTitle` | `true`, `false` | `true` | Show a note's title above it, where it can be renamed. |
| `editor.markdownMarkers` | `true`, `false` | `true` | Show Markdown syntax on the line being edited. |
| `editor.formattingToolbar` | `true`, `false` | `true` | Show formatting buttons over selected text. |
| `editor.slashCommands` | `true`, `false` | `true` | Typing / offers things to insert. |
| `editor.keybindings` | `"standard"`, `"vim"`, `"helix"` | `"standard"` | The keys that edit a note. |
| `editor.vimStartInInsert` | `true`, `false` | `false` | With Vim or Helix, open notes in insert mode. |
| `editor.vimStatus` | `true`, `false` | `true` | With Vim or Helix, show the mode in the status bar. |
| `editor.keepUndoHistory` | `true`, `false` | `true` | Keep undo history after Hibi quits. |
| `editor.defaultView` | `"normal"`, `"side-by-side"`, `"markdown"` | `"normal"` | How notes open. |
| `editor.syncPreviewScrolling` | `true`, `false` | `true` | Scroll both sides of Side-by-side view together. |
| `editor.smoothCursor` | `true`, `false` | `false` | Fade the cursor instead of blinking it. |
| `editor.tabIndents` | `true`, `false` | `true` | Tab indents. Off, it moves to the next control. |
| `editor.indent` | `"\t"`, `"  "`, `"    "` | `"\t"` | What Tab inserts in a note with no indentation yet. |
| `editor.padding` | 0 to 96 | `48` | Points of space beside the text. |
| `editor.tabLimit` | `0`, `5`, `10`, `20` | `0` | The most tabs kept open. 0 is no limit. |
| `workspace.showAllFiles` | `true`, `false` | `true` | List every file in the sidebar, not only notes. |
| `tools.typst` | a program’s path |  | The typst program to run. |
| `tools.tectonic` | a program’s path |  | The tectonic program to run. |
| `tools.pandoc` | a program’s path |  | The pandoc program to run. |
| `window.statusBar` | `true`, `false` | `true` | Show the status bar. |
| `window.focusOutlines` | `true`, `false` | `true` | Outline the control that has keyboard focus. |
| `window.lowercaseUi` | `true`, `false` | `false` | Write the interface in lowercase. Notes stay as written. |
| `window.hideMdExtensions` | `true`, `false` | `true` | Leave .md off file names. |
| `window.hideMdIcons` | `true`, `false` | `true` | Leave the icon off Markdown files. |
| `backups.committer` | `"Name <email>"` |  | The name and email backups commit with. |
| `hotkeys` | shortcuts by [command](#commands) |  | Shortcuts by command. An empty string leaves a command without one. |
<!-- /general -->

## Workspace settings

Under `programs.hibi.workspaces."<folder>"`.

<!-- workspace -->
| setting | accepts | default | what it does |
|---|---|---|---|
| `keybindings` | `"standard"`, `"vim"`, `"helix"` |  | The keys that edit notes in this workspace. |
| `displayMath` | `"latex"`, `"typst"` |  | What `$$` math is written in. |
| `justfileEnabled` | `true`, `false` | `true` | Offer the recipes of the workspace's justfile. |
| `buildRecipe` | text |  | The justfile recipe Build runs. |
| `exportRecipe` | text |  | The justfile recipe Export runs. |
| `cleanRecipe` | text |  | The justfile recipe Clean runs. |
| `dailyNotes` | `true`, `false` | `false` | A note for each day, and @ links to it. |
| `dailyLog` | `true`, `false` | `false` | Daily notes list the notes changed that day. |
| `typst` | a program’s path |  | The typst program this workspace runs. |
| `tectonic` | a program’s path |  | The tectonic program this workspace runs. |
| `backups` | `true`, `false` | `false` | Commit and push this workspace's changes with Git. |
| `backupMinutes` | 1 to 10080 |  | Minutes between backups. 30 when unset. |
| `backupsWhenClosed` | `true`, `false` | `false` | Keep backing this workspace up when Hibi is closed. |
<!-- /workspace -->

## Commands

`programs.hibi.settings.hotkeys."<command>"` is a shortcut such as `"super+shift+p"`, or `""`
for none.

<!-- commands -->
`settings`, `new-tab`, `new`, `open`, `open-workspace`, `workspace-build`, `workspace-export-just`, `workspace-clean`, `export-pdf`, `export-notes-pdf`, `export-workspace`, `export-static-site`, `history`, `history-selection`, `quick-open`, `save`, `saveAs`, `open-today`, `close-tab`, `reopen-tab`, `toggle-pin`, `group-tabs`, `toggle-group`, `save-tabs-note`, `open-linked`, `switch-linked`, `copy-wikilinks`, `find`, `replace`, `normal`, `side-by-side`, `markdown`, `split-right`, `focus-split-left`, `focus-split-right`, `close-split`, `frontmatter.add`, `format.bold`, `format.italic`, `format.inline-code`, `format.strikethrough`, `format.bullet-list`, `format.numbered-list`, `format.checklist`, `format.cycle-task`, `format.quote`, `format.code-block`, `format.paragraph`, `format.heading-1`, `format.heading-2`, `format.heading-3`, `format.heading-4`, `format.heading-5`, `format.heading-6`, `show-tags`, `show-files`, `show-backups`, `workspace-search`, `show-backlinks`, `toggle-sidebar`, `toggle-right-sidebar`, `previous-tab`, `next-tab`, `extend-tabs-left`, `extend-tabs-right`, `toggle-word-count`, `toggle-zen`, `back`, `forward`, `palette`, `restart-to-update`
<!-- /commands -->
