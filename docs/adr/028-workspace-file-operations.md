# ADR 028: Controlled Workspace File Operations

## Status

Accepted for Step 10E, subject to the final quality gate recorded in
`STEP_10E_HANDOFF.md`.

ADR 027 records Step 10D Split mode. Step 10E therefore uses the next unused
number and does not replace the earlier decision.

## Context

Steps 8A–10D established canonical Workspace paths, one document entity per
tab, background scanning/loading/saving, path-only restoration, Autosave and
Recovery, native external-file observation, and Source/Preview/Split
presentation. Umark still could not create or deliberately relocate Workspace
entries. Preview also classified relative Markdown destinations but did not
open them.

Filesystem operations must preserve the existing document, Undo, persistence,
Recovery, watcher, Preview, and analysis identities. A path change cannot be
treated as a close/reopen cycle. At the same time, destination races,
containment escape, cross-volume behavior, stale background work, and native
Trash failure must be explicit rather than hidden behind best-effort fallbacks.

## Decision

### Renderer-neutral blocking jobs

`umark-workspace` owns lossless name validation and blocking
`WorkspaceFileOperationJob` values for New Markdown File, New Folder, Rename,
and Move. A job contains operation inputs plus opaque directory/source
authorizations; it owns no executor, GPUI entity, watcher, or document data.
The caller dispatches both authorization preflight and mutation to a blocking
executor and reconciles the typed outcome on the main context.

An authorization binds the accepted `WorkspaceRoot`, root-relative path, and
no-follow device/inode/kind. Source authorizations also bind the parent
directory. Rename and Move capture the source before their long-lived system
dialog and suspend affected Autosave/watcher work until the operation finishes;
Move captures the newly selected destination directory after the panel. New
File/Folder remain bound to their pre-dialog parent. The mutation job reopens
the root and relative directories and requires an exact authorization match
immediately before changing the filesystem. Same-path replacement is a typed
uncommitted error rather than authority to operate on the replacement.

Workspace selection accepts only a coherent identity capture: the selected
display entry's no-follow identity is stable across two observations, its
canonical target path is stable across two resolutions, and the target
device/inode remains unchanged. A race is a typed
`RootChangedDuringResolution`. The accepted canonical Workspace root records
that device/inode identity.
Each job reopens it from a trusted `/` descriptor one component at a time with
`NOFOLLOW`, verifies that physical identity, and opens parents relative to the
stable root descriptor. Entry names are one non-empty, non-reserved native
path component. The root cannot be renamed or moved, directories cannot move
into descendants, and cross-volume moves are rejected.

### Atomic no-overwrite policy

New files use `create_new`. New directories use a private staged name, are
opened as the exact `DIRECTORY | NOFOLLOW` entry, and are published with
`NOREPLACE`; an ambiguous staging failure retains the private entry for
inspection instead of risking deletion of a replacement. Default Markdown
names are selected by atomically trying `Untitled.md`, `Untitled 2.md`, and the
next checked sequence value.

Rename and Move use `rustix` 1.1.4 `renameat_with` with `NOREPLACE` on macOS
and Linux. Umark does not rely on a vulnerable destination pre-check followed
by overwriting `std::fs::rename`. The `rustix` dependency is exact, disables
default features, and enables only `fs`. Copy-then-remove is rejected for v0.1,
so crossing a volume is a typed failure.

Mutation uses stable source/destination directory descriptors. A post-commit
root-to-parent reopen plus device/inode comparison classifies the result as
`PathVerified` or committed `PathChanged`. Pre-mutation missing, symlinked,
non-directory, or replaced canonical-root components are all the typed
`WorkspaceRootChanged` trust-loss condition. The UI never applies an
unverified destination: both conditions close the Workspace, freeze every
accepted root-backed session, invalidate unresolved load tickets, and require
an explicit reopen. The failure also installs a sticky persistence-identity
latch. Watcher coverage, equal-byte probes, delayed Autosave, and ordinary Save
cannot clear it; only a committed Save As to a newly verified target or session
closure can do so. The explicit Recreate action uses that same verified,
missing-precondition Save-As lane and also clears the latch only after commit.

### Existing-entity path handoff

The UI admits one file operation at a time under a checked generation. No file
operation begins while any document save is active/queued or while close,
Save-As, conflict, termination, root-selection, or another operation owns the
coordination lane. Before Rename/Move it computes every affected file-backed
tab, including descendants of a directory, and preflights persistence state
plus target ownership. It temporarily suspends their Autosave and watcher
reconciliation.

After physical success, main-context reconciliation retargets `TabModel`, UI
descriptors, persistence targets, path-only application-state identity,
selection/expansion paths, watcher evidence, and Recovery metadata. The same
`Entity<DocumentBuffer>`, editor, Preview, analysis owner, save point, and Undo
history remain. One tree refresh and watcher reconfiguration follow.

