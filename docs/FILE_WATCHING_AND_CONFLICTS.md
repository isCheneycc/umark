# File Watching and External-Change Conflicts

This document defines Umark's Step 10C filesystem-observation contract. It
extends the exact manual-save and Autosave/Recovery rules in
`FILE_EDITING_AND_MANUAL_SAVE.md` and `AUTOSAVE_AND_RECOVERY.md`; a native
notification never replaces those persistence authorities.

## The notification is a hint, not disk truth

The accepted pipeline is:

```text
notify / macOS FSEvents callback
        |
        v
lightweight FileWatchEvent (path + kind + watch generation)
        |
        v
FileWatchCoordinator target filter + 150 ms semantic debounce
        |
        v
NormalizedFileEvent
        |
        v
background exact file probe / UTF-8 load
        |
        v
FileRevision (SHA-256 + physical byte length) or typed absence/error
        |
        +--> exact recent Umark save        -> suppress
        +--> clean document + changed file -> same-Entity reload
        +--> dirty document + changed file -> conflict
        +--> deleted/inaccessible           -> explicit state and user choice
```

The callback does no file I/O, hashing, UTF-8 decoding, document mutation, or
GPUI work. `FileWatchService` owns `notify` on one dedicated, explicitly
stoppable thread and sends only bounded renderer-neutral events. GPUI polls
those events and dispatches the final probe/load to its background executor.
No callback event, timestamp, or FSEvents rename flag is sufficient evidence
to reload or overwrite a document.

## Dependency and ownership boundary

`notify` 8.2.0 is an exact direct dependency of `umark-workspace` with default
features disabled and only `macos_fsevent` enabled. Workspace owns the native
service adapter, target/generation coordination, event normalization, exact
self-save evidence, and disk-facing state values. It remains independent of
GPUI, AppKit, and an async runtime.

`umark-ui` owns polling, timers, background-job dispatch, document-session
coordination, prompts, and notices. `umark-document` owns the narrow atomic
reload boundary. Neither the renderer nor Workspace mutates Rope directly.

There is no Tokio, async-std, notify-debouncer runtime, or second Workspace
scanner. The Step 8 ignore-aware scanner remains the authority for building
the file tree; a structural watch event requests a normal generation-checked
tree refresh rather than maintaining another directory index.

## Watch targets and lifecycle

One complete `FileWatchConfiguration` contains a checked process-local
generation and logical targets:

- the current Workspace root is watched recursively; and
- each open loose file outside that root is represented as an exact file target
  whose parent is watched non-recursively.

Native registrations are normalized and deduplicated. A loose-file parent
inside an already recursive root does not create a second native registration.
Changing the Workspace, opening/closing/retargeting tabs, or Save As prepares a
complete replacement configuration. The UI tracks three distinct values:

```text
desired targets   -> latest root and live-session requirement
submitted targets -> the one replacement currently in flight
active targets    -> the last replacement acknowledged by the native backend
```

Only one replacement is submitted at a time. Changes that arrive while it is
in flight update `desired`; after the matching status arrives, the UI either
activates that exact submission or retries, then submits the newest desired
set if it still differs. The coordinator activates a generation only after the
service reports that the native backend installed it successfully. A failed
submission keeps the desired intent, exposes the error, and uses a controlled
retry deadline rather than spinning or silently accepting incomplete coverage.

The active generation remains the event authority during a replacement, but
that does not make an uncovered file safe to edit. Every Ready real-file
session must be covered by the active native target set before its compound
editing gate can become writable. A newly loaded or Save-As-retargeted file
therefore remains fail-closed read-only until its desired configuration is
acknowledged and an exact reconciliation probe is scheduled. Sessions still
covered by the active set do not lose editing merely because an unrelated
replacement is pending.

Native backends cannot make the handoff between two registrations atomic, so
every successful activation also emits an immediate generation-scoped
`RescanRequired`. The existing scanner and an exact probe of every Ready live
session close the remaining handoff interval instead of assuming no event was
lost. The same exact-probe rule applies when a load first becomes Ready and
after Save As changes path or accepted `FileRevision`; a stale completion is
reissued with the session's current generation, path, and revision rather than
being accepted against the old identity.

Events retain the generation of the backend that emitted them. Events from an
old root, a closed tab, or a foreign coordinator are rejected before they can
start a probe. Each UI poll drains service status before event messages, so the
success that activates a new generation is observed before any event emitted
by that installation is classified. A runtime backend error invalidates active
coverage, is surfaced
as a bounded diagnostic, fail-closes affected real files, and schedules a
controlled reconfiguration attempt. A status/event channel disconnect retires
the failed runtime completely: polling stops, the old service is transferred
to the background executor for stop/join, and a generation-checked restart is
scheduled. Old runtime messages cannot reactivate coverage after retirement.

