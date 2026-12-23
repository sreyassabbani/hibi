# hibi, native

[join the support/developer discord](https://discord.gg/v9r4cABUP2) | [what works today](docs/features.md) | [the electron app](https://github.com/schmayterling/hibi)

hibi is a desktop editor for local notes and documents. this branch is hibi rebuilt from scratch as a mac app in rust. no electron, no browser, no web view around your notes. write in markdown, latex or typst, edit the source, or keep both views side by side.

<img alt="ticking a checkbox, adding a line to a list in markdown, then opening another note by name" src="docs/media/writing.webp" />

## a quick look

**source and result, side by side.** type latex on the left and it's typeset on the right as you go.

<img alt="typing an equation in the source while the formatted note beside it updates" src="docs/media/math.webp" />

**blocks.** `/` inserts one, and the grip beside it moves it.

<img alt="inserting a quote from the slash menu, then dragging it below a list" src="docs/media/blocks.webp" />

**two notes at once.** drag a tab onto the right half of the page.

<img alt="dragging a tab to the right to show two notes side by side" src="docs/media/split.webp" />

**colorschemes.** hibi, catppuccin, nord and vscode, for light and dark.

<img alt="switching to a light colorscheme, then to catppuccin mocha" src="docs/media/themes.webp" />

## why this branch exists

the electron app does a lot, and it pays for it. measured on an m4:

| | electron | native |
| --- | --- | --- |
| app size | 375 MB | 48 MB |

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

the installer puts Hibi Native in your user Applications folder. launch it from Spotlight, Finder, or the Dock, and rerun the installer after pulling changes. if you use Nix, run the installer from your Rust development shell.

start typing, open a file, or open a folder as a workspace. **back up your notes first**, this is early software.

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
