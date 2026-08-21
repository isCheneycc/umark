# Step 4C Handoff: Transactions, Anchors, and Unified Undo/Redo

## Status

Step 4C is accepted. The complete locked quality gate passed on 2026-08-21,
including the FFI F1 rebuild.

- Baseline SHA: `1ef3e02b6e6505c88ef720f2233d6680ec136515`.
- Baseline subject: `feat(document): add rope-backed document buffer`.
- Planned completion subject:
  `feat(document): add transactions anchors and unified undo`.
- Resolve the completion SHA from a checkout containing this document with:

  ```bash
  git log -1 --format=%H -- docs/STEP_4C_HANDOFF.md
  ```

The handoff uses a path-based lookup because a commit cannot embed its own
final SHA before it exists.

## Dependency result

Step 4C adds no runtime dependency and no internal Umark dependency.
`umark-document` remains backed by private Ropey 1.6.1 and thiserror 2.0.20.
It adds exact `quickcheck = 1.1.0` as a test-only dependency with default
features disabled. Property runs use a fixed seed so a failing generated case
is reproducible. QuickCheck does not enter production, the FFI archive, or the
public API.

## Public API added

Transaction construction and intent:

- `TextEdit`;
- `EditTransaction`;
- `EditKind`;
- `TransactionGroup`; and
- `TransactionError`.

Anchor migration and outcomes:

- `AnchorTransform` and `AnchorTransformError`;
- `TransactionOutcome`;
- `HistoryOutcome`; and
- `HistoryDirection`.

History, save points, and composition:

- `UndoHistory` and `DocumentSavePoint`;
- `TransientEdit` and `CompositionUnmarkOutcome`; and
- read-only `CompositionTransaction`.

`DocumentBuffer` now publicly provides:

- `apply_transaction` as the sole committed forward mutation entry;
- `undo`, `redo`, `can_undo`, `can_redo`, and read-only `undo_history`;
- `is_dirty`, `mark_saved`, `save_point`, `snapshot_for_save`, and
  `acknowledge_saved`;
- `begin_composition`, `update_composition`, `commit_composition`,
  `cancel_composition`, `unmark_composition`, and read-only `composition`; and
- `committed_snapshot` for parse/save boundaries that must reject transient
  composition text.

Ropey and the raw primitive remain private. No public signature exposes Rope,
RopeSlice, history internals, or the crate-private `ContentStateId`.

## Core invariants

### Transactions

- All edit spans are exact UTF-8 boundaries in the same pre-transaction state.
- `expected_revision` must equal the live document revision.
- Overlap and any same-start pair are rejected before document mutation.
- Changed edits apply right to left to a Rope candidate; the requested
  post-selection validates before publication.
- Errors preserve text, revision, dirty state, Undo, and Redo.
- Content no-ops do not advance revision, create history, or clear Redo.
- Each changed primitive advances revision exactly once.

### Anchors and selections

- Insertions keep `Before` at the insertion point and move `After` to the
  inserted end.
- A non-empty replacement resolves start/interior anchors to the new start or
  end according to bias; the old exclusive end maps to the new exclusive end.
- Following anchors shift by the exact UTF-8 byte delta.
- Arithmetic is checked; selection anchor/head direction and both biases are
  preserved.
- Applied outcomes return exact no-op-free `AnchorTransform` geometry.

### Unified history and dirty state

- History stores affected deleted/inserted fragments and geometry, not full
  documents or Rope snapshots.
- Undo/Redo verifies recorded fragments and is independent of the current
  caret; recorded directional selections are restored exactly.
- Adjacent transactions with one explicit group token form one stack unit.
- New changed input clears Redo; rejected and no-op input does not.
- Save points compare branch-unique committed content-state identities rather
  than revisions or a mutable dirty boolean. Each point is bound to the
  document that issued it.
- `snapshot_for_save` captures immutable bytes and their save candidate
  together and immediately closes transaction grouping. A later
  `acknowledge_saved(candidate)` marks only that captured state, so edits made
  during background I/O remain dirty and Undo can return to the saved state.

