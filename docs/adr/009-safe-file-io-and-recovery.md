# ADR 009: Safe UTF-8 File I/O and Recovery

## Status

Accepted by Step 4D on 2026-08-21 after the complete quality gate recorded in
`docs/STEP_4D_HANDOFF.md`.

## Context

Step 4B established exact UTF-8 text and metadata in a private Rope-backed
buffer. Step 4C established committed snapshots, branch-unique dirty state,
and asynchronous save candidates. Umark now needs a disk boundary that cannot
silently decode, normalize, overwrite externally changed content, publish
input-method marked text, or mark newer edits as saved.

The file layer is a blocking library boundary. It must remain independent of
GPUI and any async runtime so the application can choose its background
executor. It also needs a corruption-detecting Recovery format that never
implicitly overwrites the source document.

## Decision

### Strict UTF-8 boundary

The first file format is UTF-8, optionally prefixed by the three-byte UTF-8
BOM. Loading strips only a BOM at physical byte offset zero and records
`Utf8Bom::Present`; an in-text U+FEFF remains ordinary document content.
Remaining bytes must pass strict UTF-8 validation. Invalid input returns its
exact byte position and does not use replacement characters or a locale
decoder. The error remains an explicit future encoding-selector extension
point.

The Rope receives the decoded text byte-for-byte. File I/O does not normalize
CRLF, LF, standalone CR, mixed line endings, final line endings, spaces, NUL,
or Markdown syntax. Preferred line ending is descriptive metadata only: the
dominant CRLF/LF/CR delimiter wins, ties use the first delimiter encountered,
and a document without a delimiter defaults to LF.

Version 0.1 bounds both loading and saving to 64 MiB of physical bytes,
including a BOM. The limit is checked from metadata before read allocation and
from Snapshot length before any save-side filesystem action. This bounds the
current full-file UTF-8 validation and Rope construction model while retaining
6.4x headroom above the 10 MiB correctness fixture.

### Content-addressed file revision

`FileRevision` contains a fixed-size `FileContentHash` and physical byte
length. The hash algorithm is SHA-256 from exact `sha2 = 0.10.9`; it covers the
complete on-disk byte stream, including a leading BOM. It is not a counter,
timestamp, inode identity, or `DocumentRevision`, and no RustCrypto type is
public.

Hashing physical bytes makes byte-identical rewrites semantically equivalent
and gives load, external-change checks, atomic-save results, and Recovery one
deterministic content identity.

### Explicit save preconditions

Every save chooses an explicit precondition:

- the target must not exist;
- the target must match a previously observed `FileRevision`; or
- the caller explicitly authorizes unconditional replacement.

Blind overwrite is never an implicit default. For an opened file, Workspace
retains the revision returned by load and supplies it to the next save.

The comparison is performed immediately before rename, after the temporary
file is completely written and synced. POSIX/macOS does not provide a
content-hash compare-and-swap rename, so another process can still modify the
target between the final comparison and rename. Step 10 file watching and
conflict UI remain necessary; this API does not claim that race is impossible.

### Atomic save protocol

The blocking writer performs these ordered stages:

1. validate the target and reject symlinks or non-regular existing files;
2. create a hidden, collision-resistant temporary file with `create_new` in
   the target's directory;
3. copy the existing target permissions to the temporary file when present;
4. stream the optional BOM and snapshot chunks without materializing the full
   document;
5. explicitly flush and `sync_all` the temporary file;
6. re-read and validate the selected save precondition;
7. atomically rename the same-directory temporary file over the target; and
8. sync the parent directory.

Every failure before rename removes the temporary file explicitly. If both the
primary operation and cleanup fail, the error carries both failures. A parent
directory sync failure happens after replacement and is therefore reported as
"committed but durability uncertain", including the committed revision; it is
never misreported as an unchanged original.

`File::sync_all` maps to the platform fsync-class primitive. With
`#![forbid(unsafe_code)]`, Step 4D does not call Apple `F_FULLFSYNC`; it does not
claim stronger power-loss behavior than the standard library provides.

### Snapshot and save-point lifecycle

The application save flow is:

```text
DocumentBuffer::snapshot_for_save()
        -> immutable snapshot + exact DocumentSavePoint
background atomic save of that snapshot
        -> AtomicSaveOutcome / FileRevision
DocumentBuffer::acknowledge_saved(the captured point)
```

