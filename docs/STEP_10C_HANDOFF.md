# Step 10C Handoff: File Watching and External-Change Conflicts

## Status and commit lookup

The immutable Step 10C baseline is:

```text
f878cb2cb904f2194a7dc5358d51395601600dff
feat(workspace): add autosave and crash recovery
```

After the independent Step 10C commit is created, obtain its completion SHA
with:

```bash
git rev-parse HEAD^0
```

Required subject:

```text
feat(workspace): add file watching and conflict handling
```

This handoff is committed with Step 10C. Resolve the immutable completion SHA
after checkout with `git rev-parse HEAD^0`; verify the required subject shown
above before using that value.

ADR 025 is already the accepted Autosave/Recovery decision. The watcher and
conflict decision therefore uses the next unused number, ADR 026.

## Delivered architecture

### Native service and generation boundary

`umark-workspace` provides `FileWatchService`, `FileWatchEvent`,
`NormalizedFileEvent`, `FileWatchGeneration`, `FileWatchCoordinator`, and
`SelfSaveRegistry` without depending on GPUI or AppKit. The service owns
`notify` on one dedicated, named, explicitly stoppable thread. Its callback
sends only bounded path/event data; disk metadata, hashing, UTF-8 loading, and
document work run later on a background executor.

Complete configurations combine one recursive Workspace root with exact loose
files whose parents are watched non-recursively. Native activation is
two-phase: the UI retains the newest desired targets, permits at most one
submitted replacement, and keeps the last acknowledged active targets
separate. The service installs that one replacement, and only its matching
success status makes the generation current. Changes received in flight are
coalesced into the next desired submission. Installation failure remains
observable, retains desired intent, and schedules a controlled retry rather
than spinning. Old-root, closed-tab, stale, duplicate, and foreign work cannot
update a newer session.

Active native coverage is part of the compound editing gate. Ready real files
outside the active target set remain fail-closed read-only, including a newly
loaded file and a Save-As-retargeted session. Existing covered sessions stay
eligible while an unrelated replacement is pending. Coverage restoration
re-evaluates the complete native-termination/Recovery/watcher gate rather than
blindly enabling editing.

Every successful native activation schedules an immediate generation-scoped
`RescanRequired`. This is mandatory reconciliation for the non-atomic backend
handoff: the established Workspace scanner refreshes structure and every live
session receives a fresh exact probe.

Every newly Ready load also receives an exact probe. Save As clears obsolete
probe/deferred state, submits the new target intent, and cannot regain writable
mode before active coverage includes the destination. Probe acceptance binds
watch generation, session, canonical path, and accepted `FileRevision`; if a
completion is stale because path/revision changed, the current identity is
probed again instead of dropping reconciliation.

A runtime backend error clears trusted active coverage, exposes a bounded
diagnostic, fail-closes affected files, and schedules reconfiguration. A
status/event channel disconnect retires the runtime entirely: polling stops,
the old service is moved to a background stop/join job, and a
generation-checked restart is scheduled. No worker join or disk probe runs on
the GPUI foreground thread. Each poll drains configuration statuses before
events, ensuring a newly installed generation is activated before its first
event can enter classification.

The event queue is bounded and overflow becomes explicit `RescanRequired`
evidence. Default semantic debounce is 150 ms within the accepted 100–250 ms
range. Duplicate Modify events coalesce; Create/Remove/Rename ordering remains
stable, while a noisy path cannot starve an already-ready unrelated path.

### Exact disk and self-save classification

Every semantic event is confirmed through a background physical probe. The
result is `InSync`, `ChangedOnDisk { revision }`, `DeletedOnDisk`, or
`Inaccessible`. `FileRevision` remains the exact SHA-256 plus physical byte
length authority; backend kind and mtime are not identities.

Accepted manual/automatic saves register path, resulting revision, save
generation, and a short evidence window. Umark suppresses a watcher event only
when a fresh probe exactly matches that revision. A same-window hash mismatch
is an external change. Closing or retargeting a session removes its evidence.

### Same-entity reload and derived state

