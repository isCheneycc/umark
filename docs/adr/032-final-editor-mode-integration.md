# ADR 032: Final Editor Mode Integration

## Status

Accepted for Step 11D.

## Context

Before Step 11D, Umark's real-file product modes were Source, Preview, and
Source/Preview Split. Steps 11A–11C established a source-driven Rich Editor
over the existing `DocumentBuffer`, exact projection/mapping, input and IME,
inline/block transactions, safe fallbacks, and bounded rendering. The Rich
surface still lived outside the formal document session.

Adding it by replacing the document, keeping a second Rich buffer, or
duplicating save/analysis lifecycles would split the source of truth. Adding a
Rich AST serializer would also normalize user Markdown and invalidate the
accepted exact-source design. The product instead needs one stable session
whose existing renderers can be shown in different combinations.

## Decision

The final product modes are:

```text
Edit    -> persistent RichEditor
Preview -> persistent NativePreview
Split   -> persistent SourceEditor + persistent NativePreview
```

Source-only leaves ordinary product chrome and remains a debug/developer
surface. Split continues to be the exact-source escape hatch; it does not
become Rich + Preview.

Every Ready session owns exactly one `Entity<DocumentBuffer>`, one Rich Editor
and one Source Editor over that entity, one Native Preview, and one
`DocumentAnalysisSession`. All are created once. Mode, theme, tab, path,
reload, and responsive-layout changes update those entities in place.

## Parse and reconciliation decision

After the analysis coordinator accepts a completion, the Shell obtains the
accepted `Arc<ParsedDocument>` once. That same Arc updates Rich; its shared
Render Document updates Preview; Outline remains a query of the same accepted
analysis. No consumer starts another parse.

Revision and generation checks happen before fanout. A stale or closed result
updates none of Rich, Preview, or Outline. Composition blocks parse snapshot
publication. An error preserves each last-good consumer, while an affected
optimistic Rich block remains safe/pending until a matching revision arrives.

## Editing and lifecycle decision

Rich and Source events enter one committed-document-change coordinator. Rich
transactions therefore reuse the existing document history, dirty/save-point,
manual Save, Autosave, Recovery, watcher/conflict, termination, and controlled
file-operation paths. There is no mode-specific save or recovery service.

Both editors receive the same explicit editability gate. A same-entity clean
reload synchronizes Source and Rich in place. Save As, Rename, Move, and Trash
retain renderer entities and document identity; path-sensitive Rich image
state is cleared and re-requested under the new file location.

## Presentation-state decision

Source and Rich selections remain independent. Version 4 persistence adds Rich
selection and a source-stable Rich scroll anchor while retaining Source scroll,
Preview semantic scroll, Split ratio/focus, and Outline Source position.

Version 3 is retained as a historical exact DTO. Its modes migrate strictly:
Source to Edit, Preview to Preview, and Split to Split. A missing Version 4
mode defaults to Edit. Parsed/Rich/render state and document contents are never
serialized.

Outline and focus are mode-specific: Edit reveals/focuses Rich, Preview
reveals Preview, and Split coordinates accepted Source/Preview mappings with
Source as the explicit-fallback focus. Source and Preview scroll remain
independent.

## Menu and overlay decision

Native Edit-menu actions route through a Shell-owned, focus-scoped adapter.
They target Rich in Edit or focused Source in Split, and are disabled in
Preview. Find remains Source-owned and reveals Source in Split. Rich link
editing is a session-bound Shell overlay; it cannot silently apply to a newly
active tab and temporarily blocks generic edit routing.

This adapter avoids making Rich depend on `umark-ui` or Source Editor, and
avoids reusing Source action aliases as if they implied a shared renderer.

## Resource decision

Rich relative-image requests reuse the already bounded Preview local-image
loader at the UI/background boundary. Tickets are checked against the current
session and Rich entity. Rich itself retains no filesystem/network authority,
and a path/root identity change clears request/cache state before re-request.

## Consequences

- The formal Edit experience is WYSIWYG while Markdown source remains the
  sole truth.
- Mode switching is cheap and preserves view identity, selection, history,
  dirty state, and accepted analysis.
- Source remains available exactly where structural fallback or Find needs it
  without pretending it is the WYSIWYG Edit surface.
- The application-state schema advances to Version 4 and requires deliberate
  historical migration.
- Rich inherits mature save/recovery/conflict safety instead of creating a
  second lifecycle.
- Independent selections and scroll positions require more bounded DTO state
  but avoid lossy coordinate guessing.

## Rejected alternatives

- **Make Rich + Preview the Split mode:** removes the exact-source escape hatch
  required by safe Table/Raw/giant-block fallbacks.
- **Recreate Views on each mode switch:** loses focus, projection, image cache,
  selection, and makes identity-sensitive stale completion checks fragile.
- **Give Rich a separate document or Rich AST:** splits source truth, history,
  dirty/save, watcher, and Recovery authority.
- **Serialize Rich state back to Markdown:** normalizes unrelated source and
  violates exact-marker preservation.
- **Parse independently for Rich, Preview, and Outline:** duplicates work and
  allows consumers to disagree on revision.
- **Alias all native Edit actions to Source:** routes commands to a hidden or
  inactive renderer and breaks Edit-mode focus semantics.
- **Resolve images inside Rich:** leaks filesystem/network policy into a
  renderer and bypasses the bounded resource lane.
- **Synchronize Source/Preview by raw scroll percentage:** source and semantic
  rendered blocks have no stable proportional geometry.

## Follow-up

Step 12 may add attachment insertion/copying without weakening the local-image
loader. Future Rich Table or diagram editing requires new exact-source planners
and remains outside this mode integration. Step 14 owns performance
benchmarks. Full native IME, candidate-window, focus, menu, theme, and visual QA
remains a required manual acceptance boundary.
