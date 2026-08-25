# Workspace UI

Step 8B connects the renderer-neutral Workspace Core from Step 8A to the
formal GPUI application shell. Step 9C adds revision-aware background analysis,
a native Preview, and a real Outline for those sessions. Step 10A enables safe
editing and manual save while retaining the same document, editor, analysis,
Preview, and Outline entities. Step 10B adds Autosave, pathless Untitled
sessions, and Crash Recovery. Step 10C adds generation-checked native file
observation, exact external-state confirmation, and same-entity reload. Step
10D adds Source/Preview Split over those same entities. Step 10E adds controlled
Workspace creation and path operations, public macOS Trash/Finder integration,
and relative Markdown document navigation. Step 11D adds one persistent Rich
Editor to each Ready session and makes it the formal Edit surface without
changing Workspace, persistence, watcher, or document ownership.

## Ownership and data flow

The integration keeps the crate boundary explicit:

```text
GPUI public path panel / Finder external-path drop
        |
        v
umark-ui background preparation
        |
        +--> WorkspaceRoot + WorkspaceScanJob
        |         |
        |         v
        |    WorkspaceTree -> WorkspaceUiModel -> GPUI uniform_list
        |
        +--> load_utf8_file_blocking
                  |
                  v
          one Entity<DocumentBuffer>
                  |
                  +--> one RichEditor ----------- Edit
                  +--> one SourceEditor --------- Split left
                  |
                  v
          committed DocumentSnapshot
                  |
                  v
          DocumentAnalysisSession
                  |
                  v
          ParseJob on GPUI background executor
                  |
                  v
          one accepted ParsedDocument
                  |
                  +--> existing RichEditor
                  +--> existing NativePreview
                  `--> virtualized Outline

manual Save / Save As
  -> snapshot_for_save + exact candidate
  -> Workspace generation-qualified SaveJob
  -> GPUI background executor
  -> atomic document writer
  -> accepted completion on sole document entity

native file event
  -> Workspace FileWatchCoordinator + semantic debounce
  -> GPUI background exact FileRevision probe / UTF-8 load
  -> exact self-save suppression, same-Entity reload, or explicit conflict
