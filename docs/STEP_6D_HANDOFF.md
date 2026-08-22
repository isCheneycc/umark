# Step 6D Handoff: Viewport, Search, and Tree-sitter Markdown Highlighting

## Status

Step 6D is complete. The release-sensitive quality gate passed on 2026-08-21
before the independent Step 6D commit was created.

- Baseline SHA: `94962c1b333dd65d2585dccbd04ef01e4b5874a1`.
- Baseline subject:
  `feat(source-editor): add grapheme-safe editing and selection`.
- Completion subject:
  `feat(source-editor): add viewport search and markdown highlighting`.
- After the commit exists, resolve its completion SHA with:

  ```bash
  git log -1 --format=%H -- docs/STEP_6D_HANDOFF.md
  ```

## What was built

- **Viewport formalization** (`viewport.rs` + element integration):
  `SourceEditorViewport`, `VerticalScrollState`, `HorizontalScrollState`,
  `ViewportLine`, `ViewportCache` (capacity 256; stale-revision eviction;
  hit/miss counters), `LayoutRevision`, `LayoutInvalidation`,
  `OverscanPolicy` (6-line default). No-wrap source mode with vertical +
  horizontal scrolling; `pageup`/`pagedown` whole-page scroll (locked-GPUI
  keystroke names); horizontal wheel support; scroll clamping on both axes.
- **Gutter**: digit-count-sized line-number column, gutter background +
  hairline divider, active-line number color — all tokens from
  `umark-theme`; clicking the gutter selects the clicked physical line's
  content (tested); text selection is never preempted.
- **Long lines**: shaping caps at 20 000 bytes/line on a char boundary
  (`MAX_SHAPE_BYTES_PER_LINE`, `LineText.degraded`); the degraded count is
  tracked per frame. A giant single line can never hang shaping or OOM.
- **Tree-sitter service** (`highlighting.rs`): `SyntaxGeneration`,
  `SyntaxTicket`, `SyntaxJob` (`Send + 'static`), `SyntaxCompletion`,
  `SyntaxCoordinator`, `SyntaxSnapshot`, `HighlightSpan`, `HighlightClass`;
  identity binding, same-revision coalescing, revision-regression rejection,
  composition gate at both prepare and snapshot construction,
  Accepted/Foreign/StaleGeneration/StaleRevision/Duplicate acceptance.
  Background execution via GPUI's background executor; the coordinator holds
  no document buffer and no text. Parse/query failure degrades to plain body
  color without affecting editing.
- **Grammar**: tree-sitter-md 0.5.3 block + inline grammars; the crate's
  official highlight queries plus a documented Umark supplement (info string,
  quote markers, task checkboxes, table delimiter cells and pipes, HTML
  blocks/tags, character references). Query compile failure is a typed error.
- **Class mapping**: all 22 required classes covered; official generic
  captures disambiguated by node kind and parent kind; capture names never
  leak into public API. Overlap resolution is deterministic: priority-ordered
  claiming with interval subtraction and adjacent merging (verified by tests
  for sortedness and non-overlap).
- **Incremental parsing decision**: full background parse per revision —
  tree-sitter-md's dual-tree model cannot safely consume a single InputEdit
  for both trees; pseudo-incremental updates would desynchronize inline
  colors. The spec's documented fallback applies with strict stale-result
  rejection.
- **Search** (`search.rs`): `SearchQuery`/`SearchOptions`/
  `SearchMatch`/`SearchResultSet`/`SearchGeneration`/`SearchCoordinator`/
  `SearchJob`/`SearchCompletion`. Byte-wise scan with ASCII-only case folding
  (explicitly not Unicode-folding); char-boundary-validated matches so CJK,
  Emoji, and chunk-spanning needles work; wrap-around next/previous;
  Replace Current through one unified-history transaction plus automatic
  re-query; stale generations rejected; empty query yields an empty set;
  closing clears everything. One materialization per generation on a worker
  thread — never on the render path.
- **Find UI** (demo page): query input, match count, previous/next,
  replace-with input + Replace button, Close. gpui-component generic input
  only — never as a document editor. Bindings: `cmd-f`, `escape` (restores
  editor focus), `cmd-g`, `cmd-shift-g`.

## Validation record

Pinned toolchain and release-sensitive macOS 14 environment; exit codes 0.

- `cargo test -p umark-source-editor --locked`: **140 passed, 0 failed**
  (43 spike preserved; Step 6B/6C suites intact; new: viewport/cache/clamp/
  page/gutter-width math, highlight class matrix incl. CJK/Emoji/CRLF/table/
  task/quote/html/escape, protocol coalescing/stale/duplicate, search matrix
  incl. wrap/fold/replace/10 MiB worker).
