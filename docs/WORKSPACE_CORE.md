# Workspace Core

Step 8A establishes `umark-workspace` as Umark's renderer-neutral and
executor-neutral model for workspace identity, directory scans, tree queries,
and open-document tab state. It does not create GPUI entities, call AppKit, or
read document contents into the tree.

## Ownership boundary

The crate owns only durable domain values and blocking jobs:

```text
WorkspaceRoot + WorkspaceScanOptions
        |
        v
WorkspaceScanCoordinator::prepare
        |
        v
WorkspaceScanJob: Send + 'static
        |  caller-selected background executor
        v
WorkspaceScanCompletion
        |
        v
accept / stale / foreign / duplicate classification
        |
        v
WorkspaceTree
```

The scan job is deliberately synchronous internally. The caller is required
to run it away from the GPUI main thread. This keeps the core usable with
GPUI's executor, a test thread, or a future platform-neutral worker without
introducing Tokio, async-std, or a permanent thread pool.

`umark-workspace` does not depend on GPUI, `umark-ui`, AppKit, or
`umark-macos`. It does not own `Entity<DocumentBuffer>`, a Source Editor, or
any renderer state. Step 8B is responsible for combining this core with GPUI
entities and background execution.

## Identity and paths

`WorkspaceId`, `TreeNodeId`, and `DocumentSessionId` are checked non-zero
process-local identities. Allocation uses checked arithmetic and reports
exhaustion instead of wrapping. These values are not persisted and are not
claimed to remain stable after restart.

`WorkspaceRoot` retains two paths:

- `display_path` is the path selected by the user and is used for display;
- `canonical_path` is the filesystem-resolved path used for containment and
  deduplication.

Root construction is blocking work: it canonicalizes the selection, verifies
that the target exists and is a directory, and returns a typed error for a
missing path, ordinary file, permission failure, or canonicalization failure.
A symlink selected as the workspace root is allowed when it resolves to a
directory. The resolved directory becomes the canonical containment boundary.

Paths remain `PathBuf`/`OsString` values in memory. Non-UTF-8 names therefore
remain valid identity data. A UI may use `to_string_lossy()` for a label or
tooltip, but must never turn that display string back into an operational
path. JSON restoration has an additional platform limitation described in
[`WORKSPACE_RESTORE_STATE.md`](WORKSPACE_RESTORE_STATE.md): serde's standard
`PathBuf` representation cannot encode a non-UTF-8 Unix path, so persistence
fails explicitly rather than silently writing a lossy path.

## Entry classification

`WorkspaceEntryKind` classifies visible entries without opening their
contents:

- `Directory`;
- `MarkdownFile` for `.md`, `.markdown`, `.mdown`, `.mkd`, and `.mkdn`;
- `ImageFile` for `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.svg`, `.avif`,
  and `.heic`;
- `SymlinkFile` and `SymlinkDirectory`;
- `UnsupportedFile`.

Extension matching is ASCII-case-insensitive. Image recognition is for tree
presentation only; Step 8A performs no decoding.

## Scan policy

The scan uses `ignore` 0.4.33's sequential walker. It honors repository ignore
sources supported by that walker, including `.gitignore`, nested
`.gitignore`, `.ignore`, and `.git/info/exclude`. Hidden files and directories
are excluded by default, and `.git` is always excluded independently of an
ignore-file rule.

The walker never follows descendant symbolic-link directories. A symlink
entry may appear with its classified kind, but it is never treated as a
directory to recurse through. This rule prevents cycles and traversal outside
the canonical workspace root. Every accepted node is checked against that
root boundary.

The default safety limits are:

```text
maximum nodes:      100,000
maximum depth:      128
```

Reaching either limit returns the valid partial tree and a typed diagnostic;
it does not panic or silently discard the reason. Permission and entry-level
filesystem failures are likewise attached as diagnostics when the remaining
workspace can still be scanned. A failure that prevents establishing a valid
root/tree is returned as a typed scan error.

