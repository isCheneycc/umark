# Umark Implementation Status

## Current milestone

M0 — Step 4C: transactions, anchors, and unified Undo/Redo — **accepted**

## Outcome

> **Step 4C now implements one revision-guarded transaction path over the
> private Rope document core, checked anchor migration, document-owned unified
> Undo/Redo, branch-unique save points, and transient composition. The complete
> locked quality gate and FFI F1 rerun passed.**

The implementation keeps Ropey out of every public signature and keeps the raw
replacement primitive crate-private. `DocumentBuffer::apply_transaction` is
the sole public committed forward mutation path for all editor surfaces.
Composition has an explicit transient path whose outcomes gate Markdown parse
and autosave. The exact Step 4C test counts and acceptance results are recorded
in `docs/STEP_4C_HANDOFF.md`.

The prior milestone results remain accepted:

- Step 4B provides the private Ropey-backed UTF-8 core, typed positions,
  exact-boundary conversions, immutable snapshots, and tested 1 MiB/10 MiB
  behavior.
- Step 4A fixed and mechanically enforces the exact acyclic internal
  dependency graph across all 15 Workspace packages.
- Step 3D remains F1: the Rust static library is arm64, links into Swift with
  a strict macOS 14 deployment target, and passes the complete runtime Probe.
- The Step 3C input-foundation result remains B1 under the locked GPUI
  revisions and verified Simplified Pinyin environment.

## Baseline and locked environment

- Step 4C baseline: `1ef3e02b6e6505c88ef720f2233d6680ec136515`.
- Baseline subject: `feat(document): add rope-backed document buffer`.
- Step 4B baseline: `0c379469c26ccf6bd4acf92078b504510bdcd91a`.
- Baseline subject: `refactor: normalize Umark crate dependency graph`.
- Workspace: 15 Cargo packages.
- Rust: official rustup 1.97.1, host/target `aarch64-apple-darwin`.
- Rust commit:
  `8bab26f4f68e0e26f0bb7960be334d5b520ea452`.
- Umark build deployment target: macOS 14.0, Apple Silicon arm64.
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.
- The locked transitive `block v0.1.6` future-incompatibility notice remains;
  no lint or dependency constraint was weakened to hide it.

Release-sensitive builds continue to use the official rustup toolchain. The
Homebrew Rust installation remains present but is not used to produce Umark
release artifacts.

## Accepted Step 4B document core

`umark-document` has exactly two external dependencies and no internal Umark
dependency:

```text
umark-document
├── ropey = 1.6.1 (default features off; simd + cr_lines)
└── thiserror = 2.0.20
```

`unicode_lines` is intentionally disabled. LF, CRLF, and standalone CR are
logical line endings; CRLF is one break, while U+2028 remains ordinary text.

The public model consists of:

- `DocumentBuffer`, `DocumentSnapshot`, and `DocumentRevision`;
- `Utf8Offset`, `Utf16Offset`, `CharOffset`, and `LineIndex`;
- `OffsetEncoding`, `DocumentError`, and `SourceSpan`;
- `AnchorBias`, `TextAnchor`, and directional `Selection`; and
- `TextEncoding`, `Utf8Bom`, `DocumentMetadata`, and `LineEnding`.

UTF-8 byte offsets are canonical. UTF-16 exists for platform boundaries and
char offsets count Unicode scalar values. Every fallible conversion verifies
the requested boundary by round trip, accepts the one-past-end document
position, and rejects an interior UTF-8 byte, interior surrogate position,
out-of-range coordinate, reversed span, or invalid line index without
clipping or panicking.

The Ropey `Rope` remains a private field. Read APIs provide chunk iteration,
explicit full materialization, allocated span/line extraction, exact position
conversion, and line spans with or without their delimiter. Empty documents
have one empty line; a trailing line ending produces Ropey's final empty line.
Metadata records UTF-8 encoding, BOM state, and the preferred future line
ending without normalizing stored text.

`DocumentBuffer::snapshot` clones Ropey's shared structure without first
materializing the text. A snapshot is immutable, `Send + Sync`, and retains
its captured text, metadata, and revision after the source buffer changes.

The only mutation foundation is `replace_primitive`, which is `pub(crate)`.
It validates before mutation, applies a replacement atomically through a
cloned rope, advances a checked revision exactly once for a real change, and
leaves both text and revision unchanged for a no-op or invalid input. Step 4C
keeps it private beneath the formal public transaction/composition layer; no
downstream crate can bypass that layer.

The crate source declares `#![forbid(unsafe_code)]`. Production code contains
no `unwrap`, `expect`, `todo!`, `unimplemented!`, or `panic!` path.

## Step 4C transaction implementation

Committed text changes now enter through one `EditTransaction` API. Each
transaction carries pre-state `TextEdit` spans, directional selection before
and after, descriptive `EditKind`, expected `DocumentRevision`, and an optional
explicit `TransactionGroup`. Construction sorts edits while preserving caller
indices, rejects overlap and all same-start ambiguity, and application rejects
stale revisions and inexact UTF-8 geometry.

