# Step 6B Handoff: Document-backed Formal Source Editor Core

## Status

Step 6B is complete. The release-sensitive quality gate passed on 2026-08-21
before the independent Step 6B commit was created.

- Baseline SHA: `ddafec7fad8cf2de387d8e7a71721c84a6beaa23`.
- Baseline subject: `feat(theme): add Umark semantic theme system`.
- Completion subject:
  `feat(source-editor): add document-backed GPUI editor core`.
- After the commit exists, resolve its completion SHA with:

  ```bash
  git log -1 --format=%H -- docs/STEP_6B_HANDOFF.md
  ```

## What was built

The formal `SourceEditor` replaces the spike as the product entry:

- **Document injection**: `SourceEditor::new(Entity<DocumentBuffer>,
  UmarkTheme, window, cx)`. The demo page creates the buffer entity; the
  editor never constructs or copies a document. Two sessions over one entity
  share one revision stream; stale transactions fail atomically.
- **`buffer_bridge.rs`**: headless, GPUI-free bridge implementing the UTF-16
  boundary (document checked conversions only — mid-surrogate and
  out-of-bounds fail atomically), committed replacements via
  `EditTransaction` (`EditKind::Insert|Replace`, expected revision, both
  directional selections), and the verified composition state machine
  (`begin`/`update`/`commit`/empty-update-`cancel`/idle-no-op/`unmark` →
  Ambiguous). History replay returns `HistoryOutcome` selections.
- **`input_handler.rs`**: the locked GPUI `EntityInputHandler` —
  `text_for_range`, `selected_text_range`, `marked_text_range`,
  `replace_text_in_range` (commit while active), `replace_and_mark_text_in_range`,
  `unmark_text`, `bounds_for_range`, `character_index_for_point`,
  `set_selected_text_range` (direction preserved), `text_length_utf16`.
- **Viewport v0** (`layout.rs`, `element.rs`, `selection_geometry.rs`): no-wrap
  physical lines; only visible + 6-line overscan read and shaped per frame;
  bounded layout cache keyed by `(revision, line, font size, theme hash)`;
  native GPUI line painting with background, current-line highlight,
  selection quads, marked underline, and caret; wheel scrolling with clamp;
  click-to-caret through shaped `index_for_x`; IME candidate bounds from the
  same painted geometry.
- **Actions**: `SourceEditorUndo`/`SourceEditorRedo` on `cmd-z`/
  `cmd-shift-z` in the `UmarkSourceEditor` context; keyboard, demo buttons,
  and menus share one method; restored selections come from
  `HistoryOutcome`, never the caret.
- **Events**: `DocumentChanged{revision}`, `SelectionChanged{selection}`,
  `FocusChanged{focused}`, `CompositionChanged`, `RequestRevealSelection` —
  no text payload.
- **Theme adapter**: `theme.rs` converts `Color→Rgba/Hsla`,
  `TextWeight→FontWeight`, `FontRole→family`; `EditorPalette` snapshots the
  derived colors.
- **Spike retirement**: the shell's default page is the formal
  `SourceEditorDemo` (one `Entity<DocumentBuffer>` + formal editor +
  diagnostics); the Step 3C spike moved to `umark-ui/src/spike_page.rs`,
  reachable through the explicit "Dev: IME Spike" action. All 43 spike tests
  still run; no trace was deleted.

## Dependency graph note

One internal edge was added and documented per ADR-006's own process:
`umark-ui → umark-document` (the demo page must create the shared buffer
entity). `scripts/check-crate-dependency-graph.sh` and
`docs/adr/006-crate-dependency-graph.md` both reflect it. The DAG is
unchanged otherwise; no package was added or removed (still exactly 15).

## Validation record

All commands ran under the pinned toolchain and release-sensitive macOS 14
environment; every exit code was 0.

- `rustup run 1.97.1 rustc --version` → 1.97.1 (8bab26f4f); cargo 1.97.1.
- `./scripts/check-gpui-revision.sh`: locked revisions unchanged.
- `./scripts/check-crate-dependency-graph.sh`: 15-package graph with the one
  documented `umark-ui → umark-document` edge.
