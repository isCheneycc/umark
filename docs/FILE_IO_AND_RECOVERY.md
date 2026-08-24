# File I/O and Recovery

This document defines Umark's Step 4D disk boundary. The authoritative text
model remains `DocumentBuffer`; file I/O decodes or encodes committed bytes but
does not create a second editing model.

## Blocking execution boundary

Every file and Recovery function whose name ends in `_blocking` performs disk
I/O. Call it from a background executor, never from GPUI's UI thread. The
document crate deliberately owns no async runtime and does not hide blocking
work behind an apparently asynchronous wrapper.

The application is responsible for moving immutable values across the task
boundary and for delivering typed results back to the document owner.

The v0.1 loader and saver accept at most 64 MiB of physical file bytes,
including a BOM. Recovery accepts at most 64 MiB of UTF-8 payload. These
explicit bounds keep full-record validation and Rope construction from
creating unbounded memory pressure while leaving substantial headroom above
the 10 MiB correctness fixture. Raising either limit requires a reviewed
streaming decode/import design rather than a constant-only change.

## Loading a UTF-8 document

`load_utf8_file_blocking` reads a regular file, computes its physical-byte
`FileRevision`, handles a leading UTF-8 BOM, validates the remaining bytes, and
returns a `LoadedDocument` containing a new `DocumentBuffer` plus the observed
file revision.

Only the exact three-byte prefix `EF BB BF` is a BOM. It is removed before text
enters the Rope and represented as `Utf8Bom::Present`. A U+FEFF anywhere else
remains text. Invalid UTF-8 fails with its exact source-byte boundary; no
replacement character or platform encoding is attempted. That error is the
extension point for a future explicit encoding selector.

Loading never:

- normalizes LF, CRLF, standalone CR, or mixed line endings;
- adds or removes a final line ending;
- trims spaces;
- formats Markdown; or
- removes embedded NUL or Unicode content.

Preferred line ending is metadata for future insertions. CRLF is counted as
one delimiter. The most frequent CRLF/LF/CR delimiter wins; equal counts use
the first delimiter encountered, and text without a delimiter defaults to LF.

## File revision

`FileContentHash` is Umark's fixed-size SHA-256 value. `FileRevision` combines
that hash with the exact physical byte length. Hash input includes a leading
BOM, so BOM-present and BOM-absent files containing the same text have distinct
file revisions.

File revisions are content observations, not monotonic counters. They do not
contain a modified timestamp and are unrelated to `DocumentRevision`. Use
`read_file_revision_blocking` to observe the current regular file without
decoding it.

## Capturing and saving

Capture committed bytes and their dirty-state candidate together:

```rust
let (snapshot, save_candidate) = document.snapshot_for_save()?;
```

Move the immutable snapshot and the last observed `FileRevision` to a
background worker. Call `save_snapshot_atomic_blocking` with an explicit
`SavePrecondition`:

- `Missing` for creation that must not overwrite anything;
- `Unmodified(revision)` for an opened file; or
- `Any` only for a deliberate unconditional replacement such as confirmed
  Save As behavior.

On success, retain the `FileRevision` returned by `AtomicSaveOutcome`, then
acknowledge the exact captured candidate on the document owner:

```rust
document.acknowledge_saved(&save_candidate)?;
```

There is no `mark_saved()` shortcut because sampling the newer current state
after background I/O could incorrectly mark unsaved edits clean. If edits
occurred while the snapshot was written, acknowledging the old candidate
correctly leaves those edits dirty.

Persistence also validates Snapshot provenance. The provenance field cannot
be forged; a read-only public query now lets other committed-only boundaries,
including the Markdown Parse Service, enforce the same rule. A general
`snapshot()` captured during input-method composition is rejected before any
filesystem action even if a caller bypasses the preferred capture method.

## Atomic replacement stages

The writer creates its temporary file in the destination directory with
`create_new`, copies existing permissions when possible, streams the BOM and
snapshot chunks, flushes, calls `sync_all`, verifies the precondition, renames
over the destination, and syncs the parent directory.

Before rename, the original target is untouched. Every failure explicitly
removes the temporary file; a cleanup failure is reported together with the
primary failure. After rename, a directory-sync failure is different: the new
bytes are already visible, but their crash durability is uncertain. The error
reports that committed state rather than claiming the original remains.

