# ADR 029: Source-Driven Rich Editor

## Status

Accepted for Step 11A, subject to the independent gate recorded in
`STEP_11A_HANDOFF.md`.

## Context

Umark already has a Rope-backed document authority, typed transactions and
composition, revision-aware Markdown analysis, a semantic render model, a
native Source Editor, and a native Preview. A WYSIWYG surface must preserve
arbitrary Markdown bytes and share save, Undo, Recovery, watcher, and conflict
semantics. Editing a separate rich tree and serializing it later would lose
syntax choices and create a second truth.

GPUI's macOS input contract uses virtual UTF-16 coordinates. A Rich projection
hides source markers and may display decoded semantics, so raw document UTF-16
offsets cannot be sent directly to the platform.

## Decision

The Rich Editor receives exactly one `Entity<DocumentBuffer>`, a shared
revision-matching `Arc<ParsedDocument>`, and `UmarkTheme`. It never parses,
saves, or owns document history. All committed and composition edits use the
existing document APIs.

The editor builds a revision-local `RichProjection`. Parsed and render nodes
are strictly joined by snapshot-local node ID and compatible kind. Source
geometry comes only from `SourceMap` and exact `MarkerMap` entries. Missing
evidence downgrades editing rather than triggering guessed reconstruction.

A typed `VisualSourceMap` represents identity, atomic semantic, hidden marker,
block separator, and synthetic read-only segments. A typed prefix index maps
visual UTF-8/UTF-16 ranges without materializing the document. Atomic interiors
and surrogate interiors are rejected. Directional source anchors remain the
durable selection coordinate across reparses.

Plain identity edits update the document immediately and may patch one block
optimistically. Structural or ambiguous edits show a pending safe source view
while the existing 60 ms background parse lane runs. Accepted results reconcile
in the existing editor entity; stale results change nothing.

The GPUI adapter implements the public `EntityInputHandler` contract and keeps
candidate-window geometry in window coordinates. The active composition block
is always mounted. Variable-height virtualization bounds ordinary block views
and cache entries; a giant active block exposes an explicit Split fallback.

Step 11A makes Paragraphs and conservative ATX H1-H6 editable. Setext,
closing-ATX, uncertain structured nodes, and raw nodes remain non-destructive
fallbacks and can request editing in Split.

## Consequences

- Markdown bytes, history, dirty state, persistence, and Recovery have one
  authority.
- Rich and Source surfaces can share a document without synchronizing copies.
- Platform input needs an additional exact visual-coordinate index.
- Unsupported syntax remains visible but intentionally less editable.
- Parse latency does not block ordinary input.
- Node IDs and layout caches must be discarded or revalidated per revision.

## Rejected alternatives

- **Editable Rich AST followed by serialization:** loses source fidelity and
  duplicates document authority.
- **Use Source Editor as the Rich implementation:** its visible and platform
  coordinate spaces intentionally match raw Markdown, not hidden markers.
- **Full-document visual string or diff:** duplicates large documents and makes
  every mapping proportional to document size.
- **Guess missing markers:** risks rewriting unrelated syntax.
- **Synchronous Comrak parse after each key:** blocks the input loop.
- **Depend on gpui-component Editor:** introduces another buffer, input model,
  and Undo path.
- **Expose all parsed nodes as editable immediately:** claims losslessness the
  source maps do not yet guarantee.

## Follow-up

Step 11B adds conservative inline-format planning. Step 11C adds supported
block transactions and explicit fallbacks. Step 11D shares the same accepted
parse with Rich, Preview, and Outline and makes Rich the product Edit surface.
Any GPUI or parser upgrade must revalidate UTF-16 callback semantics, candidate
geometry, marker completeness, snapshot-local identity, and 10 MiB bounds.