### Composition

- Marked-text begin/update is transient and produces no history.
- Empty marked text cancels an active composition and is ignored while idle.
- An unmark signal reports `Ambiguous` and leaves active marked text intact;
  Umark never guesses commit versus cancel.
- Commit creates at most one original-to-final composition history entry.
- Cancel restores the exact original fragment and selection without adding
  history or clearing Redo.
- Committed edit/history/save/committed-snapshot operations are blocked while
  composition is active.
- Transient and cancel outcomes keep parse/autosave gates closed.

## Property and scenario suites

The Step 4C suite includes conventional unit scenarios and QuickCheck 1.1.0
properties with a fixed seed. It covers byte-exact Undo/Redo, anchor bounds,
reversed selection preservation, pre-state multi-edit ordering, composition
commit/cancel, caret-independent Undo, redo invalidation, grouping, dirty
branch identity, stale/history failure atomicity, and 10 MiB fragment-only
history behavior.

The final validation record is:

- `STEP_4C_DOCUMENT_TEST_RESULT: PASSED (69 passed, 0 failed)`
- `STEP_4C_DOCUMENT_TEST_COUNT: 69 unit tests; 0 doctests`
- `STEP_4C_QUICKCHECK_CASES_AND_SEED: PASSED (3 properties x 256 successful cases; max 2048; size 24; seeds 0x554d41524b344331, 0x554d41524b344332, 0x554d41524b344333)`
- `STEP_4C_WORKSPACE_TEST_RESULT: PASSED (129 passed, 0 failed: 69 document + 17 FFI + 43 source-editor)`
- `STEP_4C_FFI_RESULT: F1 (staticlib arm64; Swift Probe arm64, macOS minos 14.0)`

## Ten-megabyte behavior

The dynamic 10 MiB scenario performs a middle transaction and verifies
byte-exact Undo/Redo plus snapshot isolation. `UndoHistory::retained_text_bytes`
must equal only the affected deleted plus inserted fragment bytes; the
transaction path must not materialize another complete document as a history
payload. No large fixture or machine-sensitive timing threshold is used.

## Verification commands

Run with official rustup Rust 1.97.1, explicit macOS 14 deployment target, and
the active macOS SDK:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"

git status --short
git rev-parse HEAD

rustup run 1.97.1 rustc --version --verbose
rustup run 1.97.1 cargo --version

./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh

rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-document --locked
rustup run 1.97.1 cargo tree -p umark-ffi --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-document --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-document --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```

Every real exit code must be recorded. FFI acceptance remains exactly `F1`,
including arm64 static library and Swift Probe with macOS `minos 14.0`. The
locked GPUI revisions and exact internal crate graph must not change.

## Known limitations

Step 4C deliberately does not implement:

- file decoding/encoding, UTF-8 BOM stripping/restoration, or preferred line
  ending detection;
- file open, atomic save, external-change conflict handling, or recovery;
- Markdown parsing or incremental parse scheduling;
- a global durable-anchor registry or asynchronous anchor reconciliation;
- automatic semantic grouping heuristics beyond explicit adjacent group
  tokens;
- GPUI wiring or the formal Source/Rich Editor views; or
- collaboration/operational transforms.

The editor surfaces must integrate this API rather than create another Buffer,
offset model, mutation path, or Undo stack.

## Files and next step

Step 4C implementation lives in `umark-document`'s `anchor.rs`, `buffer.rs`,
`transaction.rs`, `undo.rs`, `property_tests.rs`, and public exports in
`lib.rs`, with exact test-only dependency updates and living documentation.
The user's untracked total-plan Markdown file is not part of this step.

With every validation record passing, Step 4C can be committed independently.
The next plan step is **Step 4D: file loading, atomic save, external-change
handling, and recovery**. Step 4D must consume
`snapshot_for_save`, `acknowledge_saved`, `DocumentMetadata`, and save-point
identity; it must not implement a second text or mutation core.
