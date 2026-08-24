# ADR 026: File Watcher and External-Conflict Policy

## Status

Accepted for Step 10C, subject to the final gate recorded in
`STEP_10C_HANDOFF.md`.

## Context

Step 10A established exact atomic save, dirty state, and a cancellable native
termination guard. Step 10B added Autosave and an independent Crash Recovery
lane. Before Step 10C, Umark detected a concurrent disk change only when an
attempted save failed its `FileRevision` precondition. A clean open document
could remain stale, and a deletion or permission change had no proactive state.

macOS filesystem notifications are intentionally lossy and noisy: one logical
write may produce duplicate events, batches can overflow, paths may be renamed,
and an event does not prove the bytes currently on disk. Umark must observe
external changes without putting I/O on GPUI's thread, suppressing a real edit
as its own save, recreating a deleted file through Autosave, or rebuilding the
sole document entity.

ADR 025 already records Autosave and Recovery. The original plan's watcher ADR
number is therefore advanced to the next unused number, ADR 026, rather than
overwriting accepted history.

## Decision

### Renderer-neutral native watcher

`umark-workspace` owns a renderer-neutral `FileWatchService`, event values,
checked target generation, semantic coordinator, disk-state values, and
`SelfSaveRegistry`. `umark-ui` owns polling, GPUI timers, background executor
dispatch, prompts, and session updates. `umark-document` owns one narrow reload
operation. No Workspace type depends on GPUI or AppKit.

The exact dependency is `notify` 8.2.0 with default features disabled and only
`macos_fsevent`. The service runs on one dedicated, explicitly stoppable
thread. Its callback performs no disk read, hash, UTF-8 decode, or document/UI
mutation and sends only bounded path/event data. Step 10C introduces no Tokio,
async-std, notify-debouncer runtime, or second file-tree scanner.

One complete native configuration contains the recursive Workspace root and
the non-recursive parents required by exact loose-file targets. A new
configuration becomes active only after native installation succeeds. UI
coordination retains the newest desired target set, permits only one submitted
replacement, and separately records the acknowledged active set. Changes
during an in-flight installation are coalesced into the next desired
submission; failure retains intent and enters a controlled observable retry.

Active coverage is a fail-closed prerequisite for editing every Ready real
file. A new load or Save-As destination remains read-only until its current
path is covered. Activation always schedules an immediate exact rescan and
per-session exact probes, because no FSEvents backend replacement can prove an
atomic handoff between old and new registrations. Probe identity includes
watch generation, session, path, and accepted file revision; if a completion
becomes stale across load or Save As, the current identity is probed again.

Events retain their emitting generation; stale root/tab events and foreign
coordinators are rejected. Runtime backend errors invalidate coverage and
schedule reconfiguration. A disconnected status/event channel retires the
runtime, stops and joins it off the UI thread, and starts a checked replacement.

### Observable shutdown ownership

Workspace splits nonblocking shutdown from blocking completion:
`FileWatchService::begin_stop` sends shutdown and returns the unique
`FileWatchStopHandle` that owns the join result. UI retains every handle from a
runtime retirement. The terminal `FileWatchShutdownJob` installs a one-way
shell tombstone and aggregates those handles with the active service; no
retiring native owner is detached or omitted from the final barrier.

The tombstone is committed only after the first accepted current final-state
flush. Cancel or failure before handoff leaves lifecycle `NotStarted`, does not
set the tombstone, and permits the still-owned watcher to continue. After
handoff, the application records `InFlight`, `Completed`, or `Failed` and
requires this exact order:

```text
accepted first current flush
-> background join of every watcher handle
-> unconditional second current flush
-> AppKit Allow
```

Both flushes reject stale/superseded outcomes and recapture the current state.
The second flush is required even after a successful first flush. A join,
flush, or timeout failure after handoff is terminal for this process: editing
and future Quit attempts stay fail-closed. A late join completion is retained
as lifecycle evidence only and cannot generate another AppKit reply.

### Debounce preserves meaning, not identity

The coordinator accepts 100–250 ms and defaults to 150 ms. Duplicate Modify
events for a path coalesce. Create, Remove, and Rename retain stable ordering.
Overflow and ambiguous backend events produce `RescanRequired` rather than
silent loss. Ready events are drained per path dependency, so a noisy path
cannot starve an unrelated path. The coordinator never treats event kind,
event count, time, or mtime as file identity.

### Exact revision is the authority

Every matured event is confirmed on a blocking executor through existence,
regular-file checks, and `FileRevision` (SHA-256 plus physical byte length).
That confirmation produces `InSync`, `ChangedOnDisk`, `DeletedOnDisk`, or
`Inaccessible`.

Successful Umark saves register path, exact resulting revision, accepted save
generation, and a short lifetime. A watcher notification is suppressed as a
self-save only if a fresh physical probe exactly matches that revision within
the window. Time alone never suppresses an event, and evidence is consumed.

### Same-entity clean reload

