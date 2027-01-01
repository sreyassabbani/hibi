# hibi, native

[join the support/developer discord](https://discord.gg/v9r4cABUP2) | [what works today](docs/features.md) | [the electron app](https://github.com/schmayterling/hibi)

hibi is a desktop editor for local notes and documents. this branch is hibi rebuilt from scratch as a mac app in rust. no electron, no browser, no web view around your notes. write in markdown, latex or typst, edit the source, or keep both views side by side.

<img alt="writing a note from an empty page: bold text, a typeset equation, and a checklist that gets ticked and reordered" src="docs/media/story.webp" />

**source and result, side by side.** type latex on the left and it's typeset on the right as you go. [see it typed](docs/media/math.webp).

<img alt="a note's source on the left and its typeset equation on the right" src="docs/media/math-still.webp" />

**your colors.** hibi, catppuccin, nord and vscode, for light and dark.

<img alt="one window cut into four colorschemes: catppuccin latte, nord, catppuccin frappé and hibi dark" src="docs/media/themes-still.webp" />

**and the rest**, a click away:

- [open any note by name](docs/media/writing.webp) with ⌘P
- [insert blocks with `/`](docs/media/blocks.webp) and drag them into place
- [drag a tab to the right](docs/media/split.webp) for two notes at once, then drag the divider to resize them

## why this branch exists

the electron app does a lot, and it pays for it. measured on an m4:

| | electron `v0.4.1` | native `5c10429d` |
| --- | --- | --- |
| app size | 375 MB | 55 MB |
| launch to reading a note | 0.83 s | 0.33 s |

<img alt="what each app shows after launch. at 0.34 seconds native shows the note and electron shows nothing. at 0.56 electron shows an empty window. at 0.84 both show the note." src="docs/media/launch-still.webp" />

<sub>median of 12 warm launches each, timed from the pixels on screen by [launch.py](tools/demo/launch.py), native at `673a079f`. native's size is the `dist` build and its icon.</sub>

the goal is an editor that opens before you notice, keeps up with your typing in long notes, and still feels like hibi: the same themes, the same keyboard, the same files on disk.

some things were left behind on purpose: addons, obsidian plugins and mermaid. [what hibi does](docs/features.md) has the full picture.

## get started

you need a mac and [rust](https://rustup.rs). there are no downloads for this branch yet, so build it:

```sh
git clone -b native-port https://github.com/sreyassabbani/hibi
cd hibi
./tools/install-native
open -a "Hibi Native"
```

the first build takes a few minutes because it compiles [rune](https://github.com/anomalyco/rune), the ui framework. after that it takes seconds.

the installer puts Hibi Native in your user Applications folder, with `hibi-backup` inside it for [backups while hibi is closed](docs/features.md#backups). launch it from Spotlight, Finder, or the Dock, and rerun the installer after pulling changes. if hibi is open, press **Restart to update** in it.

without rustup, the installer looks for cargo in the project's devenv or the flake's development shell. for a shell of your own, set `HIBI_DEV_SHELL` to the command that runs something in it, such as `devenv --from path:/some/env shell --`.

start typing, open a file, or open a folder as a workspace. **back up your notes first**, this is early software.

### with nix

the flake has the app and a home manager module, with every setting as a typed option:

```nix
inputs.hibi.url = "github:sreyassabbani/hibi/native-port";
```

```nix
imports = [ inputs.hibi.homeModules.default ];
programs.hibi = {
  enable = true;
  settings.colorscheme.dark = "catppuccin-frappe";
  workspaces."~/notes" = { backups = true; backupsWhenClosed = true; };
};
```

[hibi with nix](docs/nix.md) has the rest.

hibi uses these when they're installed, and finds them by itself:

- [typst](https://typst.app) for `.typ` documents and `typst` blocks
- [tectonic](https://tectonic-typesetting.github.io) for `.tex` documents
- [pandoc](https://pandoc.org) for org, asciidoc and friends
- [just](https://just.systems) to run a workspace's recipes

latex math in your notes needs nothing.

## your files

notes are plain files in plain folders, and hibi opens obsidian vaults as they are. compatibility is best effort, so keep that backup.

settings for a workspace live in `.hibi/workspace.json` inside it, so they travel with the folder. hibi only makes that file once you change something. everything about your mac, like which typst to run, stays on your mac.

## working on it

read [AGENTS.md](AGENTS.md) for how to build and test, and [architecture](docs/architecture.md) for how it fits together. [CONTRIBUTING.md](CONTRIBUTING.md) covers the rest, including the ai policy.

## license

hibi uses the [GNU General Public License v3.0](LICENSE.md). credits and license texts are in **Settings → Credits**.
