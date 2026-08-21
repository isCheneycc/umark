# Step 4D Handoff: Safe File I/O and Recovery

## Status

Step 4D is accepted. The complete locked quality gate passed on 2026-08-21.

- Baseline SHA: `9b16b1ae081946f142d82e5a0a5c88838e0e0b61`.
- Baseline subject:
  `feat(document): add transactions anchors and unified undo`.
- Planned completion subject:
  `feat(document): add safe file IO and recovery primitives`.
- Resolve the completion SHA from a checkout containing this document with:

  ```bash
  git log -1 --format=%H -- docs/STEP_4D_HANDOFF.md
  ```

The path lookup is used because a commit cannot embed its own final SHA.

## Dependency result

Step 4D adds exact `sha2 = 0.10.9` as a normal `umark-document` dependency.
It provides SHA-256 for physical-byte file revisions and Recovery integrity.
The crate adds no internal Umark dependency, async runtime, serde, tempfile,
rand, platform unsafe, GPUI, or AppKit dependency.

The production boundary is:

```text
umark-document
├── ropey = 1.6.1
├── sha2 = 0.10.9
└── thiserror = 2.0.20
```

QuickCheck 1.1.0 remains test-only. SHA-2 enters the future FFI link chain, so
the F1 probe is mandatory.

## File I/O contract

The file module provides Umark-owned types for:

- a 32-byte `FileContentHash` whose algorithm is SHA-256;
- content-addressed `FileRevision` over all physical bytes, including BOM;
- `LoadedDocument` with decoded buffer and source revision;
- explicit `SavePrecondition` values;
- `AtomicSaveOutcome`; and
- fully staged `FileIoError` values.

The blocking public operations load strict UTF-8, observe a file revision, and
atomically persist an immutable snapshot. Names carry the `_blocking` suffix
and Rustdoc prohibits UI-thread use.

The exact operations are:

- `load_utf8_file_blocking`;
- `read_file_revision_blocking`; and
- `save_snapshot_atomic_blocking`.

Loading strips only a physical leading UTF-8 BOM and never performs lossy
decoding. Text, LF/CRLF/CR, mixed endings, trailing delimiters, spaces, NUL,
and Markdown syntax remain exact. Preferred ending uses majority then first
occurrence, defaulting to LF when absent.

Saving streams snapshot chunks through a same-directory `create_new`
temporary file, restores BOM metadata, preserves existing regular-file
permissions, flushes and syncs data, rechecks the explicit precondition,
renames atomically, and syncs the directory. Symlinks and non-regular targets
are rejected. Rename-before failures explicitly clean the temporary file;
rename-after directory-sync failure reports committed bytes with uncertain
durability.

## Asynchronous save integration

Workspace must use the existing Step 4C lifecycle:

```text
snapshot_for_save
    -> background atomic save
    -> acknowledge_saved(the exact captured candidate)
```

The disk layer does not receive a mutable `DocumentBuffer` and cannot mark a
newer state clean. Composition blocks snapshot capture. A save precondition
can reject an externally changed destination; the documented POSIX
check-to-rename race remains for the later watcher/conflict layer.

## Recovery contract

Recovery exposes `RecoveryId`, `RecoveryRevision`,
`RecoveryRemovalOutcome`, `RecoveryStore`, `RecoveredDocument`, and
`RecoveryError`. Store I/O is explicit through `write_blocking`,
`read_blocking`, `list_blocking`, and revision-guarded
`remove_if_current_blocking`. It consumes an immutable committed snapshot,
never calls `snapshot_for_save`, never acknowledges a save point, and never
automatically overwrites its recorded source path.

Format version 1 is a bounded binary record containing magic/version, an
embedded identifier bound to the fixed filename, document metadata and
revision, optional source path and file revision, UTF-8 payload without a BOM,
and SHA-256 integrity. Identifier mismatch, unknown versions or enum values,
truncation, over-limit lengths, invalid UTF-8, checksum mismatch, and trailing
bytes are rejected. Explicit materialization creates a revision-zero, dirty
buffer with no Undo entry.

