# ADR 019: Workspace UI and Application Restore

## Status

Accepted by Step 8B after its independent quality gate. The implementation
record is `docs/STEP_8B_HANDOFF.md`. Resolve the completion commit with:

```bash
git log -1 --format=%H --grep='^feat(ui): integrate workspace file tree and document tabs$'
```

## Context

Step 7 supplied a native Shell with honest placeholders. Step 8A supplied a
renderer-neutral Workspace tree, scan protocol, pure tab model, and path-only
restore DTO. Step 8B must join those layers without moving GPUI into Workspace
Core, performing disk I/O during render, copying document text into a second
buffer, or allowing edits before save/conflict handling exists.

The integration must also remain usable for large workspaces, reject late
background results, restore loose files as well as Workspace files, and
survive malformed state without blocking the first window.

## Decision

Keep `TabModel` and `WorkspaceTree` as the renderer-neutral authorities and
add renderer-side `WorkspaceUiModel`, `DocumentLoadCoordinator`, and
`UiDocumentSession` values in `umark-ui`. The Shell schedules blocking root
construction, scans, canonicalization, UTF-8 loads, state reads, and state
writes on GPUI's background executor. Only accepted results create or update
GPUI entities on the main context.

Use the locked GPUI revision's public path panel and `ExternalPaths` drop API.
Use `umark-macos` only to resolve stable macOS Application Support paths. Do
not add a private AppKit bridge.

## Native open and loose-file policy

Open File uses a multi-select native panel, validates the established
Markdown extensions, and opens each canonical file through `TabModel`.
Open Folder uses a single-directory native panel. A new root replaces the old
tree and expansion state but preserves open tabs as loose files. Files outside
the current root are valid loose tabs and participate in the same canonical-
path deduplication and restore order; the tree never fabricates nodes for
them.

Public external-path drops use the same paths: the first directory becomes the
root, Markdown files open in order, and unsupported/image paths produce
diagnostics rather than fake actions.

## Background and generation model

Workspace scans retain Step 8A's generation acceptance. Renderer document
loads receive their own coordinator identity, checked generation, request ID,
session ID, and canonical path. Concurrent requests for the same canonical
path coalesce. Closing a session marks it closed. Stale, foreign, duplicate,
closed, or superseded results are rejected before entity construction.

The earlier canonical-path preparation stage uses a separate checked user
intent sequence. Close records the newest intent against that canonical path,
so a slower duplicate Open File or Finder drop cannot reopen a tab after an
explicit Close. A later explicit Open has a newer sequence and remains valid;
unrelated paths are not globally canceled.

Root preparation has its own checked request generation created before
canonicalization. This closes the earlier phase that scan generations cannot
cover: if folder A resolves after a later folder B, A is rejected before it
can install a root or obtain a scan generation. Selection alone does not mark
the root scope changed; only successful construction does, so a failed request
cannot erase a valid saved root.

Root-request Loading/Error and the displayed root's scan Loading/Error/
diagnostic have separate ownership. Their completions cannot clear or end one
another, and a clean Refresh removes only the prior scan-owned status.

Startup restoration merges decoded state with current user-owned scopes before
background path preparation. Once the user mutates the tab set, the current
set is authoritative instead of being unioned with saved tabs; a checked tab
generation rejects a prepared saved set after any later open/close. This makes
explicit Close, Close Others, and Close Right durable user intent rather than
allowing delayed restoration to reopen paths. Transient surfaces also suppress
both synchronous and deferred document focus until the user returns to a real
tab.

The established `load_utf8_file_blocking` function owns strict UTF-8, BOM,
line-ending metadata, `FileRevision`, and the 64 MiB limit. The UI translates
typed failures into concise error states; it never reads raw document bytes
itself.

## Document entity and read-only boundary

Each Ready UI session owns exactly one `Entity<DocumentBuffer>` and one formal
`SourceEditor` injected with that same entity. Ready construction verifies
entity identity and read-only mode. No second Rope, document copy, or Undo
model is created. Theme, tab, sidebar, and tree changes update presentation
without recreating the document entity.

All real files are read-only. The Source Editor rejects typing, IME mutation,
history mutation, deletion, Cut, Paste, and Replace Current at the mutation
boundary, while Copy, Find, selection, and scrolling remain available.
Mutation action handlers are omitted in read-only render state so the native
Edit menu can disable them. This is a data-loss prevention boundary, not a
temporary visual convention.

The editable Source Editor demo remains a development-only surface and is not
a real file session.

## File-tree rendering

`WorkspaceUiModel` maps expansion/selection paths onto accepted
`WorkspaceTree` IDs and derives visible order through
`visible_flattened`. GPUI `uniform_list` invokes a row builder only for its
visible range. The Shell never creates 100,000 permanent views merely because
the tree index permits 100,000 nodes.

