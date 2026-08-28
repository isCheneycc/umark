# Focused Block Source Editing

## Product behavior

Edit mode keeps every unfocused Markdown block in its parser-backed Rich
presentation. Clicking one parser-proven supported block changes only that block
to its exact Markdown spelling. Heading prefixes, inline emphasis and link
markers, list and quote markers, fenced-code delimiters, original line endings,
Unicode, and whitespace therefore remain directly editable.

Only one block can be source-focused at a time. Focusing or leaving a block is
a presentation change: it does not change the document revision and does not
create an Undo item. Escape returns the block to Rich presentation. Focusing a
different supported block first restores the previous block, then exposes the
new block.

## One text authority

`DocumentBuffer` remains the only editable text authority. `RichEditor` stores
one `FocusedSourceBlock` containing a source anchor, exact source span, document
revision, projection-local index, and parser-backed restore metadata. It does
not retain a block string or a second document string.

Activation replaces the selected block's visual projection with one lazy
identity map over the exact `SourceSpan`. Paint and the platform text-input
handler read the requested slice from `DocumentBuffer` on demand. Other block
projections are unchanged. Leaving an unedited block restores the saved
parser-backed projection without parsing or mutating text.

The long-lived identity is the source anchor, not `RenderNodeId`. After a
committed transaction, its exact anchor transform migrates the anchor and span.
After an accepted background parse, reconciliation finds the new top-level
block through that source anchor and installs a fresh identity projection. A
stale parse revision is rejected before it can replace either Rich or focused
state. If the accepted structure is no longer supported, focused state is
removed safely and the accepted inert/Rich projection remains visible.

## Rendering and input

The focused block uses the Markdown code typography and source palette. Exact
parser-proven marker spans receive `SourceMarker` styling; the underlying text
is still the unmodified document source.

Committed input follows the existing path:

```text
GPUI text input
→ exact visual UTF-16/source mapping
→ one EditTransaction
→ shared DocumentBuffer and unified Undo
→ existing committed parse debounce
→ accepted Rich / Preview / Outline reconciliation
```

Marker edits are allowed only inside the active top-level span. The current
document/projection revision, block identity, UTF-8 scalar edges, grapheme
edges, and large-block budget are revalidated immediately before every edit.
Selection replacement, deletion, newline, clipboard input, Undo, and Redo all
use this same transaction boundary. No synchronous Comrak parse and no
whole-document diff is introduced.

Marked-text updates remain transient and do not reach Preview. IME commit makes
one history unit and triggers the existing committed parse path; cancel restores
the original bytes without history. Composition blocks switching to another
block until it commits or cancels. Candidate-window geometry is computed from
the active exact-source caret.

## Same-frame reflow

Switching Rich → focused source, focused source → Rich, or source block A → B
invalidates only the changed top-level block measurement. Measurements for all
other blocks remain in `BlockViewportIndex`; the current scroll anchor is
retained while that one prefix contribution changes.

Each frame performs a bounded layout:

```text
shape mounted blocks
→ publish measured heights and rebuild the prefix
→ when heights changed, re-plan and shape once more
→ align final origins to the measured prefix
→ validate non-overlapping mounted bounds
→ paint
```

There are at most two shape passes. The second pass is painted only after its
measured prefix has been applied, so the first visible focused frame cannot use
the old 28 px estimate for following blocks. Invalid measurements or
overlapping final bounds record a diagnostic and fail closed instead of
painting ambiguous geometry. Resize and typography changes use the same
bounded path without discarding offscreen measurements.

Accepted parses preserve the height index when the top-level block-kind
sequence is unchanged, invalidate the active block, and clear only frame-local
paint data. A changed block count or changed top-level structure is the only
normal path that recreates the complete estimated index.

## Viewport reveal semantics

Focused-source activation is not navigation. A pointer click on an already
visible block captures the exact `TextAnchor` and its viewport-relative y
before changing the projection. After the final one- or two-pass measurement,
the editor consumes that anchor once, corrects `scroll_y`, clamps it to the
valid document extent, and re-aligns the final layouts without another shape
pass. Rich → source, source → Rich, and source A → B therefore preserve the
clicked location instead of aligning the block to the top.

Reveal intent is explicit:

- `PreserveViewport` is used for pointer activation and focused presentation
  switches.
- `EnsureVisible` is used for keyboard movement, committed input, Undo/Redo,
  and IME. It scrolls only the missing distance outside a 16 px safe area.
- `AlignTop` is reserved for Outline, fragment navigation, and explicit
  restored-heading requests.

`align_source_span_to_top` documents this navigation-only contract.
`reveal_source_span` remains a compatible explicit-navigation wrapper; neither
is called by ordinary pointer selection. The source anchor, never a
`RenderNodeId`, remains the identity across projection reconciliation.

## Supported and rejected blocks

Focused source requires a parser/render identity match, a supported top-level
block kind, and a block below the interactive shaping limit. This covers
paragraphs, headings, a complete top-level list (including multiline lists),
block quotes, and closed ordinary fenced code. A multiline list may use
`ReadOnlyStructured` Rich presentation, but its exact parser-proven top-level
source span can still safely become the one focused source block.

The following stay out of focused source and retain the existing Split
fallback:

- tables;
- raw HTML and front matter;
- Mermaid and PlantUML fenced blocks;
- unsupported or ambiguous `ReadOnlyStructured` blocks;
- `RawFallback` and pending/inert structures;
- blocks above the bounded interactive size.

An explicit request or the existing unsupported-block interaction emits
`RequestEditInSplit` with the exact source span. This does not construct a
Source Editor inside Rich Editor. `umark-rich-editor` has no dependency on the
`umark-source-editor` crate.

## Verification

Focused tests cover Rich → exact source → Rich for headings and formatted
paragraphs, exact list/quote/fence markers, activation identity, block
switching without history, marker replacement, one-transaction Undo,
reconciliation, stale parse rejection, invalid-span/structure recovery, IME
commit and cancel, candidate bounds, unsupported Split requests, and the giant
block fallback.

The product-shell integration test additionally proves that focused Rich input
advances the shared document once, then updates the existing Preview and
Outline through the normal parse debounce; Undo reconciles both back. Existing
exact 10 MiB Rich projection tests retain a bounded mounted-block plan, and a
single giant block is rejected from focused source rather than shaped into a
second editor.

V1C additionally covers local measurement invalidation, prefix generations,
same-frame multiline-list reflow, monotonic mounted origins, non-overlapping
bounds, and preservation of unrelated block measurements. The controlled
first-frame measurement was 96 px in Rich presentation, 80 px as exact focused
source, and 80 px for both the focused bottom and following-block top.

V1D adds minimal-scroll pure geometry, visible middle/top/bottom boundary
coverage, Rich/source restoration, explicit AlignTop navigation, ordinary
Selection policy checks, and 50 alternating focused-block activations. The
middle-viewport anchor remained at y = 312 px with `scroll_y = 192 px` before
and after activation; no revision or Undo item was created.
