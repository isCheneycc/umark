# ADR 023: Manual Save and Dirty Session Coordination

## Status

Accepted. The independent Step 10A verification gate is recorded in
`docs/STEP_10A_HANDOFF.md`.

## Context

Step 4C made dirty identity branch-specific and paired each immutable save
snapshot with an unforgeable `DocumentSavePoint`. Step 4D supplied strict
UTF-8 loading, physical-byte `FileRevision`, explicit save preconditions, and
same-directory atomic replacement. Step 8B then opened real files into one
`Entity<DocumentBuffer>` per UI session but deliberately kept them read-only.
Step 9C added native Preview and Outline over the same document lifecycle.

Enabling editing is safe only if Workspace coordinates these existing
contracts without sampling mutable text, blocking GPUI, silently overwriting a
changed disk file, or marking a newer edit clean when an older background save
finishes.

## Decision

### One document authority

Each real tab keeps its existing sole `Entity<DocumentBuffer>`. Its formal
Source Editor, Undo/Redo, parse scheduling, Preview, Outline, dirty state, and
save capture all refer to that entity. Neither Workspace nor UI stores a
second Rope or synchronized full-document `String`.

The Source Editor becomes editable only after loading and persistence-session
initialization are both Ready. Preview stays read-only, but its Cmd-S action
saves the same underlying document.

### Renderer-neutral persistence coordination

`umark-workspace` owns a `DocumentPersistenceSession` plus checked save
generations, tickets, prepared jobs, completions, and classifications. The
coordinator contains paths, file revisions, lifecycle identity, and state but
no GPUI entity or Markdown payload.

A prepared job owns an immutable `DocumentSnapshot`, its exact save candidate,
the target, and an explicit precondition. The caller moves the job to a
background executor and returns its completion to the coordinator. Only the
matching live session and generation may update state. Foreign, stale,
duplicate, or closed-session completions are state-neutral.

One session runs at most one physical writer. A save requested while one is in
flight records latest intent; it does not race two atomic replacements.
Generations use checked arithmetic and never wrap.

### Exact-candidate save acknowledgement

Manual save is fixed as:

```text
snapshot_for_save
    -> prepare generation-qualified job
    -> background save_snapshot_atomic_blocking
    -> classify completion
    -> on ordinary success, acknowledge the captured candidate
    -> install the returned physical FileRevision
```

The document is never acknowledged from its current revision or a newly
sampled save point. If later edits exist, acknowledging the written candidate
leaves them dirty. Active composition fails snapshot capture before any disk
work, so marked input cannot be persisted.

### External-revision precondition

An opened file saves with
`SavePrecondition::Unmodified(last_observed_revision)`. A mismatch never falls
back to unconditional replacement. It produces Conflict, keeps the document
dirty, and offers Reload from Disk, Keep Local, Save As, and Cancel. Keep Local
grants no overwrite authority in Step 10A.

Save As obtains a path through the locked GPUI public system panel and changes
session path/title/revision/persisted identity only after the new target is
successfully written and its completion is accepted. Failure or cancellation
leaves the old session identity untouched.

### Post-rename durability uncertainty

`CommittedButDirectorySyncFailed` means the target already contains the new
bytes and the error carries their revision, although a crash may lose the
directory-entry update. Workspace records the committed physical revision for
the next precondition but conservatively enters distinct
`DurabilityUncertain` state and stays dirty; it does not acknowledge the
candidate as fully durable. UI surfaces the warning. Treating this as an
untouched target, retrying against the old revision, or hiding it as ordinary
success would corrupt conflict reasoning.

### Close and quit guard

Clean tabs close immediately. Dirty close offers Save, Don't Save, and Cancel.
Save closes only after an accepted ordinary success; any failure, conflict, or
post-rename durability warning stays open. Don't Save performs no disk write
and explicitly discards local edits; Cancel stops the close sequence.
Multi-tab close keeps its local guard. Native window close and every cooperative
application-termination entry route through AppKit `terminate:` and the
Step 10A-R bridge described by ADR 024. The bridge installs
`applicationShouldTerminate:` with `class_addMethod` on the actual
`GPUIApplicationDelegate`, preserves the same delegate object, and returns
`NSTerminateLater` while the application-level coordinator evaluates every
session. No `process::exit` or direct GPUI shutdown bypasses that route.

The initial native request is scheduled with
`performSelector:withObject:afterDelay:` (`terminate:`, nil, zero delay). This
releases the originating GPUI mutable callback stack before AppKit enters the
Later modal run loop; synchronous termination re-entered GPUI's live `App`
`RefCell`, while putting the initial request on the main dispatch queue created
a queue-ordering deadlock.

Before presenting the native Save/Save All, Don't Save, Cancel alert, existing
active/pending save work settles. Only Don't Save discards an unstarted
pending-latest candidate; an active writer is never cancelled. Failure,
conflict, or uncertain durability replies NO. Deferred conflict prompts are
shown sequentially only after AppKit cancellation, and final structural-state
persistence rechecks/retries its generation before an allow reply.

## Consequences

- Real files can use the formal editor, IME, clipboard mutation, search
  replacement, and unified history without a second text model.
- Save work is off the UI thread and every acceptance decision is traceable by
  session identity and generation.
- An obsolete success cannot make newer edits clean or resurrect a closed
  tab.
- External byte changes fail closed even before a watcher exists.
- Post-rename directory-sync failure remains distinguishable from both
  success and an untouched-target failure.
- Save As changes document location atomically from the session's point of
  view.
- The lack of Autosave and Recovery in this step is explicit, so Don't Save is
  genuinely destructive to unsaved in-memory changes.
- A strict startup gate keeps real files read-only until bridge installation
  and application-coordinator attachment both succeed.
- Force Quit, `SIGKILL`, power loss, and crashes remain outside cooperative
  termination and require Step 10B Recovery.
- Native manual-save policy was exercised for Save, Don't Save, Cancel,
  conflict, permission failure, multiple dirty tabs, and repeated Quit. The
  literal Dock-menu gesture remains user-manual pending; the shared AppKit
  delegate route was verified with an external native terminate request.

## Rejected alternatives

- Saving a materialized editor `String` was rejected because the document
  buffer is the text authority and already exposes chunked immutable snapshots.
- Calling ordinary `snapshot()` was rejected because save requires committed
  provenance and its paired save candidate.
- Marking the current revision clean after worker completion was rejected
  because it can erase the dirty status of later edits.
- Timestamp/size-only preconditions were rejected in favor of the existing
  physical-byte hash and length revision.
- Falling back to `SavePrecondition::Any` after conflict was rejected because
  it silently overwrites an external writer.
- Running save I/O on the GPUI thread was rejected because 10 MiB and slow
  filesystem writes must not block input/rendering.
- Rebuilding `DocumentBuffer`, Source Editor, or Preview after Save As was
  rejected because a path change is not a new editing lifecycle.
- Closing on save failure, swallowing a conflict, and quitting with
  `process::exit` were rejected because all can lose user data.
- Adding Autosave, Recovery, watcher, Split, or file operations to this
  decision was rejected so each later lifecycle policy has an independent
  gate and commit.

## Follow-up

Step 10B adds Autosave, untitled documents, and Recovery. Step 10C adds content-
verified watching, clean reload, dirty conflict resolution, and deliberate
overwrite. Step 10D adds Source/Preview/Split over the same entities. Step 10E
adds bounded Workspace file operations and relative Markdown navigation.
