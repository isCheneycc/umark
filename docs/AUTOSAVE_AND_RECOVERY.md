# Autosave and Crash Recovery

This document defines Umark's Step 10B durability policy. It complements the
manual-save contract in `FILE_EDITING_AND_MANUAL_SAVE.md` and the binary
Recovery format in `FILE_IO_AND_RECOVERY.md`; it does not replace either one.

## Separate durability channels

Umark deliberately treats a normal file save and a Recovery write as different
operations:

```text
committed DocumentBuffer change
        +----------------------------+
        |                            |
        v                            v
path-backed Autosave             Recovery snapshot
source file replacement          application support storage
acknowledges exact save point     never acknowledges the document
```

The source file is changed only by the existing atomic-save pipeline and its
`FileRevision` precondition. Recovery writes an immutable committed snapshot to
the application-support Recovery store. A Recovery success never marks a
document clean and never changes its source file.

## Autosave preferences

Autosave is enabled by default with an 800 ms debounce. Accepted delays are
bounded to 200 through 5,000 ms. Values outside that range are rejected instead
of silently clamped.

Step 10B Settings exposes the persisted enable/disable toggle but no delay
editor. New and migrated state defaults to 800 ms; valid persisted delays in
the 200–5,000 ms range are honored.

The preference is part of the versioned application-state schema. Older state
is migrated with the default preference. State JSON still contains only
preferences and paths; Markdown text, Recovery payloads, Undo history, and
clipboard data have no fields in it.

## Scheduling and validation

Autosave allocates an independent checked generation and captures the document
revision for every scheduled intent. Recovery first replaces the per-session
650 ms UI task; when that surviving task fires, it captures the then-current
committed snapshot and allocates a separate checked Recovery write generation.
The Recovery coordinator's generation then protects queued and physical work.
Both channels re-read authoritative session state, so a cancelled timer or
obsolete write cannot save or replace a newer document state.

Autosave runs only when all of the following remain true:

- the tab is still open and Ready;
- Autosave is enabled;
- the document is dirty;
- there is no active IME composition;
- the session has a real file target;
- no unresolved conflict or durability-uncertain state exists; and
- native termination is not concurrently reviewing the same lifecycle.

Tab switching and window deactivation request an immediate eligible save.
Cmd-S remains an explicit save. The existing save coordinator single-flights
physical writes and retains at most the newest pending candidate, so these
triggers cannot create parallel writers for one file.

Untitled documents have no file target. Autosave therefore never invents a
path or writes an arbitrary `.md` file for them; Cmd-S opens Save As.

When a native termination review is cancelled, or an IME composition ends,
eligible dirty sessions receive fresh Autosave and Recovery intents. A timer
consumed while saving, composing, or reviewing termination is therefore not
mistaken for completed durability work.

## Recovery scheduling

Dirty committed content is captured with `DocumentBuffer::committed_snapshot`
after a 650 ms debounce. Transient marked text is excluded. Recovery jobs use
their own checked generation and latest-wins coordination, independent of the
normal save generation.

Every Ready document session receives a stable, collision-resistant Recovery
identity for its lifecycle, including path-backed sessions. Source paths remain
record metadata and Tab-deduplication identity; they are not Recovery slot
identity. This prevents a newly opened session from overwriting an unreviewed
crash record for the same source, and also permits an isolated recovered buffer
to coexist with a currently open file. Records retain source path and physical
source revision when present, document metadata, captured document revision,
and UTF-8 content.

Coordinator writes are also revision-checked at the storage boundary. A fresh
slot must be missing, while a session replacing its own record must present the
exact accepted `RecoveryRevision`. An identifier collision, stale launch
record, or competing-process write observed before the final check therefore
fails visibly before rename. This is not a cross-process lock; the documented
narrow compare/rename race still requires future multi-process coordination.

A successful clean file save may remove Recovery only with the exact
`RecoveryRevision` returned by the accepted Recovery write. If a newer
Recovery replaced it, guarded removal preserves the newer record. Recovery
write failure is observable, leaves the document dirty, and never falls back
to pretending the content is protected.

Seeing a superseding record does not transfer ownership to the losing
coordinator. It drops its owned revision, cannot schedule another current-record
cleanup, and a later write must satisfy the missing-slot precondition. Thus the
first successful guard cannot be undermined by a later cleanup or overwrite.