`DocumentPersistenceSession::reload_external_document` is the only public
commit boundary. It validates session/save invariants, calls the narrow
`DocumentBuffer::reload_from_loaded_document` operation, and commits the disk
identity only after success. The document operation atomically adopts loaded
text and metadata, advances revision once, changes process-local document
identity, and refuses to start while composition is active. Once composition
has ended, an accepted reload begins a new lifecycle with no composition,
clears Undo/Redo, creates a clean save point, and returns exact disk revision
plus a direction/bias-preserving selection suggestion clamped to a valid
UTF-8 boundary.

Clean external reload retains the existing `Entity<DocumentBuffer>`, Source
Editor entity, Native Preview entity, tab, and Recovery identity. The editor
resets identity-bound syntax/search state; analysis reparses the new committed
snapshot and updates Preview/Outline. No second Rope or user Undo edit is
created. A 10 MiB fixture covers the reload boundary.

### Dirty, deleted, and inaccessible policy

A dirty changed file enters unresolved conflict. Autosave pauses, ordinary
Save stays fail-closed, and Recovery retains committed local content. Reload
from Disk, Keep Local, Save As, and Cancel have explicit, non-overlapping
effects. Any Overwrite operation is separate, deliberately confirmed, and is
never used by Autosave.

A missing file cannot be recreated automatically. Clean and dirty variants
offer explicit Recreate/Save As/Close/Cancel behavior, with the ordinary dirty
guard where required. Inaccessible paths remain blocked and diagnostic until a
new exact probe succeeds.

Undo returning a dirty session to its clean save point does not erase a pending
external state. When no composition, save, prompt, or reload is active,
Autosave is canceled and the session uses the same exact probe -> clean reload
or single conflict-prompt channel. Otherwise reconciliation is deferred. A
reload failure likewise keeps the state unresolved and resumes an exact probe;
an explicit choice returns to that one prompt lane when coverage is available.

External rename/move is intentionally not inode-tracked in v0.1: the old path
becomes deleted and the destination may appear through the normal Workspace
scan. Step 10E owns exact updates for Umark-initiated file operations.

Revision probes enforce the 64 MiB cap in the read loop of the same opened
handle, closing the metadata/hash replacement race.

Workspace exposes observable stop ownership: `FileWatchService::begin_stop`
sends shutdown and yields the unique `FileWatchStopHandle`. UI retains those
handles for failed-runtime retirements. Its terminal shutdown handoff sets a
one-way tombstone, disables all watcher recreation/polling/generation work, and
aggregates both the active service and every still-owned retirement handle into
one background `FileWatchShutdownJob`. No native owner is detached.

The application coordinator records watcher shutdown as `NotStarted`,
`InFlight`, `Completed`, or `Failed`. Cancel or a failure before handoff does
not set the tombstone. Normal termination uses this strict sequence:

```text
accepted current final application-state flush
-> one-way watcher handoff
-> background stop/join of every active and retiring watcher
-> unconditional second current final application-state flush
-> AppKit Allow
```

The second flush is required even after a successful first flush. Superseded
outcomes recapture current state. A stop/join, flush, or timeout failure after
handoff denies termination and permanently fail-closes real-file editing and
subsequent Quit attempts for that process. A late completion can update the
stored lifecycle result but cannot reply to AppKit a second time.

## Dependency audit

Step 10C adds one exact direct dependency to `umark-workspace`:

```toml
notify = { version = "=8.2.0", default-features = false, features = ["macos_fsevent"] }
```

The selected macOS path is `notify 8.2.0 -> fsevent-sys 4.1.0`, with
`notify-types 2.1.0` and already present common support packages. There is no
Tokio, async-std, notify-debouncer runtime, second GPUI source, or second
Workspace scanner. The 15-package internal Umark dependency graph is unchanged.

## Files

Step 10C is expected to include the following owned implementation and
documentation areas; use the final commit to obtain the exact file list:

```bash
git diff-tree --no-commit-id --name-only -r HEAD^0
```

