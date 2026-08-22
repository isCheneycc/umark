# Step 6C Handoff: Grapheme-safe Editing, Selection, and Clipboard

## Status

Step 6C is complete. The release-sensitive quality gate passed on 2026-08-21
before the independent Step 6C commit was created.

- Baseline SHA: `1139416a25686c6486e7c3fc4a901d1672dd0715`.
- Baseline subject:
  `feat(source-editor): add document-backed GPUI editor core`.
- Completion subject:
  `feat(source-editor): add grapheme-safe editing and selection`.
- After the commit exists, resolve its completion SHA with:

  ```bash
  git log -1 --format=%H -- docs/STEP_6C_HANDOFF.md
  ```

## What was built

- **Dependency**: `unicode-segmentation = "=1.12.0"` pinned in the root
  manifest; production dependency of `umark-source-editor` only.
  `Cargo.lock`, `docs/DEPENDENCIES.md`, and `THIRD_PARTY_NOTICES.md` updated
  (MIT OR Apache-2.0 recorded).
- **Document chunk API**: `chunk_at_utf8` / `chunk_beginning_at_utf8` on both
  `DocumentBuffer` and `DocumentSnapshot` — renderer-neutral, O(log N), no
  Ropey type leakage, no second buffer. The crate dependency graph keeps its
  exact shape (document remains a leaf).
- **`grapheme.rs`**: `GraphemeCursor` engine with chunk feeding
  (`PreContext`/`NextChunk`), scalar-boundary snapping,
  at-or-before/at-or-after queries, cluster expansion, and UAX #29 word
  queries with growable 2048-byte windows. CRLF is one cluster; chunk-spanning
  graphemes resolve correctly; nothing materializes.
- **`editing.rs`**: Backspace/Delete remove one whole cluster or the ordered
  selection via one `EditKind::Delete` transaction (one history unit);
  composition-active deletion is refused atomically.
- **`navigation.rs`**: full macOS keyboard matrix (grapheme arrows with
  selection-edge collapse, Shift extension with anchor preservation,
  desired-x vertical motion through `VisualXProvider`, Home/End, Cmd+arrows,
  Option+arrows with transparent whitespace runs and punctuation stops,
  Cmd+A). Caret never rests inside a cluster.
- **Mouse**: Shift+Click extend; anchor/head drag selection with live shaped
  quads; edge autoscroll; double-click word; triple-click line; composition
  clicks focus only.
- **`clipboard.rs` + actions**: Copy (collapsed = no-op, revision unchanged),
  staged Cut (write must succeed before the single delete transaction),
  Paste (one transaction; NUL/newlines/CJK/emoji verbatim; empty clipboard =
  explicit no-op); all refused during composition. Platform seam behind
  `ClipboardWrite`/`ClipboardRead`; GPUI adapter binds
  `read_from_clipboard`/`write_to_clipboard`.
- **Keybindings** (`UmarkSourceEditor` context): cmd-a/c/x/v, left/right/up/
  down + shift variants, home/end + shift, cmd-left/right/up/down, alt-left/
  right + shift variants, backspace, delete — exact locked-GPUI keystroke
  names; no overlap with app-global actions.

## Validation record

Pinned toolchain, release-sensitive macOS 14 environment; every exit code 0.

- `cargo test -p umark-source-editor --locked`: **114 passed, 0 failed**
  (43 spike preserved; Step 6B suite intact; new: grapheme engine, deletion
  sequences, navigation matrix, clipboard atomicity, 10 MiB mid-document ops).
- `cargo test --workspace --locked`: **325 passed, 0 failed** (96 document +
  17 FFI + 52 Markdown + 13 render-model + 114 source-editor + 32 theme)
  plus 1 theme doc-test.
- `cargo fmt --all --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed.
- `RUSTDOCFLAGS="-D warnings" cargo doc -p umark-source-editor --no-deps
  --locked`: passed.
- `./scripts/check-gpui-revision.sh`: locked revisions unchanged.
- `./scripts/check-crate-dependency-graph.sh`: passed; no new internal edge;
  still exactly 15 packages.
- `cargo metadata --format-version 1 --locked`: passed.
- `./scripts/test-ffi-spike.sh`: exactly `F1`; arm64 static library; Swift
  Probe arm64, macOS `minos 14.0`.
- `git diff --check`: clean.

## Required-scenario map

| Scenario | Test |
|---|---|
| Emoji / flag / ZWJ / combining / keycap / skin-tone / variation delete | `backspace_removes_whole_emoji_cluster`, `backspace_removes_flag_zwj_combining_and_keycap_sequences` |
| CRLF as one unit | `crlf_is_deleted_as_one_unit` |
| Chunk-boundary grapheme | `grapheme_engine_resolves_boundaries_in_a_large_document` (10 MiB, mid-document globe) |
| 10 MiB middle grapheme | `ten_mib_middle_grapheme_deletion_stays_bounded` |
| Left/Right, collapse, Shift extend | `left_right_move_by_grapheme_and_collapse_selections`, `shift_extended_reversed_selection_keeps_anchor` |
| Desired x | `vertical_movement_preserves_desired_x_across_lines` |
| Home/End/Word/doc edges | `home_end_word_and_document_edges_behave_like_macos` |
| Selection delete history unit | `delete_forward_and_selection_delete_use_one_history_unit` |
| Composition interaction | `deletion_during_composition_is_refused_atomically` |
| Clipboard copy/no revision change | `copy_writes_selection_and_never_changes_revision` |
| Cut failure atomicity | `cut_failure_leaves_document_untouched` |
| Paste Unicode/NUL/newlines | `paste_replaces_selection_with_unicode_nul_and_newlines` |
| Empty clipboard no-op | `paste_with_empty_clipboard_is_a_noop` |
| No full-text materialize | hygiene tests from Step 6B (still green) |

## Manual verification (pending)

Same session limitation as Step 6B: real-system checks of arrow keys,
Shift+arrows, Home/End, Cmd+arrows, Option+word movement, drag/double/triple
click, autoscroll feel, and clipboard round-trips through the macOS menu bar
must be performed by a human on `cargo run -p umark-app --locked`. **Status:
Needs user manual verification**; automated coverage proves the state
machines.

## Files

Added: `crates/umark-source-editor/src/{grapheme,editing,navigation,clipboard}.rs`;
`docs/SOURCE_EDITOR_INTERACTIONS.md`;
`docs/adr/015-grapheme-selection-and-clipboard.md`; this handoff.
Modified: `crates/umark-document/src/buffer.rs` (chunk API),
`crates/umark-source-editor/src/{lib,actions,buffer_bridge,editor,tests}.rs`,
`Cargo.toml`, `Cargo.lock`, `docs/DEPENDENCIES.md`,
`THIRD_PARTY_NOTICES.md`, `docs/IMPLEMENTATION_STATUS.md`.

The protected untracked `Umark v0.1 剩余开发总执行计划.md` was not staged,
modified, moved, or committed.

## Known limitations and next step

- CJK word grouping is per-ideograph (plain UAX #29); no dictionary-based
  grouping.
- Word windows are heuristic-bounded (grow-on-demand); adversarial inputs can
  widen scans but never scan the full document for a single keypress beyond
  what boundaries require.
- Clipboard write failures are not reported by the locked GPUI API today; the
  trait seam enforces atomicity contractually and is fake-tested.
- Horizontal scrolling, gutter, Find/search, highlighting remain for Step 6D.

Next step: **Step 6D — Viewport, Search, and Tree-sitter Markdown
Highlighting**.
