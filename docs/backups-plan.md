# Backups

How the backup engine, the Backups view and `hibi-backup` work. [What Hibi does](features.md#backups)
says how to use them. A sidebar view shows what the next Git backup of a workspace will hold and
when it runs, with a button to run it now. Off by default, per workspace, like daily notes. Not a
source control client: no staging, branches, graph or commit list (Version History has those).

## One engine, many alarm clocks

The engine in `hibi-workspace` (`src/backup.rs`) is the only thing that backs up. What varies is who
wakes it:

- **Hibi**, while it is open. Once a minute it asks each workspace with backups on whether one is due.
- **`hibi-backup`**, from a launchd or cron job, or typed in a terminal. It is the same engine in a
  program without any UI.

Hibi knows nothing about other tools. The wakers agree through two things in the repository's own Git
folder, which is never committed, cloned or synced.

**Status file**, `<git dir>/hibi-backup.json`, written atomically by whoever ran last:

    { "version": 1, "by": "hibi" | "hibi-backup", "interval": 1800,
      "started": <unix s>, "finished": <unix s>, "next": <unix s>,
      "result": "ok" | "nothing" | "not-pushed" | "conflict" | "failed", "message": "<short>",
      "reason": "<word, optional>" }

`by` is information only. `reason` says why in a word the view can put its own way, so nothing reads
`message`: for `not-pushed`, `offline`, `sign-in`, `missing`, `rejected`, `timed-out`,
`local-changes`, `cancelled` or `other`; for `failed`, `held` when a mass deletion waits for a person,
and other words for the rest. Readers trust none of the file: it is capped at 64 KiB, numbers are
bounded and `message` is only shown.

**The schedule is data, not a timer.** A backup is due when `now >= next`. A waker may wake as often
as it likes and does nothing until then. A run writes `next = finished + interval`, so backing up by
hand starts the period again, and the first wake after sleep is overdue and runs.

**The interval is in the file.** Changing "How often" in Hibi writes it there at once, and moves `next`
earlier if the new period ends sooner. A waker with no setting of its own uses the file's, or 30
minutes.

**Lock**, `<git dir>/hibi-backup.lock`, a directory made with `mkdir` holding a file `owner`,
`{"pid": <pid>, "started": <unix s>}`, taken for a whole run. A lock whose process is gone, or older
than 10 minutes, is broken; one with no readable `owner`, after 30 s. To break one,
`mkdir <lock>/breaking` (only the winner goes on), check again that it is the same stale lock, rename
it aside and delete it there. Releasing renames it aside too, and only if `owner` is still one's own.
Git's own `index.lock` still guards against other programs.

Everything else is asked of Git, so it can't go stale: what changed (`git status`), the last backup
(the newest commit by the backup's committer, or whose body starts `Affected files:`), and what isn't pushed
(`@{upstream}..HEAD`).

## `hibi-backup`

    hibi-backup [--due] [-m <text>] [--pull] [--allow-deletions] [--notify] [--committer <who>] [FOLDER]
    hibi-backup --closed [--notify] [--log <file>]

`--help` lists the options and exit codes. A run by a person says what it did; a `--due` run that
finds nothing due says nothing and starts no `git`, and one that runs writes one block headed by the
time and folder, for a log. Ctrl-C, SIGTERM and SIGHUP do what quitting Hibi does: a commit finishes,
the network part is dropped and the lock is released.

It can't see what is typed in an open Hibi, so it backs up what is on disk. It works with only `HOME`
and `PATH`: SSH goes through `/usr/bin/ssh`, which reads keys from the Keychain, unless
`GIT_SSH_COMMAND` or `core.sshCommand` says otherwise, and commits are signed as the Git
configuration says.

It reads `config.json` and this Mac's preferences for the folder's interval, committer and switch.
A stated interval also replaces the one in the status file. `--due` leaves a folder whose backups were
turned off alone.

`--pull` fetches and merges with the safe merge below, also when there is nothing to push.
`--notify` shows a macOS notification when a problem differs from the one the status file already
held, so a repeating problem notifies once.

`--closed` is what the app's own launchd job runs, and the Nix module's: `--due` over every workspace
whose settings have backups on and `backupsWhenClosed`, and whose folder exists. With `--pull`, for
a login job, each runs now whether or not it is due, and such a job doesn't count as backing a
folder up. `--log` appends to a file, which is
moved to `<file>.1` once it passes 512 KiB. [The settings plan](settings-plan.md#backups-while-hibi-is-closed)
says who adds the job, and [how a remote is connected](settings-plan.md#connecting-to-a-remote).

## Finished daily lists

A workspace with daily notes and the daily log on (`.hibi/workspace.json`) has each finished day's
change lists written from Git history, by Hibi at launch and midnight and by `hibi-backup` before it
backs up (`daily/past.rs`, shared):

- The latest earlier day with lists gains what it lacks, and every day after it up to yesterday gets
  its lists if anything changed, back to 60 days at most. A workspace with no lists starts with
  yesterday. Today's note and everything outside the blocks are left alone.
- A day's changes are what the commits made that day did, so work merged from another computer
  counts on the day it was done. The repository's first commit doesn't count. A note renamed since
  is listed under the name it has now.
- A note is replaced only if it still is what was read, and never through a symlink.
- `hibi-backup` does this once a day, and again after a pull brought something in, so that an entry
  a person takes out of a list stays out until then. The day is noted in
  `<git dir>/hibi-backup.lists`.

## A run

1. In Hibi, save open notes of that workspace. If one can't be saved or conflicts with disk, stop and say so.
   With autosave off, only "Back up now" saves: a scheduled run holds what is on disk, and what
   wasn't saved stays unsaved and listed as changed. (The engine can't be run without saying which
   happened, `OpenNotes`.)
2. Take the lock. Pull first if asked, and write finished days' lists (`hibi-backup`). Stop, with a message, if a merge, rebase, cherry-pick, revert or bisect is under way,
   HEAD is detached, files are marked conflicted, or an `index.lock` persists.
3. Stage into a **private copy of the index** and commit from it, then bring the real index up to the
   commit. A failed hook or signature leaves the real index byte for byte as it was. Subject: the typed
   message, else `vault backup: YYYY-MM-DD HH:MM:SS`. Body: `Affected files:` and the paths, as today.
4. The committer and author are the repository's **local** `user.name` and `user.email`. If the repository
   has none of its own, Settings asks for them when backups are turned on (suggesting `Hibi Backup` and
   `hibi-backup@local.invalid`) and writes them locally. `GIT_AUTHOR_*`, `GIT_COMMITTER_*` and the
   global identity are never used. The `backups.committer` setting, when there is one, replaces that
   name and email for the backup's commits only; signing keeps the key of the repository's own name.
5. Push this branch to its upstream, if it has one. If the push is rejected because the remote has new
   commits, fetch and merge, then push once more. The merge is **not** `git merge`, which can leave
   conflict markers, or a merge under way when a hook or signer fails or the run is killed. It is computed
   by `git merge-tree` (Git 2.38 or later), committed by `git commit-tree`, and applied with
   `git merge --ff-only --no-overwrite-ignore`, which refuses before writing if it would overwrite
   anything. A conflict therefore changes nothing, and the result is `conflict`. `pre-merge-commit`,
   `commit-msg` and `post-merge` hooks run, as does signing.
6. Write the status and release the lock, whatever happened.

The fast-forward is the only thing that writes working files, and Git deletes a file before writing it
anew. So it is noted in `<git dir>/hibi-backup.merge` first: after a crash, the next run puts back what
Git had removed or half written, and brings the index up if the branch had already moved.

Signing, hooks and SSH work as they do in a terminal. Nothing may prompt: `GIT_TERMINAL_PROMPT=0`, no
askpass, SSH in batch mode, and time limits (60 s for each network step, 120 s for committing with its
hooks and signature). Never force-push, reset, stash, clean or discard.

## The panel

    backups                       in 12 min
    [ back up now                       | ⌄ ]
    3 changed since 8:44 PM
      2026/12/30                       +4
      Supplements                  +12 −3
      Kite                            new
    ✓ pushed 8:44 PM

- A left sidebar view beside Workspace, with its own Lucide icon. It is there only when the workspace
  has backups on. The minimum and default width grow so every title bar button fits beside the traffic
  lights. (Built as: the minimum grows only while the open workspace has backups on.)
- **Split button.** The wide part backs up now. The chevron at its right, part of the same control,
  opens a small popover with one field, `Message (optional)`; Return backs up with it and Escape closes
  it. The text is kept if the run fails and cleared when it commits. A backup with a message shows as
  a named row in Version History, which needs no work: it is what `is_automatic` already means.
- **The list** is what the next backup will hold: changed, new, renamed and deleted files by display name,
  folder as muted path when names repeat, with line counts. A file that won't be backed up says
  `left out` where the counts go, and its tooltip says why. No staging. Clicking a note opens its
  Version History at Now, which is this diff. A file that isn't a note opens as it does in the tree;
  a deleted one opens nothing and says so in its tooltip. Unsaved edits count as changes.
- **States**, one line each, in place, never a dialog (the one exception: "Back up now" asks first about a
  mass deletion): backing up; nothing to back up; next time;
  `2 backups not pushed` with why (offline, sign-in, rejected); a conflict, or a merge under way, with
  what to do; Git isn't installed; not a repository, with a button to make one; no upstream (`Saved on
  this Mac only`). Healthy states are muted, trouble is in the status color.
- Refreshes on save, on watcher events for the workspace and its Git folder, and when a run ends.
  Everything runs off the UI thread. The countdown updates once a minute, and in the last minute says
  `soon`. No polling when the panel is closed, apart from the once-a-minute due check.
- A failure while the panel is closed puts a small dot on its icon. No notifications.

## Settings and shortcut

- A workspace's settings page has a `Backups` switch after Daily log. On, it shows how often (15, 30,
  60 min; default 30), and the name and email to commit as if the repository has none. The switch is
  kept in Hibi's preferences on this Mac, not in the workspace, so a cloned folder never starts
  pushing.
- Turning backups on puts the first scheduled run a whole interval away, so nothing is pushed before
  the settings have been looked at.
- **⌘G**: with the left sidebar open and backups on for this workspace, it shows the Backups view.
  Otherwise it opens Version History for the note, as before. Pressed while the Backups view is
  already showing, it goes back to the view that was there before, like the other view shortcuts do. The
  command palette lists both by name, so each is always reachable.

## Edge cases

- **Mass deletions are held.** A run that would delete more than 20 tracked files, and more than a
  quarter of the workspace's tracked files, commits and pushes nothing: the result is `failed` with
  reason `held`, and the message gives the count. A moved or renamed file is not deleted. The panel
  says `142 notes are gone. Back up anyway?`, with a button that goes ahead once, and "Back up now"
  asks first. Agreeing covers the count that was shown and no more. `hibi-backup` holds the same way
  until run with `--allow-deletions`.
- Files over GitHub's 100 MB limit block every later push: leave such a file out of the run, list it as
  `left out`, too large, and go on.
- New files that look like secrets (`.env`, private keys) are left out and listed with the reason, until
  they are ignored or backed up on purpose from their menu.
- The workspace is a subfolder of a repository: back up only that folder (`git add -A -- <folder>`), and
  never commit what was staged outside it, which stays staged.
- Something else staged part of a file inside the folder: it is taken with the rest, as now.
- Nested repositories and submodules: not entered, and a submodule's pointer is not moved. They are
  listed as skipped.
- A rename that only changes case is backed up, although Git on this disk doesn't notice it. Two names
  in the repository that differ only in case (made on another system) are left alone and listed.
- A file over the limit that was committed before keeps its old copy in the backup, and is listed. A
  secret that was committed before keeps being backed up, also when renamed.
- Worktrees and `.git` files: always ask Git for the git dir.
- Two Hibi windows, or Hibi and `hibi-backup`, at once: the lock decides; the loser waits for the status
  to change instead of failing.
- A clock that jumps back: `next` more than two intervals ahead is treated as due.
- Quitting during a run: let the commit finish, then drop the push; the next run pushes.
- A pull that changes an open note: the normal outside-change handling, never overwriting unsaved text.
- An empty repository, a branch without upstream, a read-only remote, a renamed branch.
- Names with quotes, newlines, emoji or a leading dash: `-z` output and `--` everywhere.