Watcher retirement has observable ownership. Workspace
`FileWatchService::begin_stop` sends the shutdown command without blocking and
returns the unique `FileWatchStopHandle`; that handle owns the eventual join
result. UI retains handles for every runtime already retiring instead of
detaching them. At terminal handoff it installs a one-way shutdown tombstone,
collects both those retirement handles and the current active service into one
`FileWatchShutdownJob`, and permanently rejects polling, restart,
reconfiguration, or generation reuse. Dropping a service/handle is only a
leak-prevention fallback, not the normal application path.

Cancel and any denial before this ownership handoff do not set the tombstone;
the watcher remains owned and normal editing can resume. The application tracks
the later handoff explicitly as `NotStarted`, `InFlight`, `Completed`, or
`Failed` and uses the following strict termination barrier:

```text
accepted current final state flush (before watcher handoff)
        -> begin_stop every active/retiring watcher
        -> join every FileWatchStopHandle on the background executor
        -> unconditional second current final state flush
        -> AppKit Allow
```

The second flush is mandatory even if the first committed successfully; it
captures the latest state after the potentially long join barrier. A stale or
superseded flush is recaptured until a current outcome is accepted. Stop/join,
either flush, or automatic-phase timeout denies termination. Once ownership
has crossed the tombstone, such a failure makes real-file editing and later
Quit requests permanently fail-closed for that process. A late worker
completion may update the stored lifecycle diagnostic/result, but cannot send
a second AppKit reply or convert the failed request into Allow.

The callback queue is bounded. Saturation emits generation-qualified
`RescanRequired` evidence rather than silently dropping freshness information.
Backend setup errors, callback errors, reconfiguration status, stale events,
and overflow are observable without logging document content.

## Semantic debounce and ordering

Umark accepts a semantic debounce from 100 through 250 ms and uses 150 ms by
default. Repeated `Modify` events for the same normalized path are coalesced
and extend that path's deadline. Create, Remove, and Rename retain stable event
order; a later structural event cannot overtake the earlier path mutation that
caused it. Readiness is evaluated per path dependency: a continuously noisy
path cannot hold an already-ready unrelated path behind the queue head.

Access-only notifications are ignored. A backend `Any`/`Other`, queue
overflow, or explicit rescan request is converted to `RescanRequired` and
causes exact re-observation. Debounce reduces noise; it is not used to infer
file identity.

## Exact self-save suppression

After an accepted manual save, Autosave, Save As, explicit recreate, or
explicit overwrite, Umark records short-lived evidence containing:

```text
normalized path
exact resulting FileRevision
accepted save generation
expiry instant
```

When a related watcher event matures, the background path first probes the
real file again. `SelfSaveRegistry` classifies the event as Umark's own save
only when the observed revision exactly equals the recorded SHA-256 and byte
length while the evidence remains current. A matching time window without a
matching revision is an external change. A missing file is also external.
Evidence is consumed after classification and is removed when a session closes
or changes path.

This exact-content rule detects same-mtime changes and prevents time-based
suppression from hiding another process's write.

## External file state

The renderer-neutral persistence session retains one of:

```rust
pub enum ExternalFileState {
    InSync,
    ChangedOnDisk { revision: FileRevision },
    DeletedOnDisk,
    Inaccessible,
}
```

`InSync` means the session's exact file revision still matches physical bytes.
`ChangedOnDisk` carries the newly probed exact revision. `DeletedOnDisk`
requires a confirmed missing path. `Inaccessible` means metadata or bytes could
not be inspected safely and retains a bounded diagnostic outside the enum.

Any unresolved non-`InSync` state blocks ordinary save and Autosave. It can be
resolved only by an accepted same-entity reload, successful Save As, or an
explicit user-authorized operation such as recreate/overwrite. A transient
later `InSync` probe does not silently dismiss a conflict already shown to the
user.

## Clean external reload

When the document is clean and the exact disk revision changed, Umark loads the
UTF-8 file on a background executor and applies the unified
`DocumentPersistenceSession::reload_external_document` transaction to the
existing document entity. That transaction validates save/session invariants,
invokes `DocumentBuffer::reload_from_loaded_document`, and commits the new disk
identity only after the document reload succeeds; callers cannot clear
conflict state independently. The operation:

- atomically replaces committed Rope text and metadata;
- advances the document revision once, including an explicit byte-identical
  reload;
- assigns a new process-local document identity so stale parse/save/Recovery
  candidates cannot be acknowledged against the new lifecycle;
- refuses to start while an IME composition is active, before any mutation;
- once composition has ended, an accepted reload starts the new document
  lifecycle with no composition and clears Undo/Redo without creating a user
  Undo entry;