- `cargo test --workspace --locked`: **351 passed, 0 failed** (96 document +
  17 FFI + 52 Markdown + 13 render-model + 140 source-editor + 32 theme)
  plus 1 theme doc-test.
- `cargo fmt --all --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed.
- `RUSTDOCFLAGS="-D warnings" cargo doc -p umark-source-editor --no-deps
  --locked`: passed.
- `./scripts/check-gpui-revision.sh`: locked revisions unchanged.
- `./scripts/check-crate-dependency-graph.sh`: exact internal graph, no new
  internal edge, still exactly 15 packages.
- `cargo metadata --format-version 1 --locked`; `cargo tree -p
  umark-source-editor --locked`: tree-sitter 0.26.9 / tree-sitter-md 0.5.3
  resolved; the new dependency trees contain no CLI, Clap, Oniguruma, second
  GPUI, or network runtime. Syntect appears only through pinned gpui-base and
  predates this step (already in the lockfile at the Step 6B baseline).
- `./scripts/test-ffi-spike.sh`: exactly `F1`; arm64 static library; Swift
  Probe arm64, macOS `minos 14.0`.
- `git diff --check`: clean.
- `cargo run -p umark-app --locked`: launched with the formal demo (gutter,
  highlighting, find bar) and terminated cleanly after an initial keystroke
  name fix (`page-down` → locked-GPUI `pagedown`).

## Required-scenario map

| Scenario | Where |
|---|---|
| Viewport first/middle/last + overscan | `layout.rs` window tests; `visible_window_stays_bounded_for_ten_mib_documents` |
| Resize/theme invalidation | `invalidation_kinds_clear_the_right_state` |
| Horizontal scroll ≠ UTF-8 drift | `horizontal_scroll_does_not_change_utf8_mapping` |
| Scroll clamp both axes | `scroll_clamps_both_axes` |
| Page up/down | `page_scrolling_moves_whole_pages_and_clamps` + bound actions |
| Reveal selection / click result | `reveal_selection`, `select_current_match` + find bar buttons |
| 10 MiB visible-only planning | `ten_mib_document_only_plans_visible_lines` |
| Giant single line fallback | degradation cap (`read_visible_lines`) + `degraded_lines` counter |
| Grammar load / classes | `highlighting.rs` class matrix tests |
| Heading/emphasis/strike/code/link/list/task/quote/table/html/escape | dedicated assertions per construct |
| Chinese/Emoji/CRLF highlight & search | `cjk_and_emoji_highlight_without_error`, `search_finds_ascii_cjk_and_emoji_matches` |
| Stale completion (highlight & search) | `stale_and_foreign_completions_are_rejected`, `stale_search_results_are_rejected` |
| Coalescing | `same_revision_coalesces_and_composition_is_refused` |
| 10 MiB background result | `ten_mib_search_runs_on_a_worker_thread` |
| Case-sensitive vs ASCII-insensitive | `ascii_case_folding_only` |
| Wrap next/prev | `search_wraps_next_and_previous` |
| Replace current + requery + undo | `replace_current_uses_one_transaction_and_requeries` |
| Empty query | `empty_query_and_close_clear_results` |
| Regression IME/undo/grapheme/clipboard/FFI | Step 6B/6C suites still green; FFI F1 |

## Manual verification (pending)

Real-system checks that remain human-only: visual gutter/highlight fidelity
on both themes, find-bar focus flow (cmd-f → esc restores typing), candidate
window over highlighted text, page-key feel. **Status: Needs user manual
verification.**

## Files

Added: `crates/umark-source-editor/src/{viewport,highlighting,search}.rs`;
`docs/SOURCE_EDITOR_VIEWPORT.md`; `docs/SOURCE_HIGHLIGHTING.md`;
`docs/SOURCE_SEARCH.md`;
`docs/adr/016-source-editor-viewport-and-highlighting.md`; this handoff.
Modified: `crates/umark-source-editor/src/{lib,actions,editor,editor_state,
element,theme,tests}.rs`, `crates/umark-source-editor/Cargo.toml`,
`Cargo.toml`, `Cargo.lock`, `docs/DEPENDENCIES.md`,
`THIRD_PARTY_NOTICES.md`, `docs/IMPLEMENTATION_STATUS.md`.

The protected untracked `Umark v0.1 剩余开发总执行计划.md` was not staged,
modified, moved, or committed.

## Known limitations

- Full reparse per revision for highlighting (no incremental InputEdit) —
  documented above; correctness over speed at v0.1 scale.
- ASCII-only case-insensitive search; Unicode case folding is future work.
- No regex search, no replace-all, no cross-document search (per plan).
- Comment-class coloring is reserved; HTML comments currently color as Html.
- Per-language fenced-code injection is a reserved boundary only.

**Execution stops here per plan: Step 7 App Shell is NOT entered.**