Rename/Move is not a text edit and never enters document Undo. Markdown links
and image destinations are not rewritten; the user receives an explicit
notice that their interpretation may have changed.

### Public macOS system boundary

`umark-macos` owns Foundation/AppKit integration and exposes Rust path/result
types only.

- Trash captures an exact no-follow device/inode/kind identity before user
  confirmation, revalidates Workspace root and item identity after
  confirmation, and calls public `NSFileManager`
  `trashItemAtURL:resultingItemURL:error:` on background work. It never falls
  back to permanent deletion. The adapter uses a file-reference URL and
  verifies the returned Trash identity. A native failure is classified
  together with an explicit exact-identity source-preservation check;
  post-commit or preservation uncertainty fails closed with the same sticky
  persistence-identity latch.
- Finder reveal calls public
  `NSWorkspace::activateFileViewerSelectingURLs` on the main thread. A missing
  target may reveal its immediate existing directory parent.

Open tabs affected by Trash remain alive and become `DeletedOnDisk`; local
dirty text and Recovery remain available. Trashing a directory affects all
open descendants. Trashing the root closes the Workspace tree/root state but
retains tabs. A descendant still Loading is converted to a typed,
non-retryable `MovedToTrash` surface and its coordinator ticket is closed, so a
late completion cannot revive the deleted path.

Affected sessions are the union of canonical and display subtrees. A removed
symlink or alias-only subtree retargets surviving canonical documents and
keeps them `InSync`, including outside targets reached through nested aliases
under a symlink-selected Workspace. Unresolved external state in any affected
session blocks Trash before the generic confirmation.

### Relative Markdown document navigation

Preview remains a side-effect-free classifier. Only a
`RelativeDocument` event enters `umark-workspace::RelativeMarkdownLink`.
Resolution joins the current document parent, lexically normalizes, canonicalizes
an existing Markdown file, and classifies it as Workspace-contained or Loose.
It runs on the background executor and makes no network request.

The resolved canonical path uses the established open-or-focus and bounded
UTF-8 load pipelines. A fragment waits for accepted revision-aware analysis,
then reveals the shared heading mapping in Preview and Source. A missing
fragment leaves the file open and presents a notice. Every URI scheme,
absolute/network path, query, malformed destination, and non-Markdown target is
rejected from this path.

## Consequences

- New/Rename/Move perform filesystem I/O off the GPUI main thread.
- Destination collisions never overwrite an existing item.
- Open documents and their Undo histories survive a successful path change.
- Directory Rename/Move updates descendant tabs as one coordinated handoff.
- Root/ancestor path replacement fails closed before or after mutation without
  trusting a lexical destination.
- Watcher, persistence, Recovery, and path-only application state converge on
  the accepted destination.
- Trash remains recoverable through macOS and never silently becomes delete.
- Relative Markdown links can open Workspace or loose tabs and reveal accepted
  headings without giving Preview filesystem/network authority.
- A path operation can make relative references semantically different, and
  Umark reports this without changing source bytes.
- The accepted scanner remains the only Workspace tree-index authority.

## Rejected alternatives

- **Check destination then call `std::fs::rename`:** rejected because another
  process can create the destination between those operations and macOS rename
  semantics may overwrite it.
- **Copy then remove for cross-volume Move:** rejected because it introduces
  partial copies, durability/metadata policy, cancellation, and source-removal
  recovery beyond Step 10E.
- **Close and reopen affected tabs:** rejected because it loses entity,
  selection, Undo, unsaved text, Preview, Recovery, and watcher identity.
- **Put path moves in document Undo:** rejected because filesystem topology is
  not a `DocumentBuffer` transaction.
- **Permanently delete when Trash fails:** rejected because it violates user
  intent and destroys recoverability.
- **Call Objective-C from `umark-ui`:** rejected because native ownership must
  remain isolated in `umark-macos`.
- **Let Preview resolve/read linked files:** rejected because Preview is a
  read-only renderer, not a filesystem or navigation service.
- **Automatically rewrite relative links:** rejected because safe cross-file
  syntax-aware rewriting needs a reference graph, transaction policy, conflict
  handling, and coherent Undo that Step 10E does not provide.
- **Implement tree drag or batch rename:** rejected as additional interaction
  and coordination scope rather than a prerequisite for controlled operations.

## Follow-up

Step 11 may add Rich Editor but must reuse the same document and persistence
entities. Future link rewriting must be an explicit, previewable, syntax-aware
multi-document transaction and cannot be retrofitted as a hidden side effect
of Rename/Move. Future cross-volume Move must define copy durability,
metadata, cancellation, collision, and rollback before replacing the current
typed rejection.
