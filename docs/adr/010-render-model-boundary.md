# ADR 010: Renderer-neutral Render Model Boundary

## Status

Accepted by Step 5A on 2026-08-21 after the complete quality gate recorded in
`docs/STEP_5A_HANDOFF.md`.

## Context

Preview, Quick Look, and future exporters need one semantic Markdown result,
but they run in different processes and presentation stacks. Coupling that
result to Comrak's arena, Ropey, document revisions, source-editor geometry,
GPUI, AppKit, or a filesystem path would make each renderer inherit unrelated
lifetime, platform, and dependency constraints.

Source Editor and Rich Editor still need exact source geometry. A renderer,
however, should not know how bytes are stored or which parser produced the
semantic node. Combining semantics and spans in the leaf model would create
an unwanted `umark-render-model -> umark-document` dependency and make the
future Quick Look link boundary carry the storage implementation.

## Decision

`umark-render-model` is a zero-dependency, renderer-neutral, fully owned leaf
crate. It represents semantic blocks and inlines using standard Rust values
and declares `#![forbid(unsafe_code)]`. It has no document, parser, renderer,
editor, filesystem, GPUI, AppKit, or Swift state.

### SourceMap separation

Render nodes have no `SourceSpan`. Step 5B's `umark-markdown` adapter owns a
separate `SourceMap<RenderNodeId, umark_document::SourceSpan>`. That crate is
the correct join point because it already depends on both the document model
and the semantic render model. Renderers can consume semantics alone, while
editors can consume semantics plus the map.

No alternate naked `usize` span is added to avoid recreating the typed offset
model outside `umark-document`.

### Parser independence and ownership

No Comrak type is public or stored. The parse adapter must copy semantic
content out of its arena before returning. Every string and child collection
in the render model is owned, which makes the model `Send + Sync + 'static`
and allows source text and parser allocation to be dropped after conversion.

### Snapshot-local identity

`RenderNodeId` is an opaque non-zero integer. One parser allocation namespace
covers blocks, inlines, list items, table rows, and table cells in one result.
IDs are unique only within that result and are not derived from source spans or
promised stable across revisions. Future Rich Editor reconciliation owns
cross-revision identity.

Zero is reserved and rejected. Ordered-list starts accept CommonMark's valid
zero and at most nine decimal digits (`0..=999_999_999`). Tables are non-empty
and rectangular. Whole-document validation checks these local invariants plus
global ID and heading-anchor uniqueness.

### Raw content policy

Raw HTML, front matter, unsupported extensions, and parser fallbacks remain
explicit inert source. The model does not execute HTML, evaluate directives,
open links, load images, rewrite URLs, or infer a safe scheme. Renderers must
escape or otherwise handle raw source according to their own output policy.
Plain-text extraction requires an explicit include-or-omit choice.

### Shared renderer contract

Preview, Quick Look, and export implementations consume the same semantic
types. Differences such as styling, URL safety, image loading, output escaping,
and platform integration remain downstream policies rather than competing AST
conversions.

## Consequences

- The model can cross worker-thread and process-adapter boundaries without an
  arena lifetime or source-buffer borrow.
- Quick Look and exporters do not acquire Ropey, Comrak, GPUI, or editor
  dependencies through the public API.
- Exact source editing remains possible through Step 5B's separate typed map.
- The parse adapter must allocate owned strings and recursively convert nodes.
- A renderer that needs source geometry must receive the parsed aggregate, not
  teach the render model about document offsets.
- Node IDs cannot be used as persistent document identities.
- Raw content remains observable but never implicitly executable.

## Rejected alternatives

- Returning Comrak AST nodes was rejected because they carry arena lifetimes,
  parser internals, and unsuitable thread ownership.
- Adding `SourceSpan` to render nodes was rejected because it couples every
  renderer to `umark-document` and mixes editing geometry with semantics.
- Copying a naked byte range into this crate was rejected because it creates a
  second, untyped position model.
- Exposing Ropey or a source string was rejected because the document snapshot
  is the sole text truth and renderers do not need storage internals.
- Hashing a span into a persistent node ID was rejected because edits and
  repeated syntax make it unstable and ambiguous.
- Executing or sanitizing raw HTML here was rejected because output context
  determines the correct safety policy.
- Storing only a renderer-specific HTML or GPUI tree was rejected because it
  cannot be shared by Quick Look and other exporters.

## Upgrade procedure

1. Add semantic variants only when at least one shared renderer needs them.
2. Keep new fields fully owned and independent of parser/document/platform
   types.
3. Extend document validation and plain-text behavior for every new recursive
   variant.
4. Preserve snapshot-local ID semantics; design reconciliation separately.
5. Re-run zero-dependency tree, Send/Sync, validation, Workspace, rustdoc, and
   Rust/Swift FFI F1 gates.
6. Update this ADR, `docs/RENDER_MODEL.md`, dependency documentation if needed,
   and the active step handoff in the same commit.
