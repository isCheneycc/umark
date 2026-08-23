# ADR 018: Workspace Tree and Session Model

## Status

Accepted by Step 8A after the independent quality gate. The
implementation/verification record is
`docs/STEP_8A_HANDOFF.md`. Resolve its completion commit after it exists with:

```bash
git log -1 --format=%H -- docs/STEP_8A_HANDOFF.md
```

## Context

Step 7 established a native Shell with honest file/tab placeholders but no
workspace data. Step 8 needs to scan real directories, preserve path identity,
deduplicate open documents, reject stale background results, and describe
restart state without moving filesystem or GPUI ownership into the wrong
crate.

Large and partially unreadable workspaces are normal. Paths on macOS are not
guaranteed to be UTF-8. Ignore rules, symlink boundaries, stable ordering,
resource limits, and stale-result handling therefore have to be domain rules,
not incidental view behavior.

## Decision

Make `umark-workspace` a renderer-neutral and executor-neutral core containing
checked process identities, a canonical/display workspace root, a bounded
filesystem tree, a prepared blocking scan job protocol, pure tab state, and a
versioned restore DTO. The crate exposes data and synchronous work; Step 8B's
caller chooses a background executor and creates GPUI document sessions only
after results return to the main context.

The crate forbids unsafe code and production panic shortcuts. It depends on no
GPUI package, AppKit binding, async runtime, or Umark UI crate.

## Dependencies

Step 8A adds exact Workspace pins:

- `ignore = 0.4.33`, default features disabled, for the sequential ignore-
  aware filesystem walker (`Unlicense OR MIT`, MSRV 1.88);
- `serde = 1.0.229`, `derive` only, for versioned restore values
  (`MIT OR Apache-2.0`);
- `serde_json = 1.0.151` for bounded JSON at the restore boundary
  (`MIT OR Apache-2.0`);
- `thiserror = 2.0.20`, reused from the Workspace pin, for typed errors.

Default features are disabled where specified so an unnecessary CLI, async
runtime, or unrelated integration does not enter the core. Step 8A does not
add `notify`, Tokio, or async-std.

## Path model

`WorkspaceRoot` preserves the selected display path and a canonical path.
Canonicalization, existence, and directory checks are blocking work. The
canonical path is the containment/deduplication authority; the display path is
not rewritten merely to make labels uniform.

All operational identity remains `PathBuf`/`OsString`. A lossy string may be
created only for UI display and never converted back into a path. A selected
symlink root is accepted when it resolves to a directory, but the resolved
target defines containment. Descendant symlinks are classified and never
followed.

Serde's normal V1 `PathBuf` JSON representation cannot encode arbitrary
non-UTF-8 Unix paths. Serialization therefore fails explicitly for such a
state; it never stores a lossy substitute. A future format requires a new,
platform-explicit encoding and migration.

## Scan features and limits

Use `ignore`'s sequential walker. Honor `.gitignore`, nested ignores,
`.ignore`, and `.git/info/exclude` where supported by the public walker.
Default to hidden-file exclusion and always exclude `.git`. Do not follow
directory symlinks.

Classify directories, case-insensitive Markdown extensions, common images,
symlink files/directories, and unsupported files without reading contents.
Sort directories, Markdown, images, then other entries; within each category
use a case-insensitive natural key and original `OsStr` fallback.

Limit scans to 100,000 nodes and depth 128 by default. Permission, entry,
node-limit, and depth-limit problems become typed diagnostics attached to the
valid partial tree when continuation is safe. A fatal root or scan failure is
not hidden as an empty success.

## Job and generation model

`WorkspaceScanCoordinator::prepare` produces a checked generation, ticket,
and `WorkspaceScanJob: Send + 'static`. The job executes synchronously on a
caller-selected background worker and returns a completion. The coordinator
classifies it as accepted, stale generation, foreign coordinator, or
duplicate.

Identical root/options can coalesce while work is outstanding; a changed root
or options advances the generation. Only an accepted completion may replace
the current model. The coordinator stores no UI and no file contents.

## Tree query model

Nodes contain IDs, paths, display names, kind, depth, parent, and child IDs.
Validation enforces root containment, referential integrity, and absence of
cycles. The tree exposes lookup, relations, Markdown-file enumeration,
diagnostics, and `visible_flattened(expanded)`.

