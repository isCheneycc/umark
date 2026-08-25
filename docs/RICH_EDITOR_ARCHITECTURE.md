# Rich Editor Architecture

Umark's Rich Editor is a projection of Markdown source, never a second document
model. The only mutable text authority is the `Entity<DocumentBuffer>` supplied
by the application. Every committed Rich edit is an `EditTransaction`; marked
text uses the document composition API; Undo and Redo remain document-owned.

```text
Entity<DocumentBuffer>
  -> committed snapshot on the background parse lane
  -> Arc<ParsedDocument>
  -> RichProjection
  -> bounded GPUI block layouts
```

## Ownership and parsing

`umark-rich-editor` owns interactive selection, focus, viewport state, bounded
layout caches, the current projection, and transient reconciliation metadata.
It does not own another Rope, a complete Markdown `String`, a serializable rich
AST, a parser, a save path, or a second history. `DocumentAnalysisSession`
remains the parse coordinator outside this crate. A parse result is accepted
only when its revision equals the live document revision; node IDs are never
reused across revisions.

The persistent editor entity may be created before the first background parse.
Until a matching parse arrives it exposes a safe pending surface. This lets the
UI preserve editor and document identity without synchronously parsing during
session construction.

## Input boundary

The GPUI input handler speaks visual UTF-16, while document transactions speak
typed source UTF-8 positions. `VisualDocumentIndex` and each block's
`VisualSourceMap` are the only bridge between those spaces. Hidden markers have
zero visual width, atomic semantic values expose only their outer boundaries,
and synthetic separators map to explicit source anchors. Interior surrogate,
atomic, ambiguous-marker, and stale-revision requests fail without mutation.

Composition follows the platform callback state machine: a first non-empty
marked update begins, later non-empty updates replace marked text, committed
replacement commits, an empty active update cancels, an empty inactive update
is a no-op, and unmark remains ambiguous. No key, timer, input source, or text
content is used to infer composition state.

## Rendering and virtualization

Projection blocks retain source spans and semantic metadata, not copied source
documents. Requested slices are materialized locally. The visual index stores
checked prefix lengths, and the view mounts visible blocks plus bounded
overscan. The composition block is retained even when it leaves the ordinary
window. Oversized blocks use an explicit Split fallback rather than silently
truncating an editable value.

Theme colors and typography enter through the renderer-neutral `UmarkTheme`
adapter. The Rich Editor does not depend on Workspace, UI, Preview, Source
Editor, gpui-component, filesystem, persistence, or application state.

## Step boundaries

Step 11A establishes Paragraph and conservative ATX Heading projection, exact
mapping, input, composition, reconciliation, and fallback surfaces. Step 11B
adds lossless inline-format transactions. Step 11C adds supported block
editing and explicit Table/Raw fallbacks. Step 11D connects the existing Rich,
Source, Preview, analysis, save, Recovery, watcher, and application-state
authorities without introducing parallel lifecycles.