- establishes a clean save point and returns the loaded `FileRevision`;
- projects the directional selection onto the new EOF and preceding valid
  UTF-8 boundary while preserving anchor/head bias; and
- leaves the `Entity<DocumentBuffer>`, Source Editor entity, Preview entity,
  tab identity, and Recovery session identity in place.

The Source Editor then resets identity-bound syntax/search caches and accepts
the projected selection. The analysis session is invalidated and a fresh
committed parse is scheduled, updating both Preview and Outline. Old Recovery
and Autosave intents are canceled or made stale, and current Recovery cleanup
uses its existing exact revision guard. A restrained notice reports that the
file was reloaded after an external change.

If composition or a save is active, automatic reconciliation and reload are
deferred. No transient IME text is discarded or captured as disk content, and
no late save completion can write against the newly loaded document identity.
When a reload attempt fails, the session remains unresolved and schedules a
fresh exact probe; an explicit user flow returns to the single conflict prompt
when coverage is available rather than silently treating the failure as
`InSync`.

## Dirty external conflict

A dirty document is never auto-reloaded. The session enters unresolved
conflict, Autosave pauses, Recovery remains enabled for committed local text,
and ordinary Cmd-S cannot overwrite the observed disk bytes. The choices are:

- **Reload from Disk** — explicitly discard local unsaved changes, load in the
  background, and use the same-entity reload boundary. A current Recovery may
  be preserved before the destructive decision.
- **Keep Local** — keep local dirty content and the unresolved conflict. It does
  not write; subsequent ordinary Save presents conflict again.
- **Save As** — atomically save to a user-selected new path and leave the
  external original untouched.
- **Cancel** — retain the unresolved state and local content.

An explicit **Overwrite Disk** flow is allowed only as a separate user action
with a second confirmation and the deliberate overwrite precondition. It is
never selected by Autosave or inferred from Keep Local.

Reload failure, save failure, a stale completion, or a second external change
keeps the application open and the local buffer intact. Recovery data is not
deleted merely because a conflict was observed.

Undo can make a formerly dirty document clean while an external state is still
pending. That transition does not clear the external state by comparing only
the in-memory save point. If no composition, save, prompt, or reload is active,
Umark removes the Autosave timer and sends the session through the same exact
probe -> clean reload or single conflict-prompt channel used by watcher events.
If one of those interactions is active, reconciliation is deferred instead of
opening a second prompt or starting a competing reload.

## Deleted and inaccessible files

A confirmed missing file enters `DeletedOnDisk` and never gets recreated by
Autosave.

For a clean session, the UI reports “File deleted on disk” and offers explicit
Recreate, Save As, or Close Tab. For a dirty session, local committed content
and Recovery remain available and the choices are Recreate at Original Path,
Save As, Close with the ordinary dirty guard, or Cancel. Recreate uses an
explicit missing-target precondition after the user chooses it; it is not a
blind overwrite.

An inaccessible file similarly blocks automatic save/reload and exposes a
bounded error. Fixing permissions and receiving a later event causes a new
background probe; the error is never treated as deletion or as permission to
overwrite.

## Rename and move policy

Step 10C does not track external moves by inode. An external rename is
classified as the old path becoming `DeletedOnDisk`; a normal Workspace scan
may later expose the destination as a new tree node. This avoids claiming
cross-volume or replacement identity that FSEvents cannot establish reliably.

Step 10E owns Umark-initiated Rename/Move and can update the known session path
and watch configuration exactly as part of that controlled operation.

## Performance and safety

- Native callbacks allocate only bounded lightweight path/event messages.
- Hashing and UTF-8 load/reload run off the UI thread.
- A 10 MiB external reload keeps the existing document and renderer entities.
- No event path materializes editor text for persistence.
- Exact `FileRevision` includes physical byte length and SHA-256 over every
  disk byte, including an optional BOM.
- The 64 MiB probe cap is enforced while reading the same opened file handle,
  so a replacement or growth race cannot bypass a prior metadata check and
  trigger unbounded hashing.
- Path identity remains `PathBuf`; display conversion is never used to recover
  an operational path.
- Watch errors, stale generations, state transitions, probe failures, and
  suppression classifications are observable without document contents.
- No watch callback, polling pass, target reconfiguration, probe, reload, or
  watcher shutdown performs filesystem I/O on the GPUI foreground thread.

## Scope boundary

Step 10C does not add inode-based rename tracking, realtime tree mutation, a
second scanner, Split layout, file creation/rename/move/trash commands, broader
Finder integration, relative Markdown navigation, Rich Editor, or packaging.
Step 10D owns Split. Step 10E owns user-initiated file operations and exact
session-path/watch updates.
