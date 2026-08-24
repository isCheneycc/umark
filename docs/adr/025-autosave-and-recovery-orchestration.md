# ADR 025: Autosave and Recovery Orchestration

## Status

Accepted for Step 10B. The independent verification evidence is recorded in
`STEP_10B_HANDOFF.md`.

## Context

Step 10A made real documents editable only behind a cancellable macOS
termination bridge. Manual save already captures an immutable committed
snapshot and exact save point, writes it atomically off the UI thread, and
acknowledges only the accepted candidate. That protects cooperative save and
quit paths, but it does not bound the loss window for crashes, Force Quit,
power loss, or a pathless new document.

The document crate already supplies a versioned, integrity-checked
`RecoveryStore`. Workspace already supplies single-writer save coordination.
Step 10B must orchestrate these pieces without merging their semantics,
inventing paths for Untitled documents, exposing GPUI to Workspace Core, or
putting Markdown text in application state.

The original Step 10B plan named ADR 024. ADR 024 is now the accepted
cancellable-macOS-termination decision created by Step 10A-R, so this decision
uses the next unused number rather than overwriting history.

## Decision

### Executor-neutral policy, renderer-owned timers

`umark-workspace` owns checked Autosave and Recovery intent/ticket state
machines. They know session identity, generation, revision, eligibility, and
completion classification but do not know GPUI or execute timers. `umark-ui`
owns GPUI timer tasks and background job dispatch. Application and macOS
layers provide lifecycle and path boundaries only.

Autosave intents use checked generations that include their captured document
revision. Recovery debounce first uses replaceable per-session renderer tasks;
the one surviving callback captures current committed state and only then
allocates its independent checked Recovery write generation. Canceling or
accepting one channel cannot make work in the other current. Both revalidate
live session, dirty, composition, persistence, and backing state before I/O.

### Exact Autosave reuse

Autosave reuses `DocumentBuffer::snapshot_for_save` and the existing
`DocumentPersistenceSession`; it does not create a shortcut writer. This keeps
`FileRevision`, atomic replacement, conflict detection, single-flight latest
candidate behavior, and exact save-point acknowledgement identical to Cmd-S.

Tab switch and window deactivation are immediate intents. Native termination
has its own higher-authority flow and freezes editors before final durability
work. Modal deactivation cannot start a competing blind write because live
state gates each intent.

### Independent Recovery

Recovery captures only `committed_snapshot`. Its background write never calls
`acknowledge_saved`, never updates the source `FileRevision`, and never writes
the source file. Completion records the exact physical `RecoveryRevision`.
Cleanup after a clean save or explicit discard uses
`remove_if_current_blocking`, so a delayed cleanup cannot unlink a newer
record.

A `Superseded` cleanup result never makes the observed record the caller's own.
The coordinator drops slot ownership; subsequent current cleanup is a no-op
and a subsequent write must pass the missing-slot precondition. This prevents
an older lifecycle from first preserving and then adopting/deleting foreign
Recovery bytes.

Recovery slot identity belongs to one UI document-session lifecycle, not to a
source path. File paths remain lossless record metadata and normal Tab identity.
This prevents a current launch from colliding with an unreviewed prior crash
record for the same source and allows both buffers to coexist during recovery.
A new session writes only to a missing slot; subsequent writes require its exact
accepted `RecoveryRevision`, providing a second fail-closed guard against a
hash collision or an observed competing-process replacement. It is not an
atomic cross-process lock; the existing narrow compare/rename race remains a
documented follow-up.

The Recovery coordinator accepts one physical writer and the latest pending
candidate per session. Foreign, stale, duplicate, or closed-session
completions are observable and state-neutral. Directory discovery returns
valid IDs and per-entry typed diagnostics; a corrupt entry is isolated rather
than aborting recovery of unrelated documents.

### First-class pathless sessions

Tab and persistence state distinguish `File` from `Untitled`. An Untitled tab
has a title and stable Recovery identity but no display path, canonical path,
file revision, or normal save target. It is never represented by a sentinel or
temporary filesystem path.

Cmd-S on Untitled invokes Save As. Successful accepted Save As atomically
promotes the backing kind while retaining the sole document entity, editor,
Preview, history, session identity, active selection, and tab order.

### Application-state versioning

