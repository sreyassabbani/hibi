# Hibi-Only Performance Optimization Plan (12 Items)

> **Scope:** All 12 Hibi-only items from the audit (zero Rune edits). The three Rune-dependent items were deferred during these waves. See [the Rune follow-up](#rune-follow-up) for their current status.
>
> **Execution:** Two disjoint waves of `claude-sonnet-5-6` (`effort: "medium"`) subagents via `delegate_task` (`isolation: "worktree"`). Every test and benchmark runs headlessly (`rune-headless`) — zero screen usage.

---

## Baseline Benchmarks (Before)

*Measured headlessly in release mode on macOS at Rune rev `26e8fcc087a8ddec3b5ef19ab4f7e85b092d8ef2` (zero screen usage).*

### `paragraph_edit_benchmark` (`HIBI_ROUNDS=31`)
| Size | letter | backspace | space | digit |
|---|---:|---:|---:|---:|
| 64 KiB | 2.82 ms | 2.77 ms | 2.74 ms | 2.73 ms |
| 1024 KiB | **48.76 ms** | **48.65 ms** | **48.66 ms** | **48.77 ms** |

### `document_benchmark`
| Workload | Open | Edit median | Text bytes (open) | Nodes bytes (open) | Mapped bytes (open) | RSS open | RSS closed |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1 × 64 KiB | 17.66 ms | 2.65 ms | 131,072 | 524,288 | 0 | 50,560 KiB | 55,824 KiB |
| 1 × 1024 KiB | 201.67 ms | **42.85 ms** | 2,097,152 | **8,388,608** | 0 | 129,104 KiB | 191,088 KiB |
| 100 × 64 KiB | 42.33 ms | 4.06 ms | 4,325,376 | 524,288 | 2,293,760 | 58,176 KiB | 68,736 KiB |

### `editing_cost_breakdown` (1 MiB note)
| Phase | Time | Notes |
|---|---:|---|
| `parse` | **16.83 ms** | Full `hibi-lezer-md` parse |
| `parse after typing` | **16.43 ms** | Full reparse after 1 char |
| `preview` | **5.55 ms** | `Preview::document` full build |
| `count` | **17.97 ms** | `status::Counter::count` (re-inits ICU4X + full scan) |
| `rebuild without an edit` | **28.71 ms** | Full frame rebuild with **no** edit (`plain text` is 690.67 µs — **41.6× slower!**) |
| ↳ `source view` | 10.48 ms | |
| ↳ `side by side` | **38.65 ms** | +9.94 ms over single pane |
| ↳ `no spell check` | 28.93 ms | Spell check is not the culprit |
| ↳ `plain text` | **690.67 µs** | Floor without Markdown decorations |

### Critical Discovery from Baseline
- `nodes` for a 1 MiB note is **8 MiB** (8× source size!) — compacting `Span` (32 B → 12–16 B) will cut AST memory & cache pressure significantly, alongside the O(N²) fixes.
- `rebuild without an edit` on 1 MiB is **28.71 ms** (even without any typing!) vs **690.67 µs** for plain text — **a 41.6× gap**!
- `count` on 1 MiB is **17.97 ms** — mostly ICU4X dictionary segmentation + re-initialization.

---

## Wave 1 — Independent Low-Contention Workstreams (4 Parallel Delegates)

### Worker A — `hibi-lezer-md` (#8, #9)
**Owned files:** `crates/hibi-lezer-md/**`
1. **Inline parser O(N²) fixes** (`src/grammar/inline.rs`):
   - `code()` (L281–300): cache unmatched backtick run lengths (`openers_bottom` / next-position index) so unmatched `` ` `` runs stay O(N).
   - `resolve()` (L472, L510): maintain per-`(mark, size % 3)` opener stacks/bottoms; avoid `Vec::insert` inside the loop (append/split list or link-index).
   - `link_end()` (L375, L393): track an active bracket stack and a monotonic `links_disabled_before` watermark instead of scanning all `parts`.
   - `token()` + `autolink()` (L78, L536–559): skip whole plain ASCII/word runs when no trigger byte matches; skip UTF-8 continuation bytes; check `http://`/`https://`/`www.` only at valid boundaries; avoid rescanning `parts` for link nesting (track `open_link_depth`).
   - `url_end()` (L892): compute `(` / `)` counts once and decrement as trailing `)` are stripped.
   - `open_syntax_end()` (L757–793) & `bracket_close()` (L829–859): compute lazily/incrementally with simple stacks; replace `runs: HashMap<u8, _>` (L59) with `[Option<(usize, Option<usize>)>; 3]`.
   - `html()` (L308–341): fast-fail `<` prefixes and bound unclosed `<!A` / `<![CDATA[` scans (`next_gt` / `next_cdata_end` memoized).
2. **Block & frontmatter fixes** (`src/grammar/block.rs`, `src/frontmatter.rs`):
   - `LeafParser::Reference` (L416–428): advance incrementally over the new line slice instead of cloning `leaf.content` on every line.
   - `frontmatter::hide()` (L71–84): parse `&source[end..]` with a byte offset instead of copying the entire document body.
3. **Compact `Span`** (`src/lib.rs:41`): **measure first**; consider keeping `&'static str` vs `Kind` + `u32` (files cap at 8 MiB). Defer API-breaking `Span` shape change to a follow-up step so Wave 1 stays isolated to `hibi-lezer-md`.
- **Edge cases & tests:** 50k unmatched `` ` ``, `*`, `**`, `_`, `[`, `]`, `<a `, `<!A`, `$`, `==a `; 100 KB single identifier / base64 word; 10k-line paragraph starting with `[`; frontmatter up to 256 KiB on an 8 MiB body; UTF-8 astral emoji & combining marks.
- **Verification:** `cargo test --release -p hibi-lezer-md` and `HIBI_FUZZ=200000 cargo test --release -p hibi-lezer-md --test oracle` (must stay node-for-node identical to JS oracle).
- **Expected gain:** 100×–10,000× on adversarial/dense paragraphs; 2×–5× on ordinary full-note parses; zero full-body copy when frontmatter is present.

### Worker B — `hibi-semantics` (#10)
**Owned files:** `crates/hibi-semantics/**`
1. **`word_count.rs` (L16–46):**
   - Cache `WordSegmenter`, `CodePointMapData<WordBreak>`, and `GraphemeClusterSegmenter` in `LazyLock` / `thread_local!` instead of constructing them on every call.
   - Add an ASCII fast path (`text.is_ascii()`) matching exact `WordBreak` rules (verified against ICU4X on all printable ASCII + `\r\n`).
2. **`fuzzy.rs` (L276–359):**
   - Cache `Collator` in `thread_local!` / `LazyLock`.
   - Hoist query folding, splitting, and UTF-16 encoding outside the target loop (`rank_targets`).
   - Reuse DP scratch buffers (`char_scores`, `prev_row`, `curr_row`, `back`) across targets.
   - Use `select_nth_unstable_by` when `results.len() > limit` before sorting only the top `limit`.
- **Edge cases & tests:** empty strings, CRLF, astral emoji/ZWJ sequences, combining marks (`e\u{301}`), Greek final sigma `ς`, CJK/Thai dictionary breaks, `limit == 0`, `limit > len`, queries > 64 chars, paths > 512 chars, tie-breaking parity with `fuzzy_vectors.json` and `vectors.json`.
- **Verification:** `cargo test --release -p hibi-semantics` (all parity & vector tests green) + micro-bench `count_text` (64 KiB / 1 MiB) and `rank_targets` (10k / 50k paths).
- **Expected gain:** 50×–500× on short/repeated `count_text` calls; 10×–100× on ASCII word counting; 10×–50× on `rank_targets` at 10k+ paths.

### Worker C — `hibi-workspace` & `hibi-typeset` (#14 part, #15 part)
**Owned files:** `crates/hibi-workspace/src/watch.rs`, `crates/hibi-workspace/src/scan.rs`, `crates/hibi-typeset/src/math.rs`
1. **`watch.rs:82`:** Remove `path.is_dir()` stat syscall per path component inside the mutex-held FSEvents callback (use `i + 1 < count` for ancestor folders; only check dot-folder/tmp rules without blocking the watcher thread on I/O).
2. **`scan.rs:96-129`:** Eliminate per-digit-run `String` allocations in `natural_cmp()` by comparing trimmed byte slices directly.
3. **`hibi-typeset/src/math.rs:80-83`:** Inspect whether RaTeX's `DisplayList` exposes primitives directly to render into `tiny_skia::Pixmap` (skipping SVG XML serialization + `usvg::Tree::from_str` re-parse). If RaTeX only exposes SVG, check whether `usvg::Options` / font DB reuse speeds it up without losing fidelity — never silently alter rendered glyphs.
- **Edge cases & tests:** dot-files vs dot-folders (`.git/HEAD`, `.hidden.md`, `.tmp` staging files), numeric filenames with leading zeros (`note 02` vs `note 2` vs `note 10`, huge 100-digit numbers), all math test cases in `hibi-typeset/src/math.rs` (matrix, aligned, `\ce`, `\newcommand`, astral/error cases).
- **Verification:** `cargo test --release -p hibi-workspace -p hibi-typeset`.
- **Expected gain:** Eliminates blocking stat syscalls under lock on watcher storms; 2×–5× faster `natural_cmp` sorting; 2×–5× faster math rasterization if SVG round-trip is bypassed.

### Worker D — `hibi-native` Editor, Status, Undo Tree & Incremental Core (#2, #3 hibi-only, #7 partial)
**Owned files:** `crates/hibi-native/src/status.rs`, `buffer.rs`, `session.rs` (dirty tracking only), `undo_tree.rs`, `helix/engine/insert.rs`, `daily.rs` (`amend()` only — note coordinate before Wave 2 Worker E touches `protected()`), `incremental.rs`
1. **`status.rs` (#2):**
   - Key `Counter` by `(note, model_id, content_revision)` instead of `self.text == text`; stop keeping a duplicate full `String` copy in `Counter` if updated via `edit.last_edit()` splice (keep line-bounded fallback only when `last_edit()` is unavailable or non-contiguous).
   - Cache selection word count in `Counter` keyed by `(note, model_id, content_revision, anchor, focus, extra_carets_hash)`.
2. **`Note::changed()` (#2):**
   - Track `(model_id, content_revision)` of the last clean/matching snapshot in `Note` (updated on `new`, `save`, `reload`, `park`). Fast-path `changed()` in **O(1)** when version matches; keep exact byte compare only as fallback (e.g., undo back to saved bytes on a different revision — cache the checked `(model_id, content_revision, result)` so subsequent frames are still O(1)!).
3. **`undo_tree.rs` (#3 — 5 of 6 sub-bugs):**
   - `observe()` (L317): short-circuit on `(model_id, content_revision) == self.version` when depth unchanged (no full-note compare).
   - `record_change()` (L499–520): compose `self.steps[i].change` and `change` directly in **O(|delta|)** instead of `self.text.to_string()` + revert + `Change::between`. Preserve exact "typed and taken back → emptied step removed" behavior!
   - `travel()` (L362–378): mutate one working buffer step-by-step along the line instead of cloning `text_of(at)` from scratch per candidate.
   - `rune_history()` (L684–693): avoid cloning full `text` on every redo step (build hunks/removed slice before mutating or apply backwards).
   - `trim_to()` (L729–778): maintain cached `total_bytes` instead of calling `self.bytes()` per loop iteration; avoid rebuilding `kept`/`leaf`/`path` on every removed step.
4. **Other full-note clones:**
   - `helix/engine/insert.rs:41`: avoid unconditional `self.edit.text.clone()` on every insert-mode entry (keep a `Snapshot` / edit-delta or lazy capture — check how `Entry.text` is used first).
   - `daily.rs:418`: build the single patched `String` once in `amend()` instead of cloning `note.edit.text` inside the loop per edit hunk.
5. **`incremental.rs` (#7 — safe, non-API-breaking wins):**
   - Keep `block_tree` when `same_shape`, and avoid clearing `headings` when the edited paragraph contains no heading (`Setext` already falls back to full parse; `ATX` isn't a paragraph).
   - Avoid calling `self.hits.take()` when the old and new local paragraph slices contain no links/wikilinks/tasks/daily mentions.
   - *Follow-up note:* Full O(log N) elimination of `nodes[after..]` shifting requires replacing `&[Span]` with a chunked/relative-offset representation — keep separate unless baseline shows shifting dominates after the above.
- **Edge cases & tests:** undo/redo back to saved bytes (must mark clean), multi-cursor selection count, Backspace across multi-byte UTF-8/emoji, typing-then-deleting whole step (`emptied`), `trim_to` with branches + redo-only chains, saving mid-typing (`open = false`), `random_edits_match_a_full_parse`, `composing_replacements_matches_applying_them`, `clean_files_release_layout_and_reopen_with_selection_and_undo`.
- **Expected gain:** Idle frame full-buffer compares drop from **O(N) × 2+/frame → O(1)** (1,000×–10,000× on 1–8 MiB notes); Backspace/mid-word edit in `undo_tree.rs` drops from **O(N) alloc+copy+diff → O(1)** (100×–10,000× on 1–8 MiB notes).

---

## Before Wave 2

1. **Fix checkbox styles first.** `preview/task.rs` pushes a font-family style into `out.spacing` for every
   task in the note, and `drop_paint_outside_window` doesn't filter `spacing`. Rune scans every span style for
   each paragraph, so the cost is paragraphs × tasks. A 256 KiB mixed note went from about 48 ms to 137 ms
   (p50 per edit) with 67bf7f9d. Keep line heights, wrapping and scroll position the same, including when
   scrolling fast and toggling tasks. `spacing` also carries heading letter spacing.
2. **Benchmark mixed notes end to end.** Run `typing_cpu_sample` with `HIBI_NOTE` set to each of
   `~/workflow/hibi-perf/corpus/long-notes/{m32,m64,m256,n64,n1024}.md`, at 286b044e and after each wave.
   Report p50 and p95, and name the notes that miss 8.3 ms per edit. The one-paragraph benchmarks can't see
   item 1. Figures from review at 286b044e: m64 6.6 ms (p95 about 24), m256 137, n64 2.48, n1024 about 43.
3. **Whole-note concealed ranges** need their own design, shown to Sreyas before any implementation.
   Dropping off-screen ranges took a typed letter from 47 to 12 ms in a trial, but it changes wrapping,
   jumps the scroll, can flash raw Markdown and hides off-screen text from accessibility. Don't patch Rune
   (see anomalyco/rune#11697).
4. **One build folder per worktree.** Run `sh ~/workflow/hibi-perf/targets/setup.sh NAME` from the worktree
   root and leave `CARGO_TARGET_DIR` unset. Remove the folders afterwards. Rerun the 1A and 1D tests and
   timings from separate folders, and take final timings on an idle Mac.

The final report keeps function speedups apart from what a person notices: typing, opening, scrolling
and searching.

## Wave 2 — Preview, Find, Workspace Indexes & Persistence (4 Parallel Delegates)

### Worker E — Preview & Render Loops (#5 + #4 Hibi-side mitigation)
**Owned files:** `crates/hibi-native/src/preview/**`, `crates/hibi-native/src/daily.rs` (`protected()` only)
- Skip building `cx.out.hits` (and URL/wiki `String` clones) inside `Preview::within`; give `hits()` its own lean AST walk.
- `preview/blocks.rs`: single-pass ordered-list item numbering (fix O(L²) `list_mark`); `first_block`/`last_block` helpers without `Vec` alloc in `collapsed()` (fix O(L²) allocs); stack-based `QuoteMark` walk in `blockquote()` (fix O(depth × subtree)); cache fixed marker widths (`"• "`, `"◦ "`, `"▪ "`, `">"`, `" "`) instead of calling `rune::text::measure()` every frame; compute `line_number()` only for lines actually needed.
- `preview/mod.rs`: build `LineLayout` sparsely or only for visible/needed ranges; guard `preview/daily.rs:13` (`contains("%% LIST ")`) cheaply (e.g., cache per `(model_id, content_revision)` on `Note`).
- `daily.rs:137-146`: replace linear `nodes.iter().any(...)` inside `protected()` with a sorted interval check / two-pointer sweep (**O(M + N)** instead of **O(M × N)**).
- `preview/tables.rs` & `preview/images.rs`: when `!window.holds(at)` and `view.height(drawn)` is cached, skip constructing the full `El` widget tree (use a cheap content-range/revision hash for `drawn`, falling back to full build only when height is missing or resized).
- `preview/code.rs:74`: cache syntect highlight spans per `(lang, range_hash/content)` (bounded LRU) so scrolling/blinking/typing outside a code block never re-highlights it.
- `preview/typeset.rs`:
  - `inline_math()` / `set_line()` (L857–972): restrict to blocks touching `window` and binary-search/partition-point into sorted `concealed`, `replacements`, `styles`, `strikes`, `indents` (**O(log N + k)** instead of **O(B × N)**).
  - `pages()` (L984): key/check `Typesetter` by `(model_id, content_revision)` before cloning `edit.text`!
  - `get()` (L488–492): index last-known ready drawing by source hash instead of scanning all `entries`.
- **Hibi-only `#4` mitigation:** test relaxing off-screen spacer limits (`ITEMS`, `HEIGHT` in `preview/mod.rs:469–470`) for runs far outside the viewport while keeping scroll-shift accuracy intact.
- **Edge cases & tests:** 5,000-item ordered list, 50-level nested blockquote, 2,000-paragraph math note, 50 tables in a 1 MiB note, 500 KB code block overlapping viewport, note with 500 `@YYYY.MM.DD` mentions, daily-log note with empty & non-empty `%% LIST` blocks, viewport tests comparing windowed vs full layout (`window_tests.rs`).
- **Expected gain:** 10×–1,000× on list-heavy, quote-heavy, math-heavy, table-heavy, and daily-notes-enabled documents.

### Worker F — Editor Find (#6)
**Owned files:** `crates/hibi-native/src/editor_find.rs`
- Replace `Preview::new(...)` (L86–92) with a lean hidden/replacement range collector (no styles, fills, gaps, hits, or widgets).
- Replace whole-file `is_ascii()` check (L151) with per-line / chunked ASCII fast path so one curly quote in an 8 MiB file doesn't trigger a 128 MiB+ `grapheme_indices` + `nfkd` allocation.
- Slice `highlights()` (L358–381) to the visible viewport range (plus active match) instead of emitting tens of thousands of `TextHighlight`s every frame.
- **Edge cases & tests:** single non-ASCII char at byte 8,000,000, combining accents, ligatures (`ﬁ`), Greek `ς`/`σ`, match spanning concealed syntax (`**fo**o`), empty query, replace one / replace all, active match jump off-screen (`scroll_center_highlight_unless_visible_in_instant` still needs active match keyed!).
- **Expected gain:** 100×–1,000× memory & latency reduction when searching 1–8 MiB notes with any Unicode char.

### Worker G — Workspace Search, Backlinks, Links, Palette & Tabs (#11, #12, #13)
**Owned files:** `sidebar/search.rs`, `sidebar/backlinks.rs`, `links.rs`, `linked.rs`, `palette.rs`, `tabs.rs`, `workspace.rs` (`apply_changes` + cached `Paths`)
- **`links.rs` & `workspace.rs`:** Store a cached `Paths` with pre-folded NFC+lowercase keys on `Workspace` (rebuilt only on rescan); stop calling `nfc().to_lowercase()` per candidate per lookup.
- **`sidebar/backlinks.rs`:** Move disk reads + Markdown parsing off the UI thread (reuse background worker pattern from `search.rs` with cancellation); cache parsed `Vec<Reference>` keyed by `(mtime, len)` so restarts/rescans don't re-parse unchanged files; update `Paths` / `incoming` / `outgoing` incrementally on add/remove/rename instead of clearing all maps; replace `O(|files| × |changes|)` in `invalidate_disk` with `strip_prefix(root)` + set/prefix lookup.
- **`sidebar/search.rs`:** Maintain an incremental in-memory tag inventory (cache parsed tags per `(path, mtime, len)`) so filtering tags in the UI is an instant local filter instead of re-parsing every `.md` + starting QuickJS on every keystroke; add ASCII fast-path byte search in `find_lines()` (zero per-line `String` alloc on ASCII); reuse a single worker thread / job cancel instead of spawning unbounded threads; keep symlink/root-escape protection (validate root + `O_NOFOLLOW` or component check, or verify `canonicalize` cost vs `lstat`).
- **`palette.rs`:** Build `HashMap<PathBuf, Tab>` (or `&Path`) once in `quick_open_items()` (**O(F + T)** instead of **O(F × T)** with 500k allocs); use `HashSet`/binary lookup in `find_days()` instead of linear scan of all entries.
- **`tabs.rs` & `linked.rs`:** Precompute `HashMap<Tab, usize>` rank map once in `trim_tabs()` (**O(T log T)** instead of **O(T³)**); pre-index basenames in `linked::wikilink()` (**O(T + F)** instead of **O(T × F)**).
- **`workspace.rs:621-629`:** Match `changes.paths` against open notes via prefix/set lookup instead of `O(|notes| × |changes|)`.
- **Edge cases & tests:** symlink escape attempts (must still be rejected in search/backlinks), NFC vs NFD filenames (`Café.md` vs `Cafe\u{301}`), ambiguous wikilinks, dirty unsaved buffers overriding disk in search & backlinks, rapid typing cancellation, 10k-file workspace, 500 open tabs with tab limit, daily notes enabled/disabled.
- **Expected gain:** 100×–10,000× on tag filtering, backlinks rescans, Quick Open, and tab trimming at 5k–50k files.

### Worker H — Persistence, Export & Blocks (#14 hibi-native, #15 hibi-native)
**Owned files:** `history.rs`, `undo_history.rs`, `snapshot.rs`, `export/site.rs`, `blocks.rs`
- **`undo_history.rs`:** Keep a cached `(total_bytes, Vec<(mtime, size, dir)>)` index so `evict()` doesn't walk and stat every folder on every save; avoid cloning `Tree` unnecessarily when `keep_undo` is off (already early-returned).
- **`history.rs` + `workspace.rs`:** Move `write_note()`'s `history.before()` / `history.after()` version archiving off the UI thread via `disk::Writer` (keep `write_atomic_if_unchanged` race safety intact!).
- **`snapshot.rs`:** Store a monotonic snapshot `id: u64` (or content hash on creation) so `Note::park()` doesn't dereference a paged `Mmap` just to check `*self.original == *self.tree.text`.
- **`export/site.rs:307-339`:** Pre-index `pages` by exact path and first-page-per-folder in a `HashMap` (**O(P × depth)** instead of **O(P² × depth)**). Keep export order identical!
- **`blocks.rs:420-424`:** Walk down `BlockTree.children` in **O(depth)** instead of scanning `0..partition_point` linearly.
- **Edge cases & tests:** disk-full / read-only / concurrent external modification rollback safety, paged mmap > 4 MiB soft budget across 100 tabs, `export/site` folder overview ordering (`README.md` vs `index.md` vs first page), block drag at boundaries and nested quotes/lists.
- **Expected gain:** Removes UI-thread stalls during autosave/tab switching; 10×–100× faster `export/site` tree construction on large vaults; O(depth) block hit-testing.

---

## Integration & Verification Checklist

1. Merge Wave 1 branches sequentially, run `cargo test --release --workspace` + `HIBI_FUZZ=200000 cargo test --release -p hibi-lezer-md --test oracle`.
2. Merge Wave 2 branches sequentially, run `cargo test --release --workspace` + `cargo fmt --all`.
3. Re-run the exact same headless benchmark suite and record **before vs after** numbers (and verify no visual regressions with `--snap` scenes for preview, beside, tables, math, find, search, backlinks, palette, and tabs).
4. List anything a headless run can't verify (real Metal presentation / 120 Hz pacing, native dialogs, real FSEvents timing, cursor shape/motion).

## Open Decisions / Trade-offs
- **Compact `Span` (32 B → 12–16 B):** Touches `Span` callers across `hibi-native`. Recommend landing Worker A's O(N²) fixes first, then measuring whether compacting `Span` pays off enough for a dedicated follow-up commit.
- **`incremental.rs` full O(log N) shift:** Replacing `&[Span]` with a chunked/relative-offset representation is a larger structural refactor; recommend landing the cheap invalidation fixes in Worker D first and re-profiling `paragraph_edit_benchmark`.

## Results (both waves, at 33fbb0d8)

Typing time per edit, median of three alternating runs of `typing_cpu_sample`, against 286b044e:

| Note | p50 before → after | p95 before → after | 8.3 ms |
|---|---|---|---|
| m32 | 3.66 → 2.98 ms | 3.80 → 3.06 ms | met |
| m64 | 6.27 → 4.76 ms | 6.65 → 4.93 ms | met |
| m256 | 133.8 → 50.3 ms | 137.0 → 51.5 ms | missed |
| n64 | 2.40 → 2.35 ms | 2.44 → 2.43 ms | met |
| n1024 | 41.8 → 41.1 ms | 43.2 → 42.4 ms | missed |

Not done: formatting only what shows (design first), a text search index, background version history,
compact `Span`, `incremental.rs`'s tail shift, `helix/engine/insert.rs`'s clone, the RaTeX SVG round trip,
and the three Rune items (anomalyco/rune#11910, #11911, #11912).


## Rune follow-up

Rune `ed58a17d` lets Hibi batch line widgets, set the default transition once
per view, and track undo groups directly. Rune also skips sorting concealed
ranges that are already in order. Explicit focus now works for fields mounted
together. When another field appears during a view change, Hibi still has to
suppress its focus request. The inactive field now takes a display snapshot
without cloning the undo history.

These headless release measurements compare the previous local test binary
with the integrated build. Each value is the median of three runs of
`typing_cpu_sample`, alternating the order of the two binaries. Each run
inserts and removes one letter 31 times in the middle of the same note.
Times include input and CPU frame work and exclude GPU presentation.

| Note and view | Previous p50 | New p50 | Previous p95 | New p95 |
| --- | ---: | ---: | ---: | ---: |
| m64, formatted | 4.59 ms | 3.44 ms | 6.96 ms | 5.88 ms |
| m256, formatted | 15.07 ms | 10.55 ms | 24.71 ms | 21.20 ms |
| n1024, formatted | 40.77 ms | 19.83 ms | 43.13 ms | 22.09 ms |
| m256, side by side | 82.55 ms | 80.68 ms | 89.91 ms | 86.87 ms |

Only m64 reached the 8.3 ms target. The next profiling target is the source
pane in side-by-side view on m256.