Store writes reuse the file module's atomic path. Listing ignores unrelated
and temporary files. Each write returns the exact record revision; cleanup
preserves a newer record as `Superseded`, treats absence idempotently, and
synchronizes the directory after an actual deletion. Clones of one store share
an in-process operation lock. Independently constructed handles and other
processes remain outside that lock, so Workspace must share one handle per
root.

Both physical document files and Recovery payloads have explicit 64 MiB v0.1
limits. Save validation includes BOM bytes and runs before disk mutation.
Recovery read constructs the dirty Rope-backed candidate on its blocking path;
`into_document` moves it without another full copy, while `text()` is an
explicit lazy O(n) contiguous cache.

## Verification record

- `STEP_4D_DOCUMENT_TEST_RESULT: PASSED (96 passed, 0 failed)`
- `STEP_4D_DOCUMENT_TEST_COUNT: 96`
- `STEP_4D_WORKSPACE_TEST_RESULT: PASSED (156 passed, 0 failed: 96 document + 17 FFI + 43 source-editor)`
- `STEP_4D_RUSTDOC_RESULT: PASSED (-D warnings)`
- `STEP_4D_FFI_RESULT: F1`
- Static library:
  `target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a`
- Static library architecture: `arm64`.
- Swift Probe: `/tmp/umark-ffi-spike`.
- Swift Probe architecture/platform/minos: `arm64`, `macOS`, `14.0`.
- Default archive `nm` status: `1`, classified by the existing strict script
  as the pinned LLVM 22 producer versus Apple LLVM metadata-reader mismatch
  plus symbol-free standard-library members; exact Umark archive exports and
  final linked-binary symbols were present.
- Every command in the validation list returned exit code `0`.

Required scenario coverage includes:

- byte-identical unmodified save;
- BOM, LF/CRLF/CR, mixed endings, final delimiter, spaces, NUL, and Unicode;
- invalid UTF-8 with exact physical offset;
- SHA-256 revision coverage including BOM;
- existing permission retention;
- precondition conflict and injected write failure preserving the original;
- temporary-file cleanup;
- Recovery roundtrip, corruption, truncation, unknown version, checksum,
  trailing-data, listing, revision-guarded cleanup, and 64 MiB bounds;
- real 10 MiB file save/load/hash and Recovery roundtrips; and
- save snapshot acknowledgement after intervening edits remains dirty.

## Verification commands

Run with official rustup Rust 1.97.1 and the macOS 14 build environment:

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
rustup run 1.97.1 cargo tree -p umark-document --edges normal,build --locked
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
with arm64 static library and Swift Probe, platform macOS, minos 14.0. GPUI
revisions and the internal 15-package graph must remain unchanged.

## Known limitations

Step 4D deliberately does not implement:

- non-UTF-8 decoding or an encoding-selection UI;
- GPUI background-task scheduling;
- file watching, coordinated file access, or conflict UI;
- an atomic content-hash compare-and-swap rename unavailable from POSIX;
- Apple `F_FULLFSYNC` beyond safe standard-library fsync behavior;
- autosave timing, Recovery retention policy, or launch UI;
- file bookmarks, sandbox entitlements, package export, or release signing; or
- Markdown parsing and rendering.

These primitives must remain the one disk boundary; later Workspace code must
not add direct lossy reads or truncate-in-place writes.

## Files and next step

Implementation lives in `umark-document`'s `file_io.rs` and `recovery.rs`, with
public exports in `lib.rs`, SHA-2 dependency records, ADR 009, and the
integration guide. The user's untracked total-plan Markdown is not part of the
commit.

After the independent Step 4D commit, the total plan proceeds to **Step 5A:
renderer-neutral Render Model**. That step must not move file persistence,
Recovery, Ropey, or editor state into `umark-render-model`.
