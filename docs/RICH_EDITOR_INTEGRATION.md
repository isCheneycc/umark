# Rich Editor Product Integration

Step 11D makes the source-driven `RichEditor` the formal product Edit
surface. It does not introduce a rich-document format: the Markdown source in
one `Entity<DocumentBuffer>` remains the only mutable text authority.

## Session ownership

Every Ready product tab owns one persistent set of renderer entities:

```text
UiDocumentSession
  |
  +-- one Entity<DocumentBuffer>
  +-- one Entity<RichEditor>  ---- Edit
  +-- one Entity<SourceEditor> --- Split left pane
  +-- one Entity<NativePreview> -- Preview / Split right pane
  `-- one DocumentAnalysisSession
```

The Source and Rich editors are constructed over the same document entity.
The session validates this identity when it becomes Ready. Mode switches, tab
switches, theme changes, Save As, Rename, Move, same-entity external reload,
and responsive Split fallback retain all four entities. There is no second
Rope, Markdown string, Rich AST, history, save point, or dirty authority.

`RichEditor` keeps only bounded projection and presentation state derived from
an accepted parser snapshot. That state can be discarded and rebuilt without
changing source truth. It is never serialized back as the document.

## Accepted-analysis fanout

Committed document revisions enter the existing background analysis lane:

```text
committed DocumentSnapshot
        |
        v
DocumentAnalysisSession prepare / background ParseJob / accept
        |
        v
one accepted Arc<ParsedDocument>
        |
        +-- same Arc -----------------> RichEditor::set_parsed_document
        +-- parsed Arc<RenderDocument> -> NativePreview::set_document
        `-- parsed outline ------------> Outline sidebar
```

The Shell obtains `current_parsed()` once after accepted revision and
generation checks. It gives that shared `Arc<ParsedDocument>` to Rich and its
shared Render Document to the already-existing Preview. Outline reads the
accepted analysis owner; it does not parse again.

A foreign, duplicate, closed, stale-generation, or stale-revision completion
updates none of the consumers. Composition never publishes transient marked
text. Commit or cancel schedules analysis for the resulting committed
revision. Pending/error analysis preserves the last-good Rich projection,
Preview, and Outline. Rich optimistic state reconciles only against a matching
accepted revision; an affected block remains in its safe pending/fallback
presentation until then.

## Mutation and lifecycle reuse

Rich input produces the same checked `EditTransaction` values used by the
document core. After a Rich commit, Source invalidates its renderer caches
against the shared document revision; after a Source commit in Split, Rich
invalidates its derived projection against that revision. Neither direction
copies or materializes the complete document.

The Shell sends Rich and Source `DocumentChanged` events through one committed-
change coordinator. Therefore Rich typing, IME commits, structural input
rules, inline formatting, and Undo/Redo reuse the established:

- document dirty and exact save-point semantics;
- manual Save and Save As snapshot protocol;
- Autosave debounce and stale-candidate rejection;
- Recovery capture and durable termination guard;
- watcher coverage, clean external reload, and conflict policy; and
- file identity updates for Rename, Move, Trash, and Recreate/Save As.

No empty pending-format state, canceled IME composition, atomic fallback
browsing, image loading, or parse projection advances the document revision.
An external clean reload mutates the same document entity and then resets both
editor presentations in place. Undo history, Rich/Source entities, and
session identity are not replaced by a mode change or path change.

The same explicit editing gate is applied to both editors. Permission errors,
load failures, the unsafe-persistence latch, termination review, conflicts,
and other fail-closed modes make Rich and Source read-only together. Preview
remains presentation-only.

## Selection, scroll, focus, and Outline

Source and Rich retain independent directional selections because hidden
Markdown markers make their visual cursor experiences different. Rich scroll
is captured as a source-stable text anchor plus an offset within the mounted
block. Source retains its checked x/y scroll and Preview retains its semantic
top-level item position. Switching modes restores these existing coordinates;
it does not synthesize a pixel ratio between unlike surfaces.

Outline activation is mode-specific:

- Edit reveals the accepted Source span in Rich and focuses Rich;
- Preview reveals the accepted render node in Native Preview; and
- Split reveals Source and Preview as available, with Source owning focus for
  explicit fallback editing.

Current-heading ownership follows Rich selection in Edit, Preview visibility
in Preview, and the active pane in Split (Source initially). All reveal events
are checked against the accepted document revision/generation before use.

## Product actions, link editing, and resources

Native Edit-menu commands route through a Shell-owned adapter rather than
aliasing all commands to Source. Undo, Redo, Cut, Copy, Paste, and Select All
target the active Rich editor in Edit, the focused Source editor in Split, and
no mutable editor in Preview. Find remains Source Editor functionality: invoking
it from a product document reveals/focuses Source in Split instead of claiming
that Rich has a separate search implementation.

A Rich link-edit request opens one Shell-owned overlay bound to the requesting
session, source selection, and current link descriptor. While it is open,
generic edit-menu routing is disabled so another tab or editor cannot receive
the operation. Confirming produces the existing exact Rich link transaction;
canceling leaves source unchanged.

Relative images reuse the bounded local-image loader already established for
Preview. Rich emits a revision/node/span/resource ticket; the Shell resolves
the current file-backed document directory and runs the loader off the GPUI
thread. Completion is accepted only while the same session and Rich entity
still own the ticket. Path/root changes clear Rich request and decoded-handle
state so local images are requested relative to the new identity. Rich never
reads the filesystem, decodes bytes, or accesses the network.

## Large-document behavior

Rich continues to mount only visible blocks plus bounded overdraw. Parser work
and local-image loading remain background jobs. Giant paragraphs, fenced code,
tables, and ambiguous blocks use the Step 11C bounded safe fallback instead of
allocating one permanent GPUI View or shaping an unbounded literal.

The integration does not call `materialize_text()` from Rich input, layout, or
paint. A 10 MiB document retains one Rope-backed source and shared immutable
parser/render products; it is not duplicated once for each mode. Step 14 owns
machine-specific performance benchmarks.

## Deliberate boundaries

Source-only remains available only as a clearly marked Developer surface.
Split intentionally means Source + Preview, not Rich + Preview. Table cells,
Raw HTML, Mermaid, PlantUML, and unsafe/oversized structures remain inert
fallbacks with an explicit route to Split. Remote image fetch, attachment
insertion/copying, rich table editing, and full native visual/IME validation
are outside this integration step.

See `EDIT_PREVIEW_SPLIT_MODES.md`, ADR 032,
`RICH_EDITOR_ARCHITECTURE.md`, `APPLICATION_STATE.md`, and
`STEP_11D_HANDOFF.md`.