A clean changed document is loaded off the UI thread and adopted through one
`DocumentPersistenceSession::reload_external_document` transaction. It
validates persistence state, invokes the narrow
`DocumentBuffer::reload_from_loaded_document` boundary, and commits the disk
identity only after success. The existing document allocation and GPUI entity
remain; text/metadata replace atomically, revision advances, document identity
changes, Undo/Redo clear, a clean save point is established, and the exact
loaded `FileRevision` is returned. Active composition is rejected before any
mutation; reload starts only after composition ends, and the newly accepted
document lifecycle has no composition. Selection is projected to a valid
UTF-8 boundary while retaining direction and bias.

Source Editor, Preview, tab, and Recovery session entities remain stable.
Identity-bound editor caches and analysis state reset, then a new committed
parse repopulates Preview and Outline. Active composition or a save defers
reload, preventing transient input or a late writer from crossing lifecycles.
A reload failure retains the unresolved external state and resumes an exact
probe instead of declaring the document synchronized.

### Conflict is explicit and fail-closed

Dirty external changes do not reload. They mark an unresolved external state,
pause Autosave, preserve committed Recovery, and block ordinary save. Reload
from Disk explicitly discards local changes; Keep Local retains conflict
without writing; Save As leaves the original untouched; Cancel changes
nothing. An optional Overwrite requires an explicit separate action and second
confirmation. Autosave cannot overwrite a conflict.

Deletion is also explicit. Autosave cannot recreate a missing file. Recreate,
Save As, or guarded Close require user choice. Inaccessible paths block both
save and reload until a later successful probe.

Undo reaching the clean save point does not erase an already observed external
state. If no composition, save, prompt, or reload is active, Autosave is
canceled and the session follows the same exact probe and single
reload/conflict-prompt lane. Otherwise reconciliation is deferred, preventing
competing prompts or reloads.

### Rename is deletion plus discovery

Step 10C does not infer identity from inode or ambiguous FSEvents rename
records. An external move makes the old path deleted; a normal Workspace scan
may discover the new path independently. Step 10E can update paths exactly for
Umark-controlled Rename/Move operations.

## Consequences

- Clean sessions reflect confirmed external bytes without replacing their
  document/editor/Preview entities.
- Dirty content cannot be silently discarded or overwrite external changes.
- Same-mtime changes remain detectable because hash and length are decisive.
- Watcher callback work stays bounded and UI-thread file I/O remains absent.
- A native reconfiguration failure keeps desired intent and remains observable;
  only paths covered by the acknowledged active set stay editable.
- Backend failure or channel loss cannot silently leave real files writable;
  affected sessions fail closed while reconfiguration or runtime restart runs.
- Successful reconfiguration triggers exact reconciliation of the handoff
  interval.
- Normal application shutdown accepts a current flush, joins every active or
  retiring watcher on a background executor, accepts a second current flush,
  and only then allows AppKit termination.
- Cancellation before the one-way watcher handoff leaves the runtime intact;
  failure or timeout after handoff is permanently fail-closed for the process.
- External rename tracking is conservative rather than inode-aware.
- Tree refresh still uses the existing ignore-aware Workspace scanner.

## Rejected alternatives

- **Treat each Modify as truth:** rejected because FSEvents is noisy and can
  report intermediate or already superseded events.
- **Suppress events for a time window only:** rejected because an external
  writer can change the same path immediately after Umark saves.
- **Use mtime as identity:** rejected because timestamp granularity and manual
  preservation can hide byte changes.
- **Reload by constructing a second document entity:** rejected because it
  breaks the sole-buffer invariant and loses editor/Preview/session identity.
- **Run hashing/loading in the callback or GPUI foreground:** rejected because
  large files would block native or render event loops.
- **Use Tokio or an async debouncer:** rejected because one controlled watcher
  thread plus existing GPUI background execution is sufficient.
- **Maintain a second incremental tree index:** rejected because it would
  diverge from Step 8's ignore, symlink, ordering, and limit policy.
- **Detach or forget a retiring watcher:** rejected because termination could
  allow AppKit exit without observing that native owner thread's join result.
- **Flush only before watcher join:** rejected because structural state may be
  superseded while the blocking barrier runs; a second current proof is
  mandatory.
- **Treat a late successful join as recovery from timeout:** rejected because
  AppKit was already denied and native reply is single-shot; the one-way
  tombstone cannot safely recreate external-change protection in-process.
- **Auto-recreate a deleted file:** rejected because Autosave must not reverse
  an external deletion without user intent.
- **Infer an external move by inode:** rejected for v0.1 because replacement,
  cross-volume moves, and backend ambiguity cannot provide a portable identity
  guarantee.

## Follow-up

Step 10D adds Split while retaining the same document, editor, Preview, and
analysis entities. Step 10E adds controlled file operations and must update
session paths, self-save evidence, and native watch targets atomically with
those operations. A future watcher upgrade must revalidate native feature
selection, overflow behavior, generation rejection, exact-hash suppression,
shutdown, 10 MiB reload, and the complete FFI F1 link path.
