# Rich Projection and Position Mapping

`RichProjection` is a revision-qualified, renderer-facing view of one
`DocumentBuffer`. It is rebuilt from a matching `ParsedDocument`; it is not a
format that can be saved or independently edited.

## Segments

Each block owns a `VisualSourceMap` made of checked segments:

- `EditableIdentity`: visual bytes equal the exact source slice; grapheme
  boundaries may be edited.
- `AtomicSemantic`: a decoded entity or escape is displayed semantically, but
  only its two outer source anchors are addressable.
- `HiddenMarker`: an exact `MarkerMap` span with zero visual width; anchor bias
  decides whether a source point maps before or after it.
- `BlockSeparator`: one platform-visible separator mapped to the explicit
  anchor between adjacent blocks.
- `SyntheticReadOnly`: bounded presentation that cannot be rewritten by Rich
  operations.

The implementation never derives marker geometry from a full-document diff.
Missing, duplicate, stale, or ambiguous marker evidence downgrades the owning
structure to read-only or raw fallback.

## Paragraph and Heading policy

Paragraph inline trees are strictly zipped with render inlines by snapshot
node ID and kind. Literal source/semantic equality becomes identity. Decoded
values become atomic. Exact emphasis, strong, strike, link, and code markers
may be hidden while their contents retain style; unsupported raw content stays
inert.

An editable heading must be a lossless H1-H6 ATX heading with exactly one
verified prefix, no Setext underline, and no closing sequence. The prefix
length must match the semantic level. The source gap after the prefix is hidden
only after proving it contains permitted ASCII whitespace. Setext, closing-ATX,
and incomplete headings are structured read-only blocks. Empty documents and
terminal empty lines use an anchor-backed synthetic insertion block instead of
inventing a parser node ID.

## Typed coordinates

`VisualUtf8Offset`, `VisualUtf16Offset`, and `VisualRange` cannot be mixed with
source offsets. Per-block UTF-8 and UTF-16 prefix lengths provide logarithmic
block lookup without constructing a visual-document string. Source-to-visual
and visual-to-source conversions validate exact scalar, segment, atomic, and
document boundaries. `text_for_range` allocates only the requested range.

Selections remain directional source `Selection` values. Reconciliation keeps
those anchors, validates the incoming revision, rebuilds snapshot-local IDs,
and resolves the old scroll anchor by top-level source start. A safe edit wholly
inside one identity segment may receive an immediate optimistic patch. Marker,
atomic, cross-block, or structural edits switch the affected block to an
observable pending-reparse state until a matching accepted parse arrives.

## Complexity

- Prefix lookup: logarithmic in projected block count.
- Mapping within a block: logarithmic or bounded by that block's segment count.
- Local text extraction: proportional to the requested visual/source slice.
- Projection rebuild: proportional to the accepted parsed structure.
- Render/layout memory: bounded to visible blocks, overscan, and the active
  composition block.

No input-path operation materializes the complete Markdown source or complete
visual document.
