# File Editing and Manual Save

Step 10A turns a successfully loaded Markdown session from fail-closed
read-only display into a safely editable document. The source of truth remains
the session's single `Entity<DocumentBuffer>`; the UI never owns a second Rope,
an editable `String`, or a second Undo stack.

## Ownership and boundaries

The save path crosses three deliberately separate layers:

```text
umark-ui
    owns GPUI entities, actions, prompts, and background dispatch
        |
        v
umark-workspace
    owns renderer-neutral persistence identity, generations, and policy
        |
        v
umark-document
    owns committed snapshots, exact save candidates, FileRevision,
    atomic replacement, and save-point acknowledgement
```

`umark-workspace` does not depend on GPUI and retains no document contents.
`umark-ui` does not materialize the document for saving and performs no disk
I/O on the main thread. `umark-document` does not decide which tab should
close, which dialog to show, or which background executor to use.

## Editable-session gate

A real file becomes editable only after its UTF-8 load and persistence session
initialization succeed **and** the application startup has proved that the
native cancellable-termination bridge is installed and its application
coordinator is attached. The Shell starts with that gate pending/read-only; a
permanent bridge or attachment failure keeps every real file read-only and
surfaces the safe-termination diagnostic. The formal Source Editor then edits
the same `Entity<DocumentBuffer>` that was created for the original load.
Typing, IME, Cut, Paste, Replace Current, Undo, and Redo use the existing
transaction and history implementation.

Loading, unsupported encoding, oversized input, and explicit permission or
read-only failures remain non-editable. A save conflict is state on an already
editable session and never replaces the entity automatically. Explicit Reload
first completes a background disk load; failure keeps the local entity and
text intact, while success replaces the session only after that confirmation.

Each committed document change updates the dirty presentation and schedules
the existing revision-aware Markdown analysis. Step 10A deliberately does not
schedule Autosave or Recovery.

The product surface is `DocumentSourceSurface`, not the former read-only
wrapper. Centralized `SaveDocument` and `SaveDocumentAs` actions bind Cmd-S and
Cmd-Shift-S once; the same actions remain valid while Preview is visible.

## Manual-save pipeline

Every Cmd-S request follows one path:

```text
DocumentBuffer::snapshot_for_save()
    -> committed DocumentSnapshot + exact DocumentSavePoint candidate
DocumentPersistenceSession / SaveCoordinator::prepare...
    -> generation-qualified SaveJob
background executor
    -> save_snapshot_atomic_blocking(snapshot, target, precondition)
main context
    -> classify exact completion
    -> on ordinary success, acknowledge_saved(the captured candidate)
    -> install returned FileRevision
```

The `SaveJob` owns the immutable snapshot, its paired save candidate, target
path, explicit precondition, session identity, and checked generation. It is
`Send + 'static` and contains no GPUI value or mutable document reference.

Only one physical write may run for one persistence session at a time. A new
request made while a save is running records the latest intent rather than
launching competing writers. Completions are classified by coordinator,
session, and generation. Foreign, stale, duplicate, or closed-session results
cannot acknowledge a save point, update a path, or resurrect a tab.

### Exact candidate acknowledgement

The completion handler must acknowledge the `DocumentSavePoint` captured with
the bytes that were actually written. It must not sample the current revision
or current save point after the worker returns.

If revision N was captured, revision N+1 was edited while the write ran, and
the N write succeeds, acknowledging N leaves N+1 dirty. Undo can make the
document clean only by returning to the exact branch-specific content state.
This is intentionally stronger than comparing numeric `DocumentRevision`.

Active input-method composition blocks `snapshot_for_save`. Marked text is
therefore never passed to file persistence. The UI reports the blocked save;
the user can retry after the input method commits or cancels the composition.

## Disk precondition and conflicts

An opened file retains the exact physical-byte `FileRevision` returned by
`load_utf8_file_blocking`. Manual save uses:

```text
SavePrecondition::Unmodified(last_observed_file_revision)
```

The precondition covers every physical byte, including a UTF-8 BOM. If the
disk revision differs, the atomic writer leaves the target untouched and the
persistence session remains dirty in Conflict state. The UI offers Reload
from Disk, Keep Local, Save As, and Cancel. Step 10A's Keep Local choice does
not grant overwrite permission: it retains the in-memory document and the
next save encounters the conflict again. An explicit overwrite flow belongs
to Step 10C.

The check immediately before rename is not claimed to be a filesystem
compare-and-swap. Step 10C adds file watching and a richer external-change
workflow; the content precondition is still required after that integration.

## Atomic outcomes and durability warning

An ordinary successful atomic save returns the committed `FileRevision`.
The UI installs that revision, acknowledges only the captured candidate, and
shows no disruptive success alert.

`CommittedButDirectorySyncFailed` is materially different from a pre-rename
failure: rename already made the new bytes visible and the error carries their
committed revision, but crash durability of the directory entry is uncertain.
The persistence layer records that revision as the next disk precondition but
conservatively leaves the document dirty in a distinct
`DurabilityUncertain` state; it does not acknowledge the candidate as a fully
durable save. The UI surfaces a non-blocking durability warning. A later retry
therefore compares against the new visible revision rather than using the
stale pre-save revision. It must not claim that the original file is untouched
or collapse the result into either ordinary success or an ordinary pre-rename
failure.

A failure before rename leaves the document text and dirty state intact. Its
typed stage and path remain observable in the session error UI. No save error
is swallowed or converted into a false clean state.