Same-directory rename gives atomic visibility on the supported macOS target.
The final hash comparison is not a filesystem compare-and-swap: another
process can still write between comparison and rename. File watching and the
Step 10 conflict UI remain required.

## Recovery lifecycle

Recovery is independent from a normal save:

Before an application enables mutation, `RecoveryStore::probe_writable_blocking`
must run on a background worker. It creates or validates a real non-symlink
store directory, then proves same-directory atomic write, file sync, rename,
guarded removal, and directory sync. The reserved probe is not a Recovery
record and success leaves no file behind. A configured path or read-only
listing alone is not durability evidence.

1. request `DocumentBuffer::committed_snapshot()` so marked input text is
   rejected without closing an edit group;
2. write that immutable snapshot to a `RecoveryStore` from a background task
   and retain the returned `RecoveryRevision`;
3. do not acknowledge a document save point;
4. after a durable normal file save, call `remove_if_current_blocking` with
   that exact Recovery revision;
5. on launch, list and read candidates, then let the application session layer
   decide what to show or restore.

Launch uses the tolerant listing API. A root-level failure remains a returned
error, while a malformed recovery-like filename, non-regular child, or
entry-local inspection failure is retained as a typed diagnostic beside the
valid IDs. One damaged record therefore cannot hide unrelated recoverable
documents, and no diagnostic is silently swallowed.

A `RecoveryId` maps to one fixed hexadecimal filename within the configured
store root, so document keys cannot perform path traversal. Recovery writes use
the same same-directory atomic replacement protocol. Cleanup removes only the
expected physical record. If a newer snapshot replaced it while an older file
save was in flight, cleanup returns `Superseded` and preserves the newer
Recovery bytes. Missing cleanup is idempotent. Clones of one `RecoveryStore`
serialize operations with a shared in-process lock.

The coordinator-facing write is conditional as well: a new lifecycle slot
must be missing and replacement of an owned slot requires its exact current
`RecoveryRevision`. The unconditional primitive is reserved for deliberate
format tooling and tests, not normal UI-session writes.

Recovery format V1 stores captured document revision and exact physical record
identity, but no wall-clock timestamp. The Step 10B recovery surface reports
the captured revision plus a bounded fingerprint derived from the exact
physical record revision; adding time metadata requires a future versioned
format change rather than inferring it from mutable filesystem times.

The revision check and unlink are serialized only for clones of the same
store handle. Independently constructed handles and other processes can still
race between comparison and unlink. The application/session durability runtime
must create one `RecoveryStore` per Recovery root and share clones with its
renderer-neutral Workspace coordinators; cross-process locking is a later
coordination feature.

## Recovery format version 1

The binary record carries magic and version, an embedded `RecoveryId` bound to
the fixed filename, document metadata, captured `DocumentRevision`, optional
source file revision and original path bytes, exact UTF-8 payload length,
payload without a BOM, and a SHA-256 integrity checksum. Length conversions
are checked and bounded.

The reader rejects:

- incorrect magic or unknown version;
- unsupported flags or metadata enum values;
- truncated fields or payload;
- over-limit lengths;
- invalid UTF-8;
- checksum mismatch; and
- trailing bytes.

Reading produces a `RecoveredDocument` candidate and constructs its private
Rope-backed, revision-zero, dirty buffer on the blocking path. It does not
write the original path or mark the source saved. `into_document()` moves that
buffer without another full-document copy. `len_bytes()` and `chunks()` avoid
materialization; the first `text()` call explicitly allocates and caches one
contiguous O(n) `String`, so large-candidate callers should invoke it only on a
background worker. The caller must make restoration an explicit application
session action.

## Error observability

Typed errors retain the operation stage and affected path. External changes,
non-regular files, symlinks, strict decoding failures, temporary-name
exhaustion, primary-plus-cleanup failures, post-rename durability uncertainty,
oversized physical files or Recovery payloads, superseded Recovery cleanup,
transient Snapshot provenance, and Recovery format corruption are
distinguishable. Callers should log the complete error chain and present
destructive conflicts instead of retrying with unconditional replacement.

## Scope boundary

Step 4D provides the blocking primitives and format contract. Step 10B adds
renderer-neutral Autosave/Recovery intent coordination plus GPUI-side
background scheduling and explicit Restore/Discard/Later policy, without
changing the binary record format. File watchers, coordinated multi-process
locking, external-change conflict UI, encoding conversion, and Apple
`F_FULLFSYNC` remain later Workspace, platform, and release work.
