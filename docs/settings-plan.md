# Settings plan

Where every setting lives, who may set it, and how someone configures Hibi from Nix or a dotfiles
repository without losing the Settings pages.

## Five questions about a setting

1. **What it applies to:** everything, or one workspace.
2. **Where it travels:** with the folder, with the person, or nowhere (this Mac).
3. **Who set it:** nobody (the default), the folder, the person in Settings, or the config file.
4. **Is it a choice?** A color scheme is. A sidebar's width, a window's place or "already imported" is
   state: it is remembered, not chosen.
5. **Can it run a program, send notes somewhere or name who commits?** Then a folder must never set it.

## Files

| File | Written by | Holds |
|---|---|---|
| `~/.config/hibi/config.json` | the person, or Nix | choices, general and per workspace. Hibi only reads it |
| `<data>/preferences.json` | Settings | the choices that differ from the default, and the changes made over the config file |
| `<data>/state.json` | Hibi | state: the two sidebar widths, and that Electron's hotkeys were imported |
| `<workspace>/.hibi/workspace.json` | Settings | what travels with the folder |
| `<git dir>/config` | Git | remote, signing. Hibi asks Git and never keeps a copy |

`<data>` is the Application Support folder, or `HIBI_NATIVE_DATA_DIR`. The config file's place is fixed,
because an app opened from the Dock has no shell environment; `HIBI_CONFIG` overrides it for tests and
captures (empty means none), and a capture never reads the person's own file.

`config.json` and `preferences.json` have one shape, so anything can be moved between them:
general settings by group, and `workspaces`, an object keyed by folder (`~/` allowed).

## Which value wins

**The last word wins, and a difference is never silent.** Nothing is locked: a setting the config file
states is changed in Settings, by a command, a shortcut or a menu like any other. There are no rebuilds
between trying a shortcut and keeping it.

The more specific wins:

1. a change made over the config file's current value, for this workspace
2. the config file, for this workspace
3. Settings, for this workspace
4. the folder's own `workspace.json` (never for settings of question 5)
5. a change made over the config file's current value, in general
6. the config file, in general
7. Settings, in general
8. the default

A change over the config file is kept in `preferences.json` under `overConfig`, with the value it was made
over. It holds while the file still says that. When the file's value for that key changes, or the file
starts stating it, the file has spoken last: its value applies and the change is dropped. When the file
stops stating it, the person's value stays as an ordinary choice. Setting the config's value again by
hand removes the change. Hotkeys do this per command, workspaces per key. A workspace or key the file
doesn't mention behaves as if there were no file. State is never involved.

A value from the file shows nothing but a tooltip, `From your config file`. A row changed over it has a
small muted icon that goes back, with `Your config file says <value>`. While there are any, Settings shows
`3 settings differ from your config file`, which opens the list, each with `Go back`, and one for all.
`Settings::differences` gives the same list as data, for copying it out.

The file is read at launch and again when it changes, including when it is a link that is swapped, as
Home Manager does. A thread watches it with kqueue; nothing polls. A file that can't be parsed changes
nothing: the last good values stay, and one quiet notice names the line. That holds at launch and for
`hibi-backup` too: a copy of the file as it last made sense, `config.last-good.json`, is kept in `<data>`. So
a slip neither stops what the file turned on nor starts what it turned off.
An unknown key or a wrong type is ignored alone and named in Settings; the rest applies. While the file has
such a problem, no change made over it is dropped for seeming unstated. Hibi never writes, moves or
repairs this file.

If the file is broken at launch, no copy is there and nothing else says whether to autosave, autosave stays off, as it does
when Hibi's own preferences can't be read.

## One table

Every setting is declared once, in `hibi_workspace::settings`: its key, type, default, allowed values or
range, a one-line description, what it applies to, where it travels and whether a folder may set it.
Reading, writing, the config file's checks and the published schema come from that table. A test fails
when the committed schema (`nix/options.json`) no longer matches it. After changing a setting:

    HIBI_WRITE_SCHEMA=1 cargo test --release --workspace

That also writes the reference in `docs/nix.md` and the copied examples in `nix/`.

The justfile recipes stay settings a folder may set: a recipe runs only when the person runs it.

## Moving existing files

The old `preferences.json` held every default. Loading it once drops values equal to their default, moves
state to `state.json`, turns `vim` and `sourceView` into the keys that replaced them, keeps keys Hibi
doesn't know, and leaves a copy as `preferences.before-split.json`. Autosave is written out, and so is
`backups: false`, which tells a timer to leave the folder alone. Nothing the person sees changes. An
interrupted move is safe to run again, and so is a move after an older Hibi has written the file.

A save writes only what that Hibi changed, onto what is on disk, under a lock (`preferences.lock`).

## Who commits backups