Single-click selects; disclosure/double-click toggles directories; double-
click or Enter opens Markdown. Refresh starts a new scan generation and remaps
surviving expanded paths. Accepted trees re-reveal the active file through a
tracked uniform-list scroll handle. There is no watcher and no realtime claim.

## Tab and surface policy

Real tabs expose loading, read-only, and error states, stable order, full-path
tooltips, Close, Close Others, Close Right, Next, and Previous. Canonical path
deduplication focuses an existing tab. The strip scrolls horizontally and
keeps the active tab visible. Closing the final tab preserves an open
Workspace and shows an honest empty-document surface. Opening real data exits
development surfaces; Show Welcome remains a non-destructive presentation
override rather than closing tabs.

Edit, Preview, and Split remain disabled, and a real file is labeled Source.
The Outline panel remains a document-aware placeholder. There is no fake
dirty state.

## Application-state ownership

Persist one versioned outer DTO containing `ShellUiPreferences` and
`WorkspaceRestoreStateV1`. `umark-ui` validates/serializes values but performs
no persistence I/O. `umark-macos` resolves
`~/Library/Application Support/Umark/state.json` through exact-pinned
`dirs` 6.0.0. `umark-app` owns bounded reads, atomic writes, generation order,
corruption quarantine, debounce, and quit integration.

The write protocol uses a same-directory create-new temporary file,
write/flush/file sync, generation check, atomic rename, and parent-directory
sync. Structural events debounce for 400 ms. A late old job cannot replace a
newer committed generation, and serialization failure invalidates older
pending jobs. Corrupt or unsupported state is renamed to a
`state.corrupt-*.json` backup; startup continues with defaults and a
diagnostic.

State contains paths, theme preference, and sidebar state only. It contains no
document text, Undo/Redo, Recovery payload, clipboard, `FileRevision`, parse
tree, search results, or runtime ID. Application restoration is capped at 100
tabs and state reads are bounded at 4 MiB.

The normal-close path requests a final background flush through GPUI's public
quit hook. The locked framework gives quit futures an approximately 200 ms
hard ceiling, so the implementation stays finite and reports failure rather
than writing synchronously on the UI thread.

If quit arrives before the initial read finishes, the existing state file is
preserved. Once decoding succeeds, the Shell emits a complete saved/current
merged fallback before path probing and refreshes that fallback for structural
user actions while Applying. It schedules no intermediate write. A terminal
RestoreFinished event captures the accepted Shell and starts normal debounce;
RestoreFailed preserves the old file. Quit during Applying can therefore flush
the newest complete merge rather than the original saved bytes or a partial
Shell.

## Consequences

- Workspace Core remains free of GPUI and AppKit.
- Real filesystem data reaches the UI without blocking render or event
  handling.
- Canonical identity prevents duplicate Workspace and loose-file tabs.
- Late scan/load/write work cannot replace current state.
- One document entity remains the only UI text truth.
- Read-only real files cannot acquire unsavable edits before Step 10.
- Very large trees retain metadata but allocate rows only for the viewport.
- Startup presents the Shell before restoration completes.
- State corruption is diagnosable and cannot prevent launch.

The principal limitation is intentional: real files cannot yet be edited or
saved, and tree freshness requires explicit Refresh.

## Rejected alternatives

- **Workspace Core depends on GPUI:** violates the accepted crate graph and
  makes models renderer-specific.
- **UI calls `read_to_string`:** duplicates strict UTF-8/BOM/size semantics
  and risks main-thread I/O.
- **Editable real files without Save/dirty/conflict handling:** can lose user
  work and falsely imply a complete lifecycle.
- **A placeholder `DocumentBuffer` while loading:** creates a second text
  entity and permits stale completion bugs.
- **One persistent View per tree node:** fails the 100,000-node resource
  boundary.
- **Private AppKit panels or drop bridges:** unnecessary because the locked
  GPUI revision exposes public APIs.
- **Following directory symlinks:** permits cycles and root escape.
- **UTF-8 strings as path identity:** loses valid filesystem identity.
- **Persisting document contents, Undo, clipboard, or renderer state:**
  expands privacy and lifecycle scope beyond restoration.
- **UI-thread state writes or writes on every render:** introduce latency,
  churn, and shutdown races.
- **Silent reset of corrupt state:** destroys evidence needed for diagnosis.
- **A filesystem watcher in Step 8:** belongs with Step 10 conflict handling.

## Follow-up

Step 9 may consume the active document for native Preview and Outline without
altering Workspace or document identity. Step 10 adds editing, dirty/save
state, file watching, external-modification conflict handling, and Recovery
integration. Any state-schema evolution must use a new version with bounded
migration tests.
