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
| `<data>/preferences.json` | Settings | only the choices that differ from the default |
| `<data>/state.json` | Hibi | state |
| `<workspace>/.hibi/workspace.json` | Settings | what travels with the folder |
| `<git dir>/config` | Git | remote, signing. Hibi asks Git and never keeps a copy |

`<data>` is the Application Support folder, or `HIBI_NATIVE_DATA_DIR`. The config file's place is fixed,
because an app opened from the Dock has no shell environment; `HIBI_CONFIG` overrides it for tests and
captures, which never read the person's own file.

`config.json` and `preferences.json` have one shape, so anything can be moved between them:
general settings by group, and `workspaces`, an object keyed by folder (`~/` allowed).

## Which value wins

The more specific wins, and between equals the config file wins over Settings:

1. the config file, for this workspace
2. Settings, for this workspace
3. the folder's own `workspace.json` (never for settings of question 5)
4. the config file, in general
5. Settings, in general
6. the default

A setting the config file decides is shown with a lock and can't be changed in Settings; the tooltip says
`Set in ~/.config/hibi/config.json`. A value in Settings that is overridden is kept, and applies again when
the config file stops saying it. Commands that change a locked setting (a shortcut, the palette, a menu)
say so instead of doing nothing.

The file is read at launch and again when it changes, including when it is a link that is swapped, as
Home Manager does. A file that can't be parsed changes nothing: the last good values stay, or those from
Settings at launch, and one quiet notice names the line. An unknown key or a wrong type is ignored alone and
named in Settings; the rest applies. Hibi never writes, moves or repairs this file.

## One table

Every setting is declared once: its key, type, default, allowed values or range, a one-line description,
what it applies to, where it travels and whether a folder may set it. Reading, writing, locking, the
Settings pages' search, "Copy as Nix" and the published schema all come from that table. A test
fails when the committed schema (`nix/options.json`) no longer matches it.

## Moving existing files

`preferences.json` holds every default today. Loading it once drops values equal to their default, moves
state to `state.json`, keeps keys Hibi doesn't know, and leaves a copy as `preferences.before-split.json`.
Nothing the person sees changes. An interrupted move is safe to run again.

## Who commits backups

The name belongs to the backup, not to the repository: with it in `.git/config`, a person who commits there
by hand signs as the backup. So `backups.committer` is a setting (config file or this Mac's Settings), used
only for the commits a backup makes. Without one, the repository's own `user.name` and `user.email` are used,
as now, and still never the global identity. `hibi-backup` reads the same setting, and `--committer` overrides it.

## Connecting to a remote

Shown where the panel says `Saved on this Mac only`. The person is never asked to choose HTTPS or SSH.

- **Create a private repository on GitHub**, when `gh` is installed and signed in. The name is suggested from
  the folder and can be edited. Always private.
- **Or an address**, in any form: `you/notes`, a page's link, HTTPS or SSH, any host. Hibi tries the
  forms that can work, without prompting, and keeps the one that can push. It then shows `via SSH`
  or `via HTTPS`, with a way to switch. When none works it says what is missing, in one line, with
  the next step.
- **Public means a warning.** If the address can be read without signing in, Hibi asks before anything is
  pushed: `Anyone can read this repository.`
- A repository that already has other commits isn't pushed over: unrelated histories stop with an
  explanation. An existing `origin` is never replaced without asking.

## Backups while Hibi is closed

`Keep backing up when Hibi is closed`, off by default, under Backups. It adds a per-user launchd job that runs
the `hibi-backup` inside the app, visible in macOS Login Items. Turning it off, turning backups off or
removing the workspace removes it. Moving the app repairs it at the next launch. If another job already
runs `hibi-backup` for the folder, such as one from Nix, the switch says so and adds nothing.

## Nix

A flake at the repository's root:

- `packages`: `hibi` (the app, if it builds under Nix) and `hibi-backup`.
- `homeModules.default`: `programs.hibi` with `enable`, `package`, `settings`, and `workspaces.<path>` holding
  that workspace's settings. Options are generated from `nix/options.json`, so a wrong key or value fails the build
  with the setting's description. It writes `~/.config/hibi/config.json`, and `backups.whenClosed` adds the launchd job.
- **Copy as Nix** in Settings copies what differs from the defaults as a `programs.hibi` block (and
  **Copy as JSON** for a config file without Nix).

A workspace has no flake or devenv of its own: those set up a shell, which an app opened from the Dock never
sees, and a folder must not choose what runs. Pinning a compiler for one folder may come later, with the
person's approval for that folder.

## Tasks

1. The table, the split, precedence, reloading, locks and `backups.committer`.
2. Connecting to a remote, and backups while closed.
3. The flake, the Home Manager module and Copy as Nix, checked by building a real configuration.
4. A review by a fresh agent.
