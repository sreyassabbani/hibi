# Measuring native Hibi

Run these from a Rust devenv shell, in release mode. Hibi's shared environment
binding may still point to JavaScript. In that case use
`devenv --from path:~/config/envs/rust shell` with the home directory expanded.

## Editor

```nu
with-env { HIBI_COUNT: "100", HIBI_KB: "64" } {
    cargo test --release -p hibi-native document_benchmark -- --ignored --nocapture
}
```

Each invocation uses a new process and temporary notes. Try one note at 1, 64
and 1024 KiB, then 100 notes at 64 KiB and 1000 at 16 KiB. The editor routes
text files larger than 8 MiB to an external app. Stay within that limit.

The probe opens a multi-selection through Rune's file dialog callback and
renders one frame. It times ten IME commits with one frame each, reports the upper median, undoes, then
closes tabs one at a time. This exercises each newly exposed note. The elapsed
times include the headless runtime and exclude Metal presentation. Alternate
builds and repeat to reduce the effect of other applications.

- `text` counts heap capacity in editable text, the saved snapshot and the undo
  cursor, counting shared storage once. It excludes mapped bytes and undo steps.
- `mapped` counts saved bytes in temporary mappings. Some can still be resident.
- `nodes` counts capacity in flat Markdown spans. It excludes the child index,
  shaped text, widgets and other derived data.
- `rss_KiB` samples the whole test process with `ps`. Allocators can retain freed
  pages. Compare the three phases separately and keep the process metric distinct
  from retained objects.

## Edits in a paragraph

```nu
with-env { HIBI_KB: "1024" } {
    cargo test --release -p hibi-native paragraph_edit_benchmark -- --ignored --nocapture
}
```

This types and deletes in the middle of a note of short paragraphs and prints the
median time of each kind of edit with one frame. `HIBI_ROUNDS` sets the sample
count.

## Window

```nu
cargo build --release -p hibi-native
let target = (cargo metadata --format-version 1 --no-deps | from json | get target_directory)
python3 tools/memory.py ($target | path join release hibi-native)
```

This opens and closes two real windows in sequence. Keep both visible on the
same display. The first uses a blank Rune root and the second opens a generated
note in Zen mode with isolated settings. Each window starts at 1050 × 720 points.
The script reports three macOS physical footprint samples, peak footprint and
Metal drawable sizes. Check pixel dimensions before comparing windows. An
occluded or inactive window can give back graphics resources. These samples do
not measure GPU frame time.
