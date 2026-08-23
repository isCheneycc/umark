# Workspace Restore State

Step 8A defines a versioned, renderer-neutral JSON model for restoring
workspace structure and open-tab intent. It is a description of paths, not a
serialized live Workspace.

## Version 1 payload

`WorkspaceRestoreStateV1` contains:

```text
version
root: optional PathBuf
expanded_directories: PathBuf list
open_tabs: PathBuf list
active_tab: optional PathBuf
```

The current accepted version is `1`. Deserialization rejects an unknown
version with a typed `UnsupportedStateVersion` error rather than attempting a
best-effort interpretation.

The payload deliberately excludes:

- `WorkspaceId`, `TreeNodeId`, and `DocumentSessionId`;
- document contents and snapshots;
- Undo/Redo or composition history;
- Recovery payloads;
- clipboard contents;
- Source Editor, parse tree, render model, or search results;
- raw file-revision bytes.

Paths are the only restart-stable identities in this model. Runtime IDs are
allocated again after restoration.

## Validation and normalization

Restore input is untrusted. Validation and normalization occur before it can
drive a scan or open a tab:

- `version` must be exactly `1`;
- expanded directories must be contained by the restored root;
- duplicate expanded paths are removed while preserving first occurrence;
- duplicate open-tab paths are removed while preserving tab order;
- an active path absent from the normalized open-tab list is cleared and
  reported as a recoverable diagnostic;
- nonexistent roots, directories, or files are recovery diagnostics at the
  point the filesystem is consulted, not panics during JSON decoding;
- permission and other metadata I/O failures remain distinct diagnostics with
  their exact `io::ErrorKind`; they retain the path intent instead of being
  mislabeled or discarded as missing;
- corrupt JSON returns a typed `CorruptState` error.

The Step 8A core does not claim that lexical containment alone proves a path
safe for filesystem access. Step 8B canonicalizes existing restored paths and
rechecks them against the canonical root before scanning or treating them as
workspace children. Loose open files are allowed to remain outside a root and
are distinguished from expanded workspace directories.

## Resource limits

Version 1 applies explicit limits before allocating unbounded state:

```text
open tabs:             200
expanded directories: 10,000
JSON input:            4 MiB
```

Exceeding a limit returns `StateLimitExceeded`; entries are not silently
truncated. Step 8B may choose a stricter product restore budget (for example,
opening no more than 50 or 100 tabs at startup), but that policy must be
observable and must not change the wire-format limit.

## Path encoding

In-memory workspace and tab identity uses `PathBuf`, so a non-UTF-8 macOS path
remains lossless during the running process. Version 1 intentionally uses
serde's standard `PathBuf` JSON representation. On Unix, JSON strings cannot
represent arbitrary non-UTF-8 `OsStr` bytes.

Consequently, serializing a state containing a non-UTF-8 path may return a
typed serialization/corrupt-state error. Umark must never use
`to_string_lossy()` to make that write succeed, because the resulting path
could reopen a different file. Such a path remains usable during the current
process but is not restart-restorable in V1. A future format can add an
explicit platform-tagged byte encoding through a new version and migration.

## Decode and encode boundary

The core provides bounded JSON encode/decode and model validation. It does not
choose `~/Library/Application Support`, open files, rename state files, or
schedule writes. Step 8B owns those system and application-lifecycle duties.

The expected Step 8B behavior is:

```text
launch shell first
    -> load bounded JSON in background
    -> validate version and limits
    -> restore shell preferences
    -> canonicalize/scan an existing root in background
    -> map expanded paths to the accepted tree
    -> open existing Markdown tabs independently
    -> activate the requested tab when it survived restoration
```

A missing root or tab cannot prevent other valid state from restoring. Invalid
UTF-8 file contents are a document-load error, not a path-state decode error.

## Corruption policy boundary

Step 8A reports corrupt JSON precisely and never panics or replaces it
silently. Step 8B is responsible for preserving the original bytes under a
`state.corrupt-<timestamp>.json`-style name, presenting a non-blocking
diagnostic, and starting with safe default application state. The Workspace
Core never deletes an unreadable state file.

## Upgrade procedure

1. Introduce a new versioned DTO; never reinterpret V1 fields in place.
2. Keep decoding bounded before allocating lists.
3. Define a deterministic V1-to-new-version migration and fixtures.
4. Preserve path identity without lossy conversion. If raw platform paths are
   added, include an explicit platform/encoding tag.
5. Re-run duplicate, containment, missing-path, unknown-version, corrupt JSON,
   non-UTF-8, and size/count-limit tests.
6. Confirm serialized state still contains no document text, Undo, Recovery,
   clipboard, syntax tree, or runtime IDs.
7. Update ADR 018, this document, the application-state document, and the
   Step handoff together.