```

`umark-workspace` remains renderer- and executor-neutral. It owns canonical
path identity, tree metadata, scan generations, tab ordering, restore paths,
and the renderer-neutral analysis owner. `umark-ui` owns GPUI entities,
timers, worker dispatch, and view state. It invokes the established
`umark-document` UTF-8 loader and prepared parser jobs on GPUI's background
executor; it does not call `fs::read_to_string` or parse file bytes itself.
It captures committed save snapshots from the sole document entity and
dispatches prepared writes off the main thread; it never materializes editor
text for saving. File-watch callbacks likewise do no disk I/O; UI dispatches
their matured exact probes through the background executor. `umark-macos`
resolves system boundaries, while `umark-app` owns persistent state I/O and
lifecycle scheduling.

## Native path acquisition

Open File and Open Folder use the locked GPUI revision's public
`prompt_for_paths` API. Umark does not draw a fake picker and does not bridge
to private AppKit APIs.

- Open File accepts multiple selections, then keeps only `.md`, `.markdown`,
  `.mdown`, `.mkd`, and `.mkdn` files using case-insensitive extension
  matching.
- Open Folder accepts one directory and replaces the indexed Workspace root.
- Every folder choice receives a checked request generation before
  canonicalization, so a slow result from an earlier panel/drop cannot replace
  a later root choice.
- Root-path resolution and the currently displayed root's scan keep separate
  Loading/Error ownership. A restored-root scan cannot clear a newer folder
  request failure or end its loading state early.
- Replacing the root clears the old tree and expansion state but retains
  already open document tabs as loose files. Step 10A retains their document
  and persistence sessions, so a root change cannot discard unsaved edits.
- Cmd-O and Cmd-Shift-O route to these operations through the centralized
  Shell action context.

The shell also consumes GPUI's public `ExternalPaths` drop payload. The first
dropped directory becomes the Workspace, dropped Markdown files open in drop
order, images produce a future-attachment diagnostic, and unsupported paths
produce a non-blocking diagnostic. No private drag-and-drop API is used.

Operational path identity always remains `PathBuf`/`OsString`. Labels and
tooltips may be lossy display strings, but those strings are never converted
back into paths. Step 10E replaces the earlier UTF-8-only GPUI convenience
reveal with a typed `umark-macos` adapter over public `NSWorkspace` file URLs.
Finder reveal now retains native path identity, selects the exact existing
item, or selects its immediate existing directory parent when that item is
missing.

Symbolic-link Markdown selections are rejected before a tab is created and
the diagnostic asks the user to open the real target. This matches the
established document loader's no-symlink policy and avoids a failed alias tab
poisoning canonical-path deduplication for its real target.

## Background scan and tree view

Opening or refreshing a Workspace prepares a `WorkspaceScanJob` and schedules
its blocking traversal on GPUI's background executor. The main context accepts
only the current coordinator generation. A stale, foreign, or duplicate
completion cannot replace the displayed tree.

The Step 8A scan policy remains authoritative:

- `.gitignore`, nested ignore rules, `.ignore`, and Git exclude sources are
  honored by `ignore` 0.4.33;
- dotfiles and `.git` are hidden by default;
- descendant symbolic-link directories are classified but never followed;
- directories, Markdown, images, and remaining visible entries use stable
  category/natural ordering;
- scans return explicit partial diagnostics at 100,000 nodes or depth 128.

`WorkspaceUiModel` owns renderer-side expansion and selection as tree IDs plus
lossless paths. Expansion paths survive a manual refresh and are remapped to
the new tree. Open tabs do not close merely because a refreshed tree no longer
contains their path.

The sidebar uses `WorkspaceTree::visible_flattened` and GPUI `uniform_list`.
The indexed tree may contain 100,000 nodes, but the render closure builds rows
only for the visible range; it does not retain one GPUI View per node. A
bounded virtual-window planning API is separately tested without allocating
row views.

Tree interactions are direct and honest:

- a single click selects a row;
- a directory disclosure or double-click toggles expansion;
- double-click or Enter on Markdown opens or focuses its tab;
- images remain selectable but do not pretend to be document tabs;
- unsupported files are shown with subdued semantics rather than fake
  capabilities;
- activating a tab attempts to reveal its path by expanding known ancestors.

The accepted tree is re-revealed after each scan, and the uniform-list scroll
handle brings the selected active file into view. Empty accepted trees show a
real empty state instead of an unexplained blank panel.

Step 10C retains this scanner as the only tree-index authority. Native watcher
events may request a normal generation-checked refresh, but do not mutate a
second incremental tree model. The explicit Refresh Workspace action remains
available and always starts a new scan generation.

## Real document sessions

`TabModel` remains the pure ordering/deduplication authority. `umark-ui` pairs
each `TabDescriptor` with a `UiDocumentSession` whose state is Loading, Ready,
or Failed. Canonical paths implement open-or-focus deduplication, including
loose files outside the current Workspace.

The load pipeline is:

```text
selected path
  -> background canonicalize and Markdown classification
  -> loading tab
  -> background load_utf8_file_blocking
  -> generation acceptance on the main context
  -> one Entity<DocumentBuffer>
  -> RichEditor and SourceEditor over that same Entity
  -> persistent NativePreview
  -> Ready