The name belongs to the backup, not to the repository: with it in `.git/config`, a person who commits there
by hand signs as the backup. So `backups.committer` is a setting (config file or this Mac's Settings), used
only for the commits a backup makes, as author and committer. Without one, the repository's own
`user.name` and `user.email` are used, as now, and still never the global identity. A signed repository
with no `user.signingkey` signs with the key of the repository's own name, so a different committer doesn't
change the key. `hibi-backup` reads the same setting, and `--committer` overrides it.

`hibi-backup` reads the config file and this Mac's preferences for the folder, so the interval and the
committer match the app. `--due` does nothing for a folder whose backups were turned off; a folder nothing
was ever said about still runs, as before. A run by hand always runs.

## Connecting to a remote

One dialog, opened from **Connect to a remote…** where the panel says `Saved on this Mac only`, or from
the remote's name, or **Connect…**, in the workspace's Backups sentence. The person is never asked to choose HTTPS or SSH.

- **An address**, in any form: `you/notes`, a page's link, HTTPS, `git@host:path`, `ssh://`, any host, or a
  folder. Anything that could be an option or run a program is refused. A password or token in a pasted
  address is dropped, said, and never written down.
- **A new private repository on GitHub**, when `gh` is installed and signed in, named after the folder.
  Always private. Without `gh`, only the address, and a link to make a repository on github.com.
- Hibi tries the forms that can work, without prompting: SSH in batch mode, HTTPS with Git's own credential
  helper. SSH wins when both do. That pushing works is checked with a dry run, which changes nothing there.
  It then shows `via SSH` or `via HTTPS`, with a way to switch, which checks before it changes anything.
- **Public means a warning.** If the repository can be read without signing in, Hibi asks before anything is
  pushed; if it can't find out, it says so and asks. Later backups don't look again, and the dialog says so.
- A failure is one line: what is missing and the next step.

What is there decides what happens. Nothing is ever forced, and unrelated histories are never merged.

| What Hibi finds | What it does |
|---|---|
| An empty repository | Connects and pushes this branch |
| Commits this folder shares history with, behind, ahead or diverged | Connects; the first run brings them in with the usual safe merge, and a conflict merges nothing |
| The same, on a branch with another name | Pushes to that branch |
| Only a README or licence, and this folder has commits | Refuses: use an empty repository |
| Unrelated history | Refuses: use an empty repository |
| Only a README or licence, and this folder has no commits | Takes it up by fast-forward first; refuses if a file here is in the way |
| Other content, and this folder has no commits | Takes it up if the folder is empty, else refuses |
| `origin` already is this repository | Keeps its address if it works |
| `origin` is something else | Asks, then points `origin` here |
| Another remote already is this repository | Uses it |
| This folder is part of a larger repository | Asks, since all of that history goes |
| A folder inside this repository, as the address | Refuses |

## Backups while Hibi is closed

`even when Hibi is closed` in the Backups sentence, a workspace setting (`backupsWhenClosed`), off by default and kept
on this Mac. There is **one** launchd job for all workspaces, `is.sreyas.hibi-native.backup`, so Login Items
has one entry. It runs `hibi-backup --closed` from inside the app every minute; that reads the settings each
time, and backs up the folders that have backups on, ask for this and still exist. It logs to
`~/Library/Logs/Hibi/backup.log`, which is kept to two files of 512 KiB.

The app adds the job when a folder wants it and no other loaded job already backs that folder up, and
removes its own when none does. So a job made by something else wins, and the words' tooltip says which. Two jobs
could not collide anyway, as they share the lock and the schedule. An app update keeps the job; a moved app
rewrites it at its next launch. A development build, a translocated app, or one started with its own data
folder leaves launchd alone and says why.

## Nix

A flake at the repository's root, described for its users in [Hibi with Nix](nix.md).

- `packages`: `hibi`, the app with `hibi-backup` inside, and `hibi-backup` alone. Both build in
  Nix: the bundle is signed ad hoc by `rcodesign`, and the icon made by `libicns`. The toolchain is
  Rune's, from rust-overlay, since no nixpkgs release for Intel has it.
- `homeModules.default`: `programs.hibi` with `package`, `settings` and
  `workspaces.<folder>`, generated from `nix/options.json` at evaluation, so the module needs no
  edit for a new setting. Unset options are `null` and are not written; `null` in `config.json`
  states nothing either, so that a copied `null` means the same in both. An unknown name is caught
  by a `freeformType` that suggests the right one. With nothing stated there is no `config.json`.
- A workspace that states `backupsWhenClosed` adds the job, which runs `hibi-backup --closed` from
  the store. It covers every folder whose settings ask, so the app adds none, and its switch and
  Settings' Backups switch still decide. `backup.pullAtLogin` adds a second job with `--pull`,
  which runs whether or not a backup is due and counts as keeping nothing backed up.
- **Copy as Nix** and **Copy as JSON** (`hibi_workspace::settings::export`): the differences from
  the config file, or everything that isn't a default, except state and what a folder keeps. Folders
  are spelled as the config file spells them, else from `~/`.
- `nix flake check` evaluates the module against a stand-in for Home Manager, without building the
  app, and compares what it writes from `nix/copied.nix` with `nix/copied.json`, both written by the
  app's tests. It also fails when Cargo.toml's Rune revision isn't the one `nix/shared.nix` holds
  the hash of.

A workspace has no flake or devenv of its own: those set up a shell, which an app opened from the Dock never
sees, and a folder must not choose what runs. Pinning a compiler for one folder may come later, with the
person's approval for that folder.

## Tasks

1. The table, the split, precedence, reloading and `backups.committer`.
2. Connecting to a remote, and backups while closed.
3. The flake, the Home Manager module and Copy as Nix, checked by building a real configuration.
4. A review by a fresh agent.