Autosave preferences are added through a new outer application-state version.
The reader explicitly migrates V1 to the new default of enabled/800 ms and
continues to reject unsupported future versions and corrupt payloads. Untitled
content and Recovery data are not serialized into `state.json`.

### Startup and termination

The application supplies the Recovery directory from its macOS system
boundary. The first window appears before background Recovery discovery.
Configuration does not authorize editing by itself. The background scan first
proves the store is a real non-symlink directory that can complete an atomic
write, file sync, rename, guarded removal, and directory sync. Real editors
remain fail-closed until both that probe/scan and native termination
coordination succeed. A top-level validation failure is reported and may be
explicitly retried after the filesystem is repaired; it never leaves an
already editable interval.
Restore creates a dirty session by moving the recovered Rope; it does not
overwrite a source file. Discard is exact-revision guarded, and Later leaves
the record unchanged for the next launch while allowing the remaining launch
candidates to be reviewed. Source presence is also inspected on the background
executor. Recovery format V1 has no wall-clock timestamp, so the UI presents
the captured document revision and a bounded fingerprint derived from the
exact physical record revision instead.

If a timer is consumed while a save, IME composition, or native termination
review owns the session, the renderer schedules a fresh intent once that gate
ends. Closing a tab transfers any exact Recovery cleanup to a detached,
serialized durability lane so removing the UI session cannot race a newer
physical record.

Native termination inserts a Recovery-durability stage before the final
structural-state flush. File-backed documents use normal exact save. Pathless
dirty documents may permit cooperative exit only after the current committed
content has durable Recovery. A failed, conflicted, or durability-uncertain
path-backed Save denies termination; Recovery is not a fallback that converts
that failed Save choice into an allowed exit. Cancellation re-arms ordinary
Recovery protection. Explicit Don't Save removes the selected current Recovery
so discarded edits do not reappear. Any required save, Recovery, or final-state
failure replies NO to AppKit.

Each automatic termination segment has one 30-second deadline identified by
the native request epoch and a checked deadline generation. The pre-choice
settle segment ends before the native alert, so user decision time is not
charged. Save or Don't Save starts one post-choice budget that remains active
through Save/Discard, Recovery, final-state flush, and latest-state retries.
A current timeout replies NO through the existing cancellation path; late
workers and stale timers cannot reply again or cancel a later request.

## Consequences

- Autosave has the same atomicity and conflict semantics as manual save.
- Recovery lowers the crash-loss window without falsely marking content clean.
- Untitled documents are safe without leaking their text into application
  state or inventing a filesystem target.
- Autosave intents and save/Recovery write/cleanup completions have explicit
  stale classifications. Recovery debounce tasks are replaceable, and only a
  surviving callback prepares checked work.
- Recovery directory corruption is diagnosed per entry.
- Recovery root writability and durability are proven on a background worker
  before the editing gate opens; storing a path handle is not sufficient.
- Background I/O remains outside GPUI callbacks.
- Normal quit may take bounded asynchronous work and must remain cancellable.
- If Recovery storage cannot be configured, existing files degrade to
  authoritative-clean read-only sessions rather than failed tabs. Only that
  proven clean mode may skip Recovery during close or native quit.

## Rejected alternatives

- A fake `/Untitled.md` or automatic default file was rejected because it
  violates user intent and can overwrite unrelated data.
- Storing Untitled Markdown in `state.json` was rejected because application
  state is path/preferences-only and not a content-recovery channel.
- Treating Recovery success as a save was rejected because it would erase
  dirty state without updating the source file.
- One shared generation for Autosave and Recovery was rejected because the two
  durability channels have independent work and completion order.
- Running timers or disk I/O in Workspace Core was rejected because that would
  couple renderer-neutral policy to GPUI or an async runtime.
- Swallowing malformed Recovery entries was rejected; tolerant scanning keeps
  typed diagnostics while allowing unrelated valid records to proceed.
- Reusing ADR number 024 was rejected because ADR 024 already records the
  accepted Step 10A-R termination bridge.

## Follow-up

Step 10C adds a content-verified file watcher and explicit external-change
conflict states. Step 10D adds Split without rebuilding document entities.
Step 10E adds filesystem mutations, Finder integration, and relative Markdown
navigation. Any future Recovery format change requires a versioned reader,
bounded migration, corruption tests, and revalidation of the 64 MiB limit.