Flattening is the virtual-list seam: it returns visible row identity/order and
does not allocate permanent GPUI views for all nodes. Expansion remains UI
state and does not mutate the indexed tree.

## Tab model

`TabModel` is pure ordered state over `TabDescriptor`, with a process-local
session ID and canonical path. Canonical paths implement open-or-focus
deduplication. The model supports activation, close, close-others,
close-right, next, and previous with deterministic active-neighbor selection.
It owns no document, editor, load job, history, or renderer object.

Step 8B pairs descriptors with `Entity<DocumentBuffer>` and Source Editor
entities. Runtime session IDs are never persisted.

## Restore model

`WorkspaceRestoreStateV1` stores only version 1, an optional root, expanded
directory paths, ordered open-tab paths, and an optional active-tab path. It
stores no contents, Undo, Recovery payload, clipboard, syntax/search data, or
runtime IDs.

Input is bounded to 200 tabs, 10,000 expanded directories, and 4 MiB JSON.
Duplicates are normalized deterministically; root containment is validated;
unknown versions, corrupt data, and exceeded limits are typed failures. The
blocking normalization path also probes current filesystem metadata: missing
entries become recoverable diagnostics and are omitted, while permission or
other I/O failures retain the path intent and exact error kind for Step 8B to
surface or retry. No bad entry can block unrelated valid tabs.

The core encodes/decodes, validates, and performs this blocking path probe. It
does not choose Application Support or perform state-file I/O. Step 8B still
canonicalizes existing paths before operational use and owns atomic writes,
corruption backups, debounce/generations, and close flush.

## Consequences

- Scanning can run off the UI thread without coupling the core to a particular
  executor.
- Canonical identity prevents duplicate tabs while display paths retain user
  context and non-UTF-8 names remain lossless in memory.
- Partial workspaces remain useful while diagnostics make permission and
  resource-limit omissions observable.
- Stale, foreign, and duplicate completions cannot replace the caller's
  current workspace.
- Large trees have an explicit virtual-list seam rather than one permanent
  view per node.
- Restore state is small, inspectable, versioned, and contains no user
  document text.
- Non-UTF-8 path persistence is an explicit V1 limitation, not a lossy hidden
  conversion.

## Rejected alternatives

- **GPUI entities or views in Workspace Core:** couples domain identity to one
  renderer and inverts the crate graph.
- **AppKit or system panels in Workspace Core:** makes scanning and tests
  platform-bound; system selection belongs to `umark-macos`/`umark-app`.
- **Tokio, async-std, or a permanent core thread pool:** unnecessary when the
  application already owns an executor.
- **Recursive `std::fs` traversal:** duplicates ignore semantics and makes
  nested repository rules/error handling fragile.
- **Following symlink directories:** permits cycles and escapes the canonical
  workspace boundary.
- **UTF-8 strings as path identity:** loses valid macOS paths and can reopen a
  different target.
- **Lossy JSON path conversion:** makes a successful write unsafe; explicit V1
  failure is preferable.
- **Persisting tree IDs or session IDs:** those identities are process-local
  and meaningless after restart.
- **Persisting document contents, Undo, Recovery, or clipboard:** exceeds
  workspace restoration and creates a privacy/data-lifecycle hazard.
- **A view per indexed node:** cannot scale to the 100,000-node safety limit.
- **Silent empty-tree fallback:** hides permissions, limits, and broken roots.

## Upgrade procedure

1. Review the exact crate release, license, MSRV, default features, and normal/
   build dependency tree.
2. Keep the walker sequential unless a new concurrency model includes
   cancellation, ordering, and stale-result tests.
3. Preserve no-follow symlinks, canonical containment, stable natural sorting,
   partial diagnostics, and the default resource limits or record any policy
   change in a new ADR.
4. Version restore schema changes; provide bounded migration fixtures and do
   not reinterpret V1 in place.
5. Re-run non-UTF-8 in-memory identity and persistence-failure tests.
6. Confirm no GPUI, AppKit, Tokio, `notify`, file contents, or renderer values
   enter the core API or state JSON.
7. Run Workspace, full-workspace, crate-graph, Rustdoc, and FFI F1 gates, then
   update dependencies, notices, docs, and lockfile together.
