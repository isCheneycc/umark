# Umark Source Highlighting (Tree-sitter)

## Status

Introduced by Step 6D. Completion record:
`docs/STEP_6D_HANDOFF.md`.

## Boundary

Tree-sitter Markdown highlighting is a **source-coloring pipeline only**. It
never replaces `ParsedDocument`, `RenderDocument`, `SourceMap`, or `Outline`
(those remain Comrak's authoritative semantics via Steps 5B/5C), never edits
the document, and cannot affect editing when it fails — failures degrade to
plain body color.

## Pipeline

```text
committed DocumentSnapshot
  → SyntaxCoordinator::prepare   identity bind · coalescing · composition gate
  → SyntaxJob (Send + 'static)   one materialization; background-capable
  → SyntaxCompletion             generation + revision + Arc<[HighlightSpan]>
  → SyntaxCoordinator::accept    Accepted / Foreign / StaleGen / StaleRev / Duplicate
```

- **Incremental parsing**: deliberately full-parse per revision. The
  tree-sitter-md dual-tree model (block tree + per-node inline trees) cannot
  be safely advanced by a single `InputEdit` for both trees; a pseudo-
  incremental update would silently desynchronize inline colors. The spec's
  documented fallback applies: full background parse with strict stale-result
  rejection. A 10 MiB document parses off the UI thread.
- **Composition gate**: snapshots with uncommitted marked text are refused at
  both `prepare` and snapshot construction (`SyntaxError::CompositionActive`);
  no transient bytes ever reach the highlighter.
- **No text retention**: the coordinator stores identities, the latest
  ticket, and accepted spans only.

## Grammar and queries

`tree-sitter-md` 0.5.3 (`parser` feature) supplies the block grammar,
inline grammar, and the official highlight queries
(`HIGHLIGHT_QUERY_BLOCK` / `HIGHLIGHT_QUERY_INLINE`). Because the official
queries leave several required constructs uncaptured, Umark appends a small
supplement per language:

- block: `(info_string)`, `(block_quote_marker)`,
  `(task_list_marker_checked|unchecked)`,
  `(pipe_table_delimiter_cell)` plus literal `"|"`,
  `(html_block)`
- inline: `(html_tag)`, `(entity_reference)`,
  `(numeric_character_reference)`

Query compilation failure is a typed error (`SyntaxError::Query`) and
degrades to plain coloring.

## Class mapping

Capture names never become public API. Nodes map onto
[`HighlightClass`] by node kind, disambiguating the official generic captures
(`punctuation.special` → heading/list markers or thematic break;
`emphasis_delimiter` → emphasis/strong/strike marker by parent kind). Raw
HTML maps to `Html`; escapes and character references to `Escape`. The
full required set is covered: HeadingMarker, HeadingText, EmphasisMarker,
StrongMarker, StrikeMarker, InlineCode, CodeFence, CodeInfo, CodeText,
LinkLabel, LinkDestination, ImageMarker, ListMarker, TaskCheckbox,
BlockQuoteMarker, TableDelimiter, ThematicBreak, Html, Comment, Escape,
Punctuation, Plain.

## Overlap priority

Raw captures overlap (e.g., an entire fenced block versus its delimiters and
info string). Resolution is deterministic: sort by class priority
(`CodeFence` 100 … `Plain` 0), then claim bytes in that order, subtracting
already-covered intervals (`subtract` walks placed spans in start order);
finally adjacent same-class pieces merge. Result: sorted, non-overlapping,
stable.

## Fenced code

Fence markers use `code_fence`, info strings (and the recognized language
name inside them) use `code_fence`/`CodeInfo`, and code content uses
`code_text`. No per-language grammars ship in v0.1; the future
`InjectedLanguageRegistry` hooks in at `SyntaxJob::run` without changing any
public type.