Changed edits are prepared against the same pre-state and applied from right
to left to a structurally shared Rope candidate. Candidate text and the
post-edit selection validate before publication. Errors preserve text,
revision, dirty identity, Undo, and Redo. Content no-ops create no history, do
not clear Redo, and do not advance revision; each actual primitive change
advances revision once.

`TextAnchor::transformed_by` and `AnchorTransform` implement checked insertion,
deletion, and replacement migration. Insertion bias distinguishes staying
before inserted bytes from following them. Non-empty replacement resolves
start/interior anchors to the selected new edge and maps the old exclusive end
to the new exclusive end. Both selection endpoints migrate without losing
direction or bias. Applied and history outcomes expose exact no-op-free edit
geometry for view-owned durable anchors.

`UndoHistory` is document-owned and stores only affected deleted/inserted
fragments plus geometry and transaction metadata. Undo/Redo validates live
fragments and restores recorded directional selections independently of the
view's current caret. Adjacent commands with one explicit group token replay
as one unit; new changed input clears Redo.

Dirty state compares a document-bound `DocumentSavePoint` with a branch-unique
committed content-state identity rather than a boolean or document revision.
`snapshot_for_save()` captures immutable bytes and their exact candidate while
closing transaction grouping; `acknowledge_saved()` marks only that candidate
after durable I/O. Later edits therefore remain dirty, Undo can return to the
persisted state after its technical revision advances, and a candidate from a
different document is rejected.

Input-method composition captures only its original/current affected
fragments. Begin/update is transient, commit creates at most one
original-to-final history transaction, and cancel restores exact bytes and
selection without history or redo invalidation. Committed transactions,
Undo/Redo, save-point capture/marking, and committed snapshots are blocked
during composition. Empty marked text cancels an active composition and is
ignored while idle; an unmark event reports ambiguity without guessing commit
or cancel. Transient and cancel outcomes keep parse/autosave gates closed.

QuickCheck 1.1.0 is an exact, default-features-disabled, test-only dependency.
The property suite runs three properties with 256 successful cases each,
maximum 2048 generated attempts, size 24, and fixed seeds ending in `4331`,
`4332`, and `4333` for reproducibility. It does not enter the production graph
or FFI archive.

## Dependency and FFI regression

The Step 4A internal dependency graph remains exact and acyclic; only the
external `ropey` and `thiserror` leaves were added beneath `umark-document`.
The locked GPUI revisions did not move.

The Step 4C FFI rebuild returned exactly `F1`: arm64 static library and Swift
Probe, platform macOS, minos 14.0. The runtime chain remains
`umark-ffi -> umark-markdown -> umark-document`; QuickCheck is dev-only and is
absent from that production link graph.

## Accepted Step 4C quality gate

| Validation | Result |
|---|---|
| GPUI revision check | Locked revisions unchanged |
| Exact internal dependency graph check | 15-package graph passed |
| Locked Cargo metadata | Passed |
| `cargo tree -p umark-document --locked` | Only Ropey 1.6.1 and thiserror 2.0.20 trees |
| `cargo tree -p umark-ffi --locked` | Passed; document dependency visible through Markdown |
| Workspace check | Passed |
| Rustfmt check | Passed |
| Workspace Clippy with `-D warnings` | Passed |
| `cargo test -p umark-document --locked` | 69 passed, 0 failed, including property and 1 MiB/10 MiB cases |
| Workspace tests | 129 passed, 0 failed: 69 document + 17 FFI + 43 source-editor |
| `cargo doc -p umark-document --no-deps` with `RUSTDOCFLAGS=-D warnings` | Passed |
| FFI Spike test | Rebuilt and returned exactly `F1` |
| `git diff --check` | Passed |

## Documentation

- Document core contract: `docs/DOCUMENT_BUFFER.md`.
- Transaction and integration contract: `docs/TRANSACTIONS_AND_UNDO.md`.
- Transaction architecture decision:
  `docs/adr/008-transactions-anchors-and-unified-undo.md`.
- Step 4C continuation record: `docs/STEP_4C_HANDOFF.md`.
- Architecture decision: `docs/adr/007-document-buffer-and-offset-model.md`.
- Step 4B continuation record: `docs/STEP_4B_HANDOFF.md`.
- Dependency inventory: `docs/DEPENDENCIES.md` and
  `THIRD_PARTY_NOTICES.md`.
- Prior boundaries: `docs/STEP_4A_HANDOFF.md` and
  `docs/STEP_3D_HANDOFF.md`.

## Remaining scope boundary

Step 4C does not implement file loading/saving, UTF-8 BOM byte handling,
preferred-ending detection, atomic replacement, external-change conflicts,
recovery, Markdown parsing, GPUI integration, or either formal editor view.
The reserved `file_io.rs` and `recovery.rs` modules remain empty ownership
boundaries rather than false implementations.

After the accepted Step 4C implementation is committed, the next plan step is
**Step 4D: file loading, atomic save, external-change handling, and recovery**.
It must use `committed_snapshot`, existing metadata,
transaction mutation, and save-point identity rather than introduce a second
text core, dirty boolean, or mutation path. File saves must use
`snapshot_for_save` plus `acknowledge_saved` so background persistence cannot
mark newer edits as saved.