### Stable ordering

Each directory's children use one deterministic ordering:

1. directories;
2. Markdown files;
3. image files;
4. other visible entries.

Within a class, comparison is Unicode-lowercase and natural-number aware for
valid UTF-8 names, so `chapter2.md` sorts before `chapter10.md` and non-ASCII
case variants share the same semantic key. Non-UTF-8 names use an ASCII-folded
encoded-byte key. Equal comparison keys fall back to the original `OsStr`
bytes/units and then stable identity data; no lossy string becomes path
identity.

## Generation and completion protocol

`WorkspaceScanCoordinator` assigns a checked generation to prepared work.
The coordinator and its tickets carry an opaque coordinator identity so a
completion created elsewhere cannot be accepted accidentally.

- changing the root or scan options starts a new generation;
- preparing identical root/options while equivalent work is outstanding can
  coalesce onto that generation;
- a completion from an older generation is `StaleGeneration`;
- a completion from another coordinator is `ForeignCoordinator`;
- accepting the same ticket twice is `Duplicate`;
- only `Accepted` may replace the caller's current tree.

The coordinator owns no UI and no document contents. Step 8B must still check
its own UI/session generations when transporting accepted results back to the
main context.

## Tree model and queries

`WorkspaceTreeNode` stores only an ID, parent ID, filesystem path, display
name, entry kind, depth, and child IDs. Validation guarantees that every child
exists, parent/child links agree, no cycle exists, and every node remains
inside the canonical root. Nodes do not contain icons, GPUI views, document
buffers, Source Editors, or file contents.

The core exposes queries for the root node, lookup by ID or path,
parent/children relationships, Markdown files, diagnostics, and a visible
flattening over a caller-provided expanded-ID set. `visible_flattened` returns
the row order needed by a UI virtual list without mutating the tree or
creating a permanent view for every node. Unknown expanded IDs are ignored
safely because they cannot add visible nodes; validation remains available
for callers that need to diagnose stale expansion state.

The 100,000-node limit is a resource ceiling, not an instruction to allocate
100,000 GPUI elements. Step 8B consumes only the visible flattened rows and
lets its virtual list instantiate the current viewport.

## Pure tab state

`TabModel` is an ordered list of `TabDescriptor` values and one optional
active `DocumentSessionId`. A descriptor contains its process-local ID,
display path, canonical path, and `OsString` title. It does not own a document
buffer, editor, history, load task, or view.

Opening a canonical path either focuses the existing tab or allocates one new
session. Activation, close, close-others, close-right, next, and previous are
pure state transitions. Closing the active tab chooses a predictable adjacent
tab; closing the final tab clears the active ID. Paths, not persisted session
IDs, are used to restore tabs after restart.

## Diagnostics and errors

Errors preserve the operation stage, relevant path when available, and the
underlying `io::ErrorKind` without recording file contents. Recoverable
restore diagnostics likewise retain the path role and I/O kind: only
`NotFound` is described as missing, while permission and other access failures
remain distinct and preserve the path for retry. Public categories cover
missing/non-directory roots, canonicalization and permissions, root escape,
node/depth limits, ID exhaustion, scan failure, unsupported state versions,
corrupt state, and state limits.

Recoverable scan issues are diagnostics on a partial result. Callers must
surface them; they must not turn a partial scan into an unexplained empty
tree. Fatal errors remain failures and are never converted to success with an
empty fallback.

## Step boundaries

Step 8A does not provide:

- GPUI views, file panels, drag and drop, or AppKit integration;
- document file loading or `Entity<DocumentBuffer>` construction;
- filesystem watching (`notify` is not a dependency);
- document editing, save, dirty state, Undo, or Recovery payloads;
- application-state file I/O;
- Tokio or another async runtime.

Step 8B connects the job and query seams to the formal Shell, creates the one
UI document entity per real file, and persists versioned state at the app or
macOS system boundary. Editing and the complete file lifecycle remain Step 10.
