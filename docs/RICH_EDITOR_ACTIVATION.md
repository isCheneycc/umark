# Rich Editor Activation

## Product rule

A pointer click may focus, select, or activate one parser-proven Rich editing
unit. It may not change the document mode by accident. Split editing requires
explicit intent: a double click on an unsupported structure or the existing
`Edit in Split` product command.

The activation decision is typed and side-effect free:

```text
FocusedSyntaxUnit found             → Activate(unit)
MissingSemanticUnit / MissingOwner  → NoEditableUnit
UnsupportedStructure                → RequiresSplit(source_span)
```

`activate_focused_syntax_region` consumes and returns this decision, but never
emits `RequestEditInSplit`. The pointer handler owns the click-count policy.

## Pointer routing

The final mounted-frame routing order is:

1. structured atomic controls and native table surfaces;
2. exact shaped-text hit testing;
3. a mounted `FocusedSyntaxHitTarget` for Paragraph, Heading, List Item, Quote
   Paragraph, Fenced Code, or Thematic Break visual rows;
4. `NoEditableUnit`.

Each hit target stores only block identity, an exact source span, unit kind,
semantic depth, and final window-space line bounds. Its horizontal extent runs
from the shaped content inset to the current viewport edge. This permits the
right-side blank area of the same visual row to select that row's semantic
unit without guessing from a nearby source offset. A y-coordinate outside the
row does not match it. Overlapping nested rows prefer the deepest semantic unit
and then the smallest exact span.

Vertical gaps, outer List whitespace, and the area after the final item are
`NoEditableUnit`. They never activate the following unit, create no document
revision, and add no Undo item.

The mounted row is authoritative when a source offset is visually ambiguous.
In particular, the right edge of the previous row, its exclusive source end,
and its virtual `BlockSeparator` cannot reveal the next row's marker merely
because both positions map near the same canonical boundary.

## Keyboard routing

Collapsed horizontal and vertical movement carries the exact destination
block together with the Selection head. Entering a parser-proven destination
activates its Focused Syntax presentation, including an atomic inline image's
source spelling and fenced-code markers. Extended selection keeps the existing
selection path and does not collapse to a focused unit.

Selection-head affinity remains significant at boundaries: `Before` stays on
the preceding side, `After` at a previous exclusive end belongs to separator
or gap space, and only a mounted destination row may disambiguate entry into
the next unit.

## Viewport policy

Pointer activation and explicit navigation have different viewport intent:

```text
visible pointer click  -> EnsureVisible
programmatic focus     -> PreserveViewport
Outline/navigation     -> AlignTop
```

A visible pointer click does not pin the new caret to its former window Y
coordinate while Focused Syntax changes local block height. If the final caret
remains inside the 16 px safe viewport, the correction delta is exactly zero.
Only a caret that genuinely leaves the safe viewport receives a minimal
correction. This keeps the visible document stationary when moving the caret
between a paragraph and a fenced-code block.

`RichViewportRevealDiagnostic` records the policy, source anchor, current and
requested scroll values, correction delta, maximum, and whether scrolling
changed. It contains no document text.

## Unsupported structures

Table, raw HTML, front matter, Mermaid/PlantUML, raw/read-only fallbacks, and
giant bounded fallbacks remain non-editable in Rich mode. A thematic break is
a Focused Syntax unit: click or collapsed keyboard entry reveals the exact
marker (`---`, `***`, `___`, or spaced equivalents) in place of the divider.

- Single click selects or focuses the exact structure and stays in Edit mode.
- Double click emits one `RequestEditInSplit` for the exact source span.
- The explicit `Edit in Split` command remains available.

Selection mapping misses, semantic gaps, whitespace, dragging, and IME
candidate geometry never request a mode change. A composition in progress may
continue only inside its already active unit; attempts to change units are
rejected observably until the composition commits or cancels.

## State and safety

Activation changes presentation state only. It does not modify canonical
Markdown, increment `DocumentRevision`, create an Undo item, create a second
`DocumentBuffer`, or depend on `umark-source-editor`. Viewport preservation and
bounded two-pass reflow remain the V1C/V1D mechanisms.

Diagnostics contain operation class, source span, unit identity, and geometry
only. They never retain Markdown or IME text.