- `crates/umark-workspace/src/file_watch.rs` and persistence integration;
- `crates/umark-document` narrow loaded-document reload boundary;
- `crates/umark-source-editor` post-reload cache/selection synchronization;
- `crates/umark-ui` watcher scheduling, same-entity reload, and conflict UI;
- `apps/umark-app/src/termination.rs` aggregate watcher barrier and two-stage
  final flush lifecycle;
- exact Cargo dependency/lock updates;
- `docs/FILE_WATCHING_AND_CONFLICTS.md`;
- `docs/adr/026-file-watcher-and-conflict-policy.md`; and
- this handoff plus dependency/status/Workspace UI/notices updates.

## Verification

All release-sensitive commands must use official rustup Rust 1.97.1 with
`MACOSX_DEPLOYMENT_TARGET=14.0` and the active macOS SDK.

| Check | Result |
|---|---|
| Baseline | `f878cb2cb904f2194a7dc5358d51395601600dff` |
| Completion commit | This handoff's commit; resolve with `git rev-parse HEAD^0` |
| Locked GPUI and single-source check | Passed; component/base `5e5a1a3`, Zed GPUI `e0931d5` |
| 15-package internal dependency graph | Passed; unchanged |
| `cargo tree -p umark-workspace --locked` | Passed; Notify `8.2.0`, `macos_fsevent`, no Tokio/async runtime |
| Workspace check and Rustfmt | Passed |
| Workspace all-target Clippy with `-D warnings` | Passed |
| `umark-document` tests | 107 passed |
| `umark-workspace` tests | 119 passed |
| `umark-ui` tests | 140 passed |
| `umark-app` tests | 50 passed |
| Full Workspace | 731 unit tests plus 1 doctest passed |
| Warning-denied Rustdoc | Passed for Document, Workspace, and UI |
| 10 MiB external reload | Passed without rebuilding the document entity |
| `git diff --check` | Passed |
| FFI | Exactly `F1` |
| Rust staticlib | `target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a`, arm64 |
| Swift Probe | `/tmp/umark-ffi-spike`, arm64, platform macOS, minos 14.0 |

Provisional targeted runs during the shutdown-root-cause repair reached 119
`umark-workspace`, 140 `umark-ui`, and 50 `umark-app` tests. These are not the
final acceptance counts; the table remains intentionally placeholder-backed
until the complete official-rustup gate finishes.

The test evidence must cover native service start/stop, desired/submitted/active
single-flight reconfiguration, controlled retry and runtime restart, fail-
closed coverage, debounce and duplicate events, stale/root-switch/closed-tab
rejection, new-load and Save-As handoff reconciliation, exact self-save
suppression, same-mtime different-content classification, clean same-entity
reload, dirty conflict, Undo-to-clean reconciliation, composition deferral,
reload-failure re-probe, Autosave pause, Reload/Keep Local/Save As/Overwrite/
Cancel policy, deleted clean/dirty and recreate, inaccessible paths, Recovery
retention, observable active-plus-retirement ownership, pre-handoff Cancel,
terminal tombstone, all-handle background join, first/second current flushes,
timeout/failure permanence, late-completion no-second-reply behavior, no
UI-thread I/O, and the 10 MiB path.

## Manual validation

Current status: **Needs user manual verification (pending)**.

Use only an automatically generated temporary Workspace. Verify a clean
external edit reloads, a dirty external edit presents one conflict, each
choice has the documented effect, deletion never triggers automatic recreate,
same-file Umark saves do not cause reload/conflict, Preview/Outline refresh,
and normal close exits 0. Never describe Ctrl-C as a normal-close pass.

## Known limits and next step

- External Rename/Move is not tracked by inode; the old path is deleted and a
  normal scan may discover the destination.
- The file tree still uses the established scanner; watcher events trigger
  generation-checked refresh rather than maintaining a second index.
- File associations, packaging, and multi-process filesystem locking are not
  added.
- Split is not part of Step 10C.
- New File/Folder, Umark Rename/Move/Trash, full Finder integration, and
  relative Markdown navigation remain Step 10E.
- Any visual/native flow not exercised remains explicitly manual-pending.

After the final Step 10C gate and independent commit, continue automatically to
Step 10D. Do not enter Step 10E before Step 10D has its own accepted commit.
