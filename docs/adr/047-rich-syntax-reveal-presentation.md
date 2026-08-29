# ADR 047: Rich Syntax Reveal Presentation

- Status: Accepted
- Date: 2026-08-28
- Baseline: `39f67d4f327aaf301bf365c7d1a40eed5f76a7c1`

## Context

V1A–V1D made an exact Markdown block editable inside Edit mode by replacing the
whole block projection with one raw identity mapping. That preserved bytes and
transactions but discarded the block's Rich presentation. Activating a heading
changed its font metrics to source text, inline styles disappeared, and a list
exposed an unnecessarily large top-level range.

## Decision

Edit mode uses `FocusedSyntaxReveal`. The parser-backed Rich projection remains
the base presentation. A source-bounded local patch exposes exact hidden and
atomic source spelling only in the deepest safe unit and remaps retained Rich
style and semantic regions around those segments.

The safe unit kinds are Paragraph, Heading, ListItem, QuoteParagraph,
FencedCode, and ThematicBreak. At most one unit is active. Long-lived identity
uses `TextAnchor` and re-resolution, never `RenderNodeId`.

`SyntaxMarker` is the sole new required style semantic and derives from the
existing syntax punctuation palette. The task checkbox and fenced-code language
badge are suppressed only where the newly visible source would otherwise
duplicate them.

Tables, raw HTML, front matter, Mermaid, PlantUML, ambiguous structures, and
oversized blocks keep the existing `RequestEditInSplit` contract.

## Invariants

- `DocumentBuffer` is the only editable text authority.
- A patch owns mappings and metadata, not a Markdown string.
- No AST reserialization or whole-document diff is allowed.
- `umark-rich-editor` does not depend on `umark-source-editor`.
- Focus changes are presentation-only and create no revision or Undo item.
- Edits use exact source mapping and one `EditTransaction`.
- Stale parse output cannot replace current projection state.
- V1C bounded reflow and V1D reveal policies remain in force.

## Consequences

Heading, paragraph, inline, list, quote, task, fenced-code, and thematic-break
appearance stays Rich while exact Markdown becomes editable. Marker width can legitimately
change wrapping, but the unit's typography and vertical semantics do not change
merely because it is active.

The projection code is more explicit: semantic subregions and style runs must
be remapped when zero-width markers become visible. This cost is local to one
active owner block and is covered by projection, input, reconciliation,
geometry, and repeated-switch tests.

Complete-source editing remains a separate Split responsibility. Unsupported
structures fail into that explicit product path; no compatibility fallback or
second editor is hidden inside Rich mode.

## Rejected alternatives

- Keep whole-block raw identity replacement: rejected because it destroys Rich
  typography and chooses list units too broadly.
- Serialize a modified Rich AST: rejected because it cannot guarantee original
  Markdown spelling and would create competing text authority.
- Embed Source Editor inside the active block: rejected because it introduces a
  second editor/dependency and incompatible geometry/input ownership.
- Infer marker positions with a text diff: rejected because the projection
  already contains exact parser-proven source mappings.