```

`DocumentLoadCoordinator` coalesces an in-flight canonical path and attaches a
checked generation to every request. Closing a loading tab marks its session
closed. Late, stale, foreign, duplicate, or closed-session completions are
discarded before a document entity can be created, so they cannot resurrect a
tab or replace newer state.

Path preparation before a tab exists has a separate checked user-intent
sequence. Closing a canonical path records a newer per-path close intent;
therefore an older duplicate Open File or Finder-drop preparation cannot
reopen that path after Close. A later explicit open has a newer intent and is
accepted, while unrelated paths are not globally canceled.

The established loader preserves UTF-8 BOM and preferred-line-ending metadata
and returns a `FileRevision`. Invalid UTF-8, permission errors, disappearance
during load, and the 64 MiB physical-file limit become typed, user-readable
error-tab states. A failure in one tab does not block another tab. Retry uses a
new load generation.

A Ready session contains exactly one `Entity<DocumentBuffer>`. Its Rich and
Source editors receive that same entity, and the session invariant checks both
identities before accepting Ready state. The session also retains one analysis
owner and one persistent Native Preview. Persistence identity and loaded file
revision do not add text ownership. Tab switching, Edit/Preview/Split changes,
theme, save, Save As, sidebar changes, accepted reparses, and tree refreshes
retain all entities; no second Rope, source text copy, Rich AST, or Undo stack
is created.

Step 10C extends the same invariant to external reload. Freshly loaded bytes
are adopted by `DocumentBuffer::reload_from_loaded_document` inside the
existing entity. Rich Editor, Source Editor, and Native Preview entities
remain, while identity-bound caches/analysis are reset and repopulated from
the new committed snapshot. The tab and Recovery session identities also
remain unchanged.

## Editable real-file contract

A real file opens fail-closed. A Ready load with an initialized persistence
session remains read-only until the application bootstrap has installed the
cancellable macOS termination bridge, attached its application coordinator,
validated the writable Recovery root, and obtained active native-watcher
coverage for that file's current path. The Shell evaluates these as one
compound gate; no individual success blindly sets either editor editable.
A permanent failure keeps Preview, Copy, Find, selection, and scrolling
available but blocks real-file mutation with an explicit diagnostic. The
formal mutation boundary then enables:

- typing, marked-text/IME commit and cancel, Delete, Backspace, Cut, Paste,
  Replace Current, Undo, and Redo through the established transaction/history
  layer;
- Copy, Select All, Find/Find Next/Find Previous, selection, scrolling, and
  bounded viewport behavior; and
- committed change events that update dirty state and schedule the existing
  revision-aware analysis.

Rich Edit is the default product surface. Source remains available in Split
and owns Find; neither renderer wrapper owns text. Centralized `SaveDocument`
and `SaveDocumentAs` actions bind Cmd-S and Cmd-Shift-S once for every mode.

Failed loads, unsupported encoding, oversized files, and explicit permission
or read-only failures remain non-editable. Active composition blocks committed
save capture; transient marked text never reaches disk. Preview, Outline
navigation, links, Copy Code, and mode switching still cannot create a
document transaction.

Dirty, saving, save-failed, and conflict states have distinct restrained tab
indicators. Cmd-S in Edit, Preview, or Split captures `snapshot_for_save`,
dispatches the exact candidate through the background atomic writer, and
acknowledges only that candidate after an accepted ordinary success. Rich and
Source share the same editability gate; Preview remains read-only. Development
Source/Rich demos remain development-only and are not persisted sessions.

## Tabs and central surfaces

The static Step 7 tab is replaced by real tab chrome when documents are open.
Tabs preserve stable order and expose active, loading, ready, dirty, saving,
save-failed, conflict, and load-error states. Close, Close Others, Close Right,
Next, and Previous delegate to
`TabModel`; middle-click close is wired through the public mouse API where
available. A repeated canonical path focuses its existing tab. The strip is
horizontally scrollable and automatically brings the active tab into view, so
five to ten tabs remain reachable without shrinking labels into ambiguity.

Opening a real root or file exits every development surface before presenting
the product Workspace. `Show Welcome` is an explicit transient presentation
override: it does not close or mutate active tabs, and activating a real tab
returns to the document surface.

Central surface selection is truthful:

- no Workspace and no tab: Welcome with real Open File/Open Folder actions;
- Workspace but no tab: select-a-Markdown-file empty state;
- loading tab: restrained loading state;
- ready Edit-mode tab: formal source-driven Rich Editor;
- ready Preview-mode tab with accepted analysis: native Preview;
- ready Split-mode tab: existing Source Editor and Native Preview;
- pending Preview without last-good content: restrained preparation state;
- pending/failed Preview with last-good content: retained Preview plus an
  observable status/error and Retry;
- failed tab: typed message, Retry, and Close;
- development action: explicitly separate Source-only, Rich, and input demos.

Closing the last tab returns to the appropriate Welcome or Workspace-empty
surface without closing the application or discarding the tree. Edit, Preview,
and Split are enabled honestly for the active Ready session. Source-only has
left ordinary product chrome and remains a Developer surface.

Startup restore treats a user-mutated tab set as authoritative. It does not
blindly append saved tabs after an Open/Close operation. If the user changes
the set while saved paths are being prepared, a checked tab-interaction
generation rejects the whole stale prepared set; close intent cannot be
reversed by a late restore completion. Welcome, Settings, and Developer
surfaces remain presentation overrides, and both immediate and deferred load
focus checks prevent a restored document from stealing focus from them.

## Analysis and Preview integration

When a real load becomes Ready, the UI obtains a committed snapshot from the
session's sole document entity and asks `DocumentAnalysisSession` to prepare.
Any new `ParseJob` runs on GPUI's background executor. Completion returns to
the main context and must pass tab-exists, session, revision, generation,
origin, and duplicate checks before it can update Rich, Preview, or Outline.

The accepted `Arc<ParsedDocument>` is obtained once. The same Arc is installed
into the existing Rich Editor, its `Arc<RenderDocument>` is installed with
`NativePreview::set_document`, and its existing Outline drives the right
sidebar. No consumer parses Markdown. An accepted latest error remains visible
and retains last-good Rich/Preview/Outline when present. A closed tab or
obsolete worker cannot resurrect a session or roll its accepted state back.

The editable development demo listens to the formal Source Editor document-
changed event and uses a 60 ms GPUI debounce. Timer expiry validates the
latest intent and document revision. Active composition blocks committed
snapshot/job creation; composition commit or cancel schedules the resulting
committed revision. The input path never waits for parsing, and no Tokio
runtime is introduced.

Each tab retains Edit/Preview/Split mode, independent Source/Rich selections
and scroll, Preview semantic scroll, Split focus/ratio, visible heading, and
last accepted revision. Version 4 persists only the bounded presentation DTO;
restored tabs default to Edit and analyze asynchronously after Ready.

## Outline integration

The right sidebar projects the active session's accepted H1–H6 hierarchy into
lightweight depth-first rows and uses a virtual list. Pending/error states
retain last-good rows and show an honest status. Long headings use ellipsis
and a tooltip; duplicate titles retain distinct parser-assigned identities.

In Edit, a row click uses the current Outline item's `SourceSpan` to reveal and
focus Rich. In Preview, the item's `RenderNodeId` reveals the existing Preview.
In Split, accepted Source/Preview mappings are coordinated and explicit Rich
fallback focuses Source. Clicking never changes the document revision.

Rich and Source current-heading selection use their independent active
selection heads and the analysis session's source-offset query. Preview uses a
`VisibleHeadingChanged` event qualified by the generation that installed the
current Render Document. Split uses its active pane, Source initially. Old
events and non-active-session selection events are rejected.

## Preview side effects

Native Preview remains a pure presentation component over Render Model and
theme. It emits classified events and performs no file, network, or system
I/O.

- In-document anchors reveal a heading from the current accepted Outline.
- HTTP(S) and mail links may reach only a public macOS system-open boundary.
- JavaScript, data, file, custom, and unknown schemes are rejected.
- Relative Markdown stays distinct and is resolved in a checked background
  Workspace job before entering the existing tab open/focus path; it is never
  opened as an external URL by mistake.
- Code copy uses GPUI's clipboard without logging the literal or changing the
  document revision.
- Image destinations remain untrusted local-resource requests. The background
  UI boundary supports PNG, JPEG, and static WebP only after strict relative-
  path/symlink/ordinary-file checks, a 32 MiB byte cap, pre-decode dimension and
  16 MiPixel budgets, native decode, and stale tab/generation acceptance. GIF,
  SVG, AVIF, animated WebP, and network images are not loaded. Each Preview
  limits concurrent requests to two and its decoded cache to 32 images /
  33,554,432 pixels; saturation is queued and cache overflow is explicit.

See `PREVIEW_INTEGRATION.md` and `OUTLINE_SIDEBAR.md` for the complete
generation, resource, virtualization, and navigation contracts.

## File watching and external changes

One renderer-neutral `FileWatchService` owns Notify's macOS FSEvents backend on
a dedicated stoppable thread. The current Workspace root is watched
recursively; loose files outside it are represented as exact targets whose
parents are watched non-recursively. A complete target replacement receives a
checked generation. The UI retains the latest `desired` targets, at most one
`submitted` replacement, and the last acknowledged `active` targets. Native
status, rather than submission, advances active coverage; changes during an
in-flight replacement are coalesced into the next desired submission. Failure
remains visible and retries at a controlled deadline instead of spinning.
Closing/retargeting tabs and changing roots therefore make late events stale
rather than allowing them to update a newer session.

Active native coverage is part of the compound real-file editing gate. A newly
Ready file, loose file, or Save-As destination stays fail-closed read-only
until the active target set covers its current path. It then receives an exact
probe bound to the current watcher generation, session, canonical path, and
accepted file revision. Activation probes every Ready session; a completion
made stale by a load or Save As is reissued with the current identity. Prior
sessions that remain covered do not become read-only merely because an
unrelated target replacement is pending.

The callback emits only bounded path/event data. Workspace applies a 150 ms
semantic debounce, coalesces duplicate Modify events, preserves structural
event order, and turns queue overflow into explicit rescan evidence. The UI
then probes existence and exact `FileRevision` on its background executor.
Neither FSEvents kind nor modification time is treated as disk truth.

A short-lived self-save record includes normalized path, exact committed
revision, and save generation. Suppression requires a freshly probed
SHA-256/length match; a time match alone cannot hide another process's write.

Clean changed files reload through the unified persistence/document boundary
without rebuilding document/editor/Preview entities. Active composition or
save defers reconciliation before mutation; transient marked text is neither
discarded nor adopted as disk state. After composition ends, an accepted
reload begins the new lifecycle with no composition, clears Undo/Redo, makes
the loaded revision the new clean persistence precondition, projects selection
safely, and reparses analysis for Preview/Outline. A failed reload resumes an
exact probe and, for an explicit choice, the same single conflict-prompt flow.

Dirty changed files enter unresolved conflict. Autosave pauses and Recovery
retains committed local content. Reload from Disk, Keep Local, Save As, Cancel,
and any separate double-confirmed Overwrite have explicit semantics; ordinary
Save and Autosave cannot silently overwrite. Confirmed deletion likewise
requires explicit Recreate, Save As, or guarded Close. Autosave never recreates
a removed path. Inaccessible paths stay blocked and diagnostic.

If Undo returns a dirty session to its clean save point while an external
state is pending, UI state is not cleared optimistically. With no active
composition, save, prompt, or reload, Autosave is canceled and the session
enters the same exact probe -> clean reload or one-prompt reconciliation lane.
Otherwise that reconciliation is deferred, so Undo cannot create a second
dialog or competing reload.

Runtime backend errors invalidate active coverage, fail-close affected files,
and schedule observable reconfiguration retries. A disconnected status/event
channel retires the old runtime: polling stops, stop/join runs in the
background, and a checked restart is scheduled. Workspace's `begin_stop`
returns an observable `FileWatchStopHandle`; UI retains every such retirement
until it is joined or transferred. Normal app termination installs a one-way
shutdown tombstone only after its first accepted final-state flush, aggregates
the active service and every retirement handle, and joins all of them off the
GPUI thread. Cancel before that handoff leaves the watcher running and does not
set the tombstone.

The application-side watcher lifecycle is `NotStarted`, `InFlight`,
`Completed`, or `Failed`. A successful join is followed by an unconditional
second current final-state flush before AppKit Allow. Join/flush timeout or
failure permanently fail-closes real-file editing and later Quit attempts once
handoff occurred. A late join completion updates lifecycle evidence only; it
cannot issue a second native reply.

External Rename/Move is not inode-tracked in v0.1. The old path is treated as
deleted and the normal Workspace scanner may discover the destination. See
`FILE_WATCHING_AND_CONFLICTS.md` and ADR 026 for the full contract.

## Controlled Workspace file operations

Step 10E distinguishes Umark-initiated path changes from unobserved external
Rename/Move. New Markdown File, New Folder, Rename, and Move are prepared as
renderer-neutral `WorkspaceFileOperationJob` values and dispatched to the
background executor. A checked Shell generation permits only one active file
operation and rejects stale completion; Save As, termination review,
pending/active close, and active conflict presentation exclude that lane. A
conflict arriving during physical I/O is queued, and eligible Autosave sessions
are explicitly rearmed when the operation settles, including cancellation.

Names retain `OsString` identity and must be one safe component. Parents and
destinations are canonical existing directories inside the Workspace.
Markdown creation uses `create_new`, with an atomic `Untitled.md`,
`Untitled 2.md`, ... default sequence; directory creation uses `create_dir`.
Rename/Move uses exact Rustix 1.1.4 `renameat_with(..., NOREPLACE)`, refuses
destination collisions, rejects self-descendant directory moves, and rejects
cross-volume moves instead of copying and removing.

For Rename/Move, the Shell first preflights every affected Ready tab. A
directory operation includes all descendants. Active saving, unresolved
external state, loading/error tabs, another tab at the destination, or a Save
As reservation blocks the physical operation. Affected Autosave and watcher
reconciliation pause until path handoff completes.

After success, the main context updates TabModel and UI descriptors,
persistence/file-revision identity, path-only application state, Workspace
selection/expansion, watcher probes/targets, and Recovery metadata. The same
DocumentBuffer, Rich Editor, Source Editor, Preview, analysis session,
independent selections, dirty state, save point, and Undo stack remain.
Rename/Move is not a document transaction. Path-sensitive Preview and Rich
image requests/decoded resources are invalidated so an old-parent completion
cannot repopulate either existing renderer. One scanner refresh remains the
only tree update authority.

Tree and tab context menus expose only applicable operations and disable
mutating choices while another operation/dialog owns the interaction. Tree
drag, batch Rename, Git operations, and automatic Markdown link/image rewrite
are not implemented.

Trash uses public Foundation through `umark-macos`, always after confirmation.
It never falls back to permanent deletion. Affected open tabs remain alive and
become `DeletedOnDisk`; dirty text and Recovery remain. Trashing a directory
affects descendant tabs, and trashing the Workspace root closes its tree/root
state without closing those tabs. Finder reveal uses public `NSWorkspace`,
selecting an immediate existing directory parent for a missing item when
possible.

Trash operates on the selected display entry instead of following a symlink
to its canonical target. When only a file or root symlink moves, target-backed
sessions remain `InSync` and alias-backed tab paths switch to their existing
canonical target. Known `DeletedOnDisk` and `Inaccessible` sessions do not
poison watcher replacement; a later successful Save As restores coverage.
The Workspace root header exposes Reveal and Trash. Preview image reveal first
uses the loader's background containment/no-symlink resolver, then invokes
Finder on the main thread.

See `WORKSPACE_FILE_OPERATIONS.md` and ADR 028 for the complete safety and
reconciliation contract.

## Relative Markdown navigation

The accepted Preview link event contains source session, Preview-generation,
and source-canonical-path identity. A relative document request validates that
identity, parses a safe local destination, and resolves it on the background
executor against the current document parent. Dispatch and completion both
revalidate the source path, so Rename/Move cannot accept an old-parent result.
Resolution lexically normalizes, canonicalizes an existing Markdown file, and
classifies it as Workspace-contained or a Loose File. No network access or
target-text loading occurs in this resolver.

The target then uses the ordinary canonical open-or-focus and bounded UTF-8
load pipeline. A fragment remains pending until current revision-aware analysis
is accepted, then reveals the shared heading mapping in Source and Preview. A
missing heading leaves the file open and emits a notice. Schemes,
absolute/network paths, query semantics, non-Markdown targets, and missing
targets are rejected with typed diagnostics. Relative image destinations stay
on the existing bounded local-resource lane, which both Preview and Rich
request through the UI boundary.

See `RELATIVE_MARKDOWN_LINKS.md` for the complete resolution and fragment
policy.

## Manual save and lifecycle guards

The Workspace persistence coordinator owns checked session/generation state,
one active writer, latest pending intent, and completion classification. A
prepared job owns an immutable committed snapshot, its exact save candidate,
the destination, and `SavePrecondition::Unmodified` for an opened file. It
contains no GPUI entity or mutable buffer and runs on the background executor.

External-byte mismatch produces a conflict rather than an unconditional
overwrite. A stale, foreign, duplicate, or closed-session completion cannot
acknowledge the document, update a path, or recreate a tab. If editing
continues during a successful write, acknowledgement of the older captured
candidate leaves the newer state dirty. A post-rename directory-sync failure
retains its committed physical revision while the session stays dirty in a
distinct durability-uncertain state with an explicit warning; it is never
described as an untouched target or ordinary success.

Save As uses the locked GPUI public system panel. Path/title/file revision and
persisted-tab identity change only after accepted success; cancellation or
failure keeps the original session identity. Tab close, window close, Umark's
Quit action, Cmd-Q, Dock Quit, Apple Event termination, and the debug native
probe converge on a delayed AppKit `terminate:` request. Umark uses
`performSelector:withObject:afterDelay:` with selector `terminate:`, nil, and
zero delay so a GPUI action releases its mutable callback stack before AppKit
enters the Later modal loop. The injected
`GPUIApplicationDelegate.applicationShouldTerminate:` returns
`NSTerminateLater`; one application coordinator then guards every session with
Save/Save All, Don't Save, and Cancel. Repeated Quit does not open another
alert.

Existing active/pending save work settles before the native choice. Only
Don't Save discards an unstarted pending-latest candidate, never an active
writer. Save failure/conflict, uncertain durability, invalid session state,
and Cancel reply NO. Deferred conflicts are presented sequentially after the
native reply. Step 10C surrounds the watcher ownership handoff with two current
path-only application-state flushes: the first must be accepted before the
one-way tombstone, every active/retiring watcher must then join, and a second
unconditional current flush must be accepted before AppKit Allow. Superseded
flush results recapture and retry. During unresolved/failed restore, the
explicit `PreservedExisting` outcome keeps the prior state rather than
serializing partial state.

The architecture resolves the blocker recorded in `BLOCKED_10A.md`. Native
interaction passed menu/Cmd-Q/developer/external terminate, final-window close,
dirty choices, failures/conflict, repeated Quit, and multiple-dirty flows. A
literal Dock-menu click remains **Needs user manual verification** because the
available control surface could not acquire Dock accessibility. The fresh
complete automated/FFI gate passed; results are recorded in the Step 10A
handoff.

See `FILE_EDITING_AND_MANUAL_SAVE.md` and ADR 023 for the exact flow.

## Step 11D Rich integration and deliberate boundaries

Step 11D makes Rich the default Edit surface while reusing every Workspace and
file-lifecycle authority above. Rich commits produce ordinary document
transactions; the existing dirty/save/Autosave/Recovery/watcher/conflict and
termination coordinators require no second implementation. A Source commit in
Split invalidates Rich against the shared revision; a Rich commit invalidates
Source presentation without replacing either entity.

Version 4 state retains independent Source/Rich selections, Rich source-anchor
scroll, Source/Preview scroll, Edit/Preview/Split mode, Split focus/ratio, and
Outline position. It contains no Markdown or Rich projection. Version 3 Source
migrates explicitly to Edit; Preview and Split preserve their meanings.

The current product still does not implement inode-based external rename
tracking, a second realtime tree index, automatic link/image rewriting, tree
drag, batch Rename, Git operations, cross-volume copy/remove, permanent Delete,
Rich Table editing, attachment insertion/copying, file associations, `.app`
packaging, or DMG work. Preview remains native and uses no WebView; raw HTML
and diagrams remain inert. Document text, Undo/Recovery payload, parse/render/
Rich projection data, images, and clipboard content are not stored in
application state.