- `cargo metadata --format-version 1 --locked`: passed.
- `cargo check --workspace --locked`: passed.
- `cargo fmt --all --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed.
- `cargo test -p umark-source-editor --locked`: **92 passed, 0 failed**
  (43 preserved spike + 49 new).
- `cargo test --workspace --locked`: **303 passed, 0 failed**
  (96 document, 17 FFI, 52 Markdown, 13 render-model, 92 source-editor,
  32 theme) plus 1 theme doc-test.
- `RUSTDOCFLAGS="-D warnings" cargo doc -p umark-source-editor --no-deps
  --locked`: passed.
- `./scripts/test-ffi-spike.sh`: exactly `F1`; static library arm64; Swift
  Probe arm64, platform macOS, `minos 14.0`.
- `git diff --check`: clean.
- `cargo run -p umark-app --locked`: the app launched with the formal demo
  page as the default surface and was terminated cleanly.

## Required-scenario map

| Scenario | Where covered |
|---|---|
| Document entity injection | constructor contract + demo page; two-session revision test |
| Two editors, one revision | `stale_revision_from_a_second_session_fails_atomically`, `two_sessions_observe_one_revision_stream` |
| ASCII / 中文 / Emoji insert | `ascii_insertion…`, `chinese_insertion…`, `emoji_insertion…` |
| Selection replacement | `selection_replacement_collapses_caret_after_inserted_text` |
| UTF-16 surrogate validation | `utf16_ranges_convert_through_document_offsets`, `mid_surrogate_request_never_mutates_the_document` |
| Stale revision atomic failure | `stale_expected_revision_fails_atomically` |
| IME begin/update/commit | `ime_commit_creates_exactly_one_history_entry_across_updates` |
| IME Escape cancel | `ime_escape_cancel_restores_original_fragment_without_history` |
| No-active empty update | `empty_marked_update_without_composition_is_ignored_noop` |
| unmark ambiguous | `unmark_is_ambiguous_while_active_and_inactive_when_idle` |
| Commit = one Undo; cancel = none | composition commit/cancel tests |
| Undo/Redo selection | `undo_redo_restore_recorded_selections_regardless_of_current_caret` |
| Visible line planner / overscan | `layout.rs` tests incl. 10 MiB window bound |
| Scroll clamp | `scroll_clamping_stays_inside_content` |
| Click hit test | `click_hit_test_maps_positions_through_laid_out_lines` |
| Caret bounds | `caret_bounds_share_frame_geometry` |
| Moved/resized candidate geometry | **pending manual verification** (same geometry code path as painted caret) |
| 10 MiB visible-only | `ten_mib_document_only_plans_visible_lines` |
| No `materialize_text()` in production | `production_modules_never_materialize_or_copy_the_document` |
| No Rope / full String in state | `editor_state_holds_no_full_text_fields` + hygiene checks |
| No SpikeBuffer / component editor | `production_modules_do_not_reference_spike_or_component_editor` |
| Theme adapter | `theme.rs` tests + `theme_values_flow_through_the_adapter_palette` |
| Spike tests unchanged | all 43 original tests still pass |

## Manual verification (pending)

Per Step 6B.17 this session cannot operate real system input. The following
must be re-verified by a human on `cargo run -p umark-app --locked`:

- English typing; Simplified Pinyin composition; Space/Enter/digit commits;
  Escape cancel; selection replacement via IME.
- Undo/Redo through keyboard and buttons.
- Candidate window position on the first line, a multiline middle position,
  after window move/resize, and at the visible bottom after scrolling.

**Status: Needs user manual verification.** The automated suite covers the
identical state machines; this item blocks nothing downstream but must not be
recorded as passed until observed.

## Files

Added: `crates/umark-source-editor/src/{actions,buffer_bridge,editor,
editor_state,element,events,input_handler,layout,selection_geometry,tests}.rs`;
`crates/umark-ui/src/{source_editor_demo,spike_page}.rs`;
`docs/SOURCE_EDITOR_CORE.md`; `docs/adr/014-document-backed-source-editor.md`;
this handoff. Modified: `crates/umark-source-editor/src/{lib,theme}.rs`,
`crates/umark-ui/src/{lib,shell}.rs`, `crates/umark-ui/Cargo.toml`,
`Cargo.lock`, `scripts/check-crate-dependency-graph.sh`,
`docs/adr/006-crate-dependency-graph.md`,
`docs/IMPLEMENTATION_STATUS.md`. Removed: empty placeholders
`adapter.rs`, `revision_sync.rs`.

The protected untracked `Umark v0.1 剩余开发总执行计划.md` was not staged,
modified, moved, or committed.

## Known limitations and next step

- No arrow/Backspace/Delete keyboard editing, word movement, drag or
  multi-click selection, or clipboard (Step 6C).
- No horizontal scrolling, gutter/line numbers, Find, syntax highlighting,
  soft wrap, or Page Up/Down (Step 6D).
- No typing coalescing yet: each committed input is its own history unit.
- Manual IME verification is pending as recorded above.

Next step: **Step 6C — Grapheme-safe editing, Selection, and Clipboard**.