If a write fails before committing while an exact cleanup is already queued,
the cleanup resolves explicitly as “no owned record.” The write failure remains
in diagnostic logs, but it cannot strand a closing tab or turn an otherwise
successful Don't Save into a false terminal Recovery failure.

## Untitled documents

Untitled tabs are first-class pathless sessions. They use the existing sole
`Entity<DocumentBuffer>` shared by Source Editor and Preview and are numbered
`Untitled`, `Untitled 2`, and so on with checked allocation. They are omitted
from path-only application state; their unsaved content is protected only by
Recovery.

New Document (`Cmd-N`) creates that single shared entity with empty, initially
clean text. The same session switches between Source and Preview without
rebuilding the document.

Save As promotes a pathless session to a file-backed session only after the
atomic write succeeds and the completion is accepted. The document, editor,
Preview, history, tab order, and process-local session identity are retained.

## Startup recovery

The first window is shown before Recovery disk I/O begins. Listing and decoding
run on a background executor. Directory scanning returns valid candidates plus
typed diagnostics, so one malformed or corrupt entry cannot hide other valid
records.

The store root is resolved by the macOS application boundary as
`~/Library/Application Support/Umark/Recovery`; the UI never constructs that
system path and never performs blocking scan I/O on its foreground/render
path. It dispatches the renderer-neutral scan job to GPUI's background
executor. Before the scan can authorize editing, that job creates or validates
a real non-symlink directory and completes a reserved same-directory atomic
write, file sync, rename, removal, and directory sync probe. The native
termination coordinator may authorize the gate earlier, but every real editor
remains read-only until this probe and the top-level scan both succeed.

A top-level validation failure is observable, returns the gate to a retryable
failed state, and keeps existing sessions read-only. A later explicit scan may
retry after the filesystem problem is repaired; Umark never treats a
configured path alone as proof that crash Recovery is available.

If that system boundary cannot configure Recovery, existing files still load
as Ready read-only sessions so Preview, selection, Copy, Find, and clean close
remain usable. New documents, mutation, and Save stay fail-closed. A native
quit may bypass Recovery only after the UI proves every such unregistered
Ready session is file-backed, authoritative-clean, and still in that read-only
mode; any inconsistent or dirty state denies termination.

The Recovery surface displays bounded metadata, never document text. A user
may:

- **Restore**: move the recovered Rope into a new dirty document session without
  overwriting the source file;
- **Discard**: remove only the exact record revision selected by the user; or
- **Later**: defer that item until the next launch while leaving its record
  intact. Other valid items in the same launch remain reviewable.

Source presence is probed on the background executor, never while rendering
the prompt. The first Recovery record format has no wall-clock timestamp, so
the surface reports its captured document revision and a bounded fingerprint
derived from the exact physical record revision rather than inventing a time.
A future timestamp would require a versioned Recovery-format extension.

A restored path-backed document retains its recorded `FileRevision` as the
next save precondition. A missing or changed source therefore cannot be
silently recreated or overwritten. An Untitled record restores as a pathless
Untitled tab.

## Normal termination

The native cancellable termination coordinator remains the authority. Before
it replies YES to AppKit, it ensures:

1. eligible path-backed dirty documents finish their exact normal save;
2. Untitled or otherwise unsaved content that is being preserved has a current
   durable Recovery record;
3. an explicit Don't Save cannot later resurrect discarded content;
4. the newest structural application state is flushed last.

Noninteractive work is bounded by a request-epoch and generation-qualified
30-second deadline. The pre-choice settling segment is disarmed while the
native alert awaits the user. A post-choice deadline then spans Save/Discard,
Recovery, and final-state flush without resetting between phases or retries.
Timeout denies termination once, resumes the application, and makes old timers
and late completions stale.

Failure, conflict, stale identity, or inability to make required Recovery
durable denies termination. Force Quit, `SIGKILL`, power loss during an
unflushed debounce, and process corruption cannot be made cancellable; the
Recovery channel reduces their data-loss window but does not claim impossible
guarantees.

## Scope boundary

Step 10B adds no file watcher, external-change reload, deliberate conflict
overwrite, Split layout, file mutation commands, broader Finder integration,
or relative Markdown-link navigation. It does not change the Shell's existing
basic Reveal in Finder action. The remaining lifecycle work belongs to Steps
10C through 10E.
