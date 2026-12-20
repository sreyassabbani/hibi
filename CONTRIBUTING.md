# contributing to hibi

contributions are greatly appreciated! hibi is a free, open-source writing app built around speed, customization, and keeping control of your files. think vscode for writing: one place to write, edit, preview, and organize things around your workflow.

## before you start

**hibi is beta software.** bugs, crashes, rough performance, and incomplete addons are expected. please report them so we can track and fix them. if you need something stable, now probably isn't the right time.

this branch is the native mac app, written in rust. changes to the electron app and its addons belong [upstream](https://github.com/schmayterling/hibi).

hibi is a passion project and a hobby. feature requests and prs are welcome, but there is no promised implementation or review schedule. please respect the maintainer's time and don't demand immediate work. sponsoring the project helps support development, and contributing a pr is welcome too.

## ways to help

you can fix bugs, improve performance, write or correct documentation, improve accessibility, or help reproduce issues. you don't need to contribute code to be useful.

### bugs and feature requests

report security vulnerabilities privately using the [security policy](SECURITY.md), rather than opening a public issue.

search the [issues](https://github.com/schmayterling/hibi/issues) before opening a new one. for a bug, include:

- your macos version and the hibi commit.
- steps to reproduce it, what you expected, and what happened.
- screenshots, logs, or a small sample file if they help explain the problem. remove private information before sharing.

for slow behavior, describe the operation and the size of the file or workspace involved.

for a feature request, explain the problem you want to solve and how the feature would fit your writing workflow. an issue starts a discussion; it doesn't reserve a place on the roadmap. for a large change or a new core feature, opening an issue first can save work if the approach needs discussion. small fixes can go straight to a pr.

## working on the app

you need a mac and [rust](https://rustup.rs). fork the repository, make a branch, and run:

```sh
cargo run --release -p hibi-native
```

[AGENTS.md](AGENTS.md) has the build and test details and the design rules, for people as much as for agents. [architecture](docs/architecture.md) explains the crates.

keep each pr focused on one problem. follow nearby code, and look for an existing rune component before drawing your own. preserve unsaved edits and external-file change checks. nothing in a workspace may run by itself.

update [what hibi does](docs/features.md) when behavior changes. keep personal notes and secrets out of commits.

## testing and performance

test the behavior you changed. before submitting, run:

```sh
cargo fmt --all --check
cargo test --release --workspace
```

never point a test at your working notes. set `HIBI_NATIVE_DATA_DIR` to a temporary folder to keep a build away from your own settings.

for typing or startup changes, include before and after numbers with your machine and the size of the note. [architecture](docs/architecture.md#measuring-typing) says how to measure.

for interface changes, try the flow in the app and include a screenshot or a short recording. say which checks you ran and what you couldn't verify.

## ai contributions

ai-assisted contributions are allowed. you still need to understand what you're submitting, review the code, and test it yourself. be ready to explain why the change works and respond to review feedback. the same performance and code-quality expectations apply to every pr.

## opening a pr

describe the problem, what changed, and why. link any related issue, include your test results and relevant performance measurements, and call out known limitations or breaking changes. keep unrelated refactors and formatting changes out of the diff so the change is easier to review.

reviews happen when time allows. a pr may need changes, wait for other work, or be declined if it doesn't fit the project. please be patient; the maintainer has a life outside hibi too.

## getting help

join the [discord](https://discord.gg/v9r4cABUP2) for community help. ask in `#support` and ping `@i like helping people`, rather than posting support requests in general. for moderation issues, ping `@imagine being a mod`.

please still file bugs in [github issues](https://github.com/schmayterling/hibi/issues) so they can be tracked beyond a chat conversation.