## Save As

Save As uses the locked GPUI revision's public system save panel. Umark does
not draw a fake picker and `umark-ui` does not call the Objective-C runtime.
The default filename uses `.md`; a user-selected supported Markdown extension
is retained.

The selected target is prepared and written on the same background boundary.
Creation uses a non-overwrite precondition unless the system panel and an
explicitly confirmed replacement authorize the target. Session path identity
is changed only after a successful accepted completion. At that point the same
document/editor/Preview entities are retained while the session updates its
display and canonical paths, tab title, file revision, persisted path, and
Workspace refresh/reveal intent.

Cancellation or failure leaves the original path, title, file revision, and
tab identity unchanged. Step 10A does not convert Save As failure into a new
untitled or partially moved session.

## Dirty, saving, failure, and conflict presentation

Tab chrome maps the renderer-neutral persistence lifecycle without changing
the title. Its visual model distinguishes Loading, Clean, Dirty, Saving,
SaveFailed, Conflict, DurabilityUncertain, and LoadFailed. It uses:

- a dot for dirty content;
- a spinner while one physical save is running;
- an error icon for an accepted save failure or durability-uncertain result;
  and
- a conflict icon when the disk precondition failed.

The filename is not decorated with `*` as the sole dirty indication. Source is
editable; Preview remains a read-only presentation of the same document.
Cmd-S from either mode saves the same document entity and does not create a
second buffer or parse.

## Close and quit guards

A clean tab closes immediately. Closing a dirty tab presents Save, Don't Save,
and Cancel:

- Save runs the normal manual-save pipeline and closes only after an accepted
  ordinary successful save;
- a pre-rename failure, conflict, or post-rename directory-sync durability
  failure keeps the tab open;
- Don't Save closes without changing disk and explicitly discards the local
  unsaved state because Recovery is not available in Step 10A; and
- Cancel leaves the tab and document untouched.

Repeated close while saving is rejected. A late completion for a closed
session cannot recreate it. Close Others and Close Right apply the same guard
to every dirty session and stop on Cancel or failure.

Tab-close batches keep their existing GPUI guard. Application termination is a
single native pipeline instead of a gesture-specific shortcut:

```text
Umark menu / Cmd-Q / Dock Quit / Apple Event / normal native terminate
  -> performSelector(terminate:, nil, afterDelay: 0)
  -> NSApplication terminate: on the next AppKit run-loop turn
  -> injected GPUIApplicationDelegate applicationShouldTerminate:
  -> NSTerminateLater
  -> ApplicationTerminationCoordinator
  -> final YES/NO reply to AppKit
```

The bridge is added with `class_addMethod` to the actual
`GPUIApplicationDelegate`; the same delegate object and its existing
`applicationWillTerminate:` implementation remain installed. The method
encoding is obtained from `NSApplicationDelegate` and currently verifies as
`Q24@0:8@16` on arm64. `applicationWillTerminate:` is now only a final,
non-cancellable cleanup/logging boundary.

The delayed selector is a required reentrancy boundary, not cosmetic
debouncing. Synchronous `terminate:` can enter the AppKit Later modal loop
while GPUI still holds its mutable `App` `RefCell`; dispatching the initial
request to the main queue can instead deadlock behind the handler's queue work.
The public `NSObject performSelector:withObject:afterDelay:` call releases the
GPUI callback stack before AppKit starts negotiation.

The coordinator first freezes every real-file editor and validates the whole
tab/session set. Existing active/pending save work settles before a native
choice appears. Save/Save All runs exact candidates in stable sequence. Only
an explicit Don't Save choice removes an unstarted pending-latest candidate;
it cannot cancel an already-running atomic writer and waits for that writer to
finish before allowing exit. Cancel, save failure, conflict, uncertain
durability, invalid session state, or final-state-flush failure replies NO and
keeps the application open.

Conflicts found during native review are queued until AppKit has received NO,
then shown sequentially in stable tab order so native and GPUI dialogs do not
overlap. A final application-state write must still match the latest structural
generation on the main context; a superseded result is retried. During an
unresolved/failed restore phase, the explicit `PreservedExisting` policy keeps
the known prior path-only state file instead of writing a partial replacement.

Repeated native Quit requests remain `NSTerminateLater` and schedule neither a
second coordinator request nor another alert. Missing handlers and panics fail
closed. Force Quit, `SIGKILL`, power loss, and crashes bypass cooperative
AppKit termination; Step 10B Recovery remains required.

Native interaction passed clean Cmd-Q, Umark menu Quit, Developer Native
Termination, final-window close, dirty Save/Don't Save/Cancel, conflict,
permission failure, multiple-dirty choices, and repeated Quit. External
`NSRunningApplication.terminate` reached the same injected delegate and the
Cargo-run process exited normally after allowance. A literal Dock menu click
remains **Needs user manual verification** because the available control
surface could not acquire the Dock accessibility window. The fresh complete
automated/FFI gate passed and is recorded in
`docs/STEP_10A_HANDOFF.md`. The original blocker evidence and resolution are
retained in `docs/BLOCKED_10A.md`.

## Scope boundary

Step 10A implements manual save and guard policy only. It does not implement
Autosave, Recovery scheduling/UI, file watching, external auto-reload,
overwrite conflict resolution, Split, untitled documents, rename/move/trash,
or relative Markdown navigation. Those remain assigned to Steps 10B–10E.