If editing continues during I/O, acknowledging the older point leaves the
newer state dirty. An active composition blocks snapshot capture. Disk
functions never sample a mutable buffer and never acknowledge a save point.
Every Snapshot carries unforgeable committed/transient provenance. Its
read-only query is public so downstream committed-only boundaries can enforce
the same invariant; file and Recovery writers reject transient marked-text
bytes before touching disk.
There is deliberately no direct current-state `mark_saved` shortcut.

### Recovery store and format

Recovery uses a typed identifier and a store root. The identifier maps to one
fixed hexadecimal filename inside that root, preventing path traversal.
Recovery writes consume a committed `DocumentSnapshot`; they never call
`snapshot_for_save`, mutate Undo/Redo, or mark a document saved.

Version 1 is a hand-written, bounded binary record. It includes:

- magic, format version, and a `RecoveryId` bound to the fixed filename;
- text encoding, BOM, and preferred line ending;
- captured `DocumentRevision`;
- optional source `FileRevision` and original path bytes;
- exact UTF-8 payload length and payload without a file BOM; and
- a SHA-256 integrity checksum.

The payload limit is 64 MiB. Decoding constructs the Rope-backed recovered
buffer while already on the blocking read path and retains no mandatory
contiguous text copy. Conversion into a live document is an O(1) move;
contiguous recovered text is an explicit lazy O(n) cache.

Readers use checked length conversions and reject bad magic, identifier
mismatch, unknown versions or enum values, unsupported flags, truncation,
trailing data, invalid UTF-8, and checksum mismatch. A recovered record is an
explicit candidate; reading it does not write or replace its original path.
Materializing it creates a revision-zero, dirty buffer without an Undo entry.

Recovery replacement uses the same same-directory atomic writer and returns a
typed `RecoveryRevision` for the exact physical record. Cleanup requires that
revision: a newer record returns `Superseded` and is preserved, a missing
record is idempotent, and an actual deletion synchronizes the directory.
Clones of a store serialize operations in process. Independently constructed
handles and other processes are not serialized across the compare/unlink
boundary; Workspace must share one handle per root until cross-process locking
is designed.

## Consequences

- Unmodified UTF-8 files can round-trip byte-for-byte, including BOM, mixed
  line endings, trailing delimiters, spaces, NUL, and Unicode.
- Callers receive typed conflicts instead of accidental external overwrites.
- Save and Recovery APIs are observably blocking and must run off the UI
  thread.
- Streaming snapshot chunks avoids a second full text allocation on save.
- File revision equality is content equality, not filesystem-event identity.
- Recovery corruption fails closed rather than returning partial text.
- An older normal-save completion cannot delete a newer Recovery record when
  operations use clones of the same store handle.
- SHA-256 becomes a normal `umark-document` dependency and therefore requires
  the Rust/Swift FFI F1 regression gate.

## Rejected alternatives

- Lossy UTF-8 decoding was rejected because it destroys original bytes.
- Treating every U+FEFF as a BOM was rejected because only the physical prefix
  has BOM meaning.
- Line-ending normalization and Markdown formatting on save were rejected
  because file I/O is not an editing transaction.
- `DefaultHasher`, mtime, and file size alone were rejected as unstable or
  collision-prone file identities.
- Writing directly to the target was rejected because partial failure can
  truncate the user's only copy.
- Cross-directory temporary files were rejected because rename may cease to
  be atomic or cross a filesystem.
- Silent cleanup or directory-sync failures were rejected because they hide
  the actual persistence state.
- `serde`, `tempfile`, an async runtime, and platform `unsafe` were rejected as
  unnecessary for this bounded first format.
- Returning a recovered document and automatically overwriting its source was
  rejected because recovery must remain an explicit user/workspace decision.
- A 1 GiB first-version payload limit was rejected because full-record
  validation plus Rope construction could create multi-gigabyte peak memory.
- Unconditional Recovery deletion was rejected because an older background
  save could otherwise remove a newer unsaved snapshot.

## Upgrade procedure

1. Treat the SHA-256 algorithm, physical-byte coverage, and Recovery version as
   persisted contracts.
2. Add a new Recovery version rather than reinterpreting version 1 bytes.
3. Keep unknown versions and fields fail-closed until a migration is designed.
4. Re-run byte-identity, external-conflict, permission, cleanup, corruption,
   1 MiB/10 MiB, Workspace, rustdoc, and FFI F1 tests.
5. Update this ADR, the integration guide, dependency inventory, notices, and
   handoff in the same commit.
