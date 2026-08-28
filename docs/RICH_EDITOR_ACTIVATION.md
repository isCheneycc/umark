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
3. a mounted `FocusedSyntaxHitTarget` for List Item, Quote Paragraph, or Fenced
   Code visual rows;
4. `NoEditableUnit`.

Each hit target stores only block identity, an exact source span, unit kind,
semantic depth, and final window-space line bounds. Its horizontal extent runs
from the shaped content inset to the current viewport edge. This permits the
right-side blank area of the same visual row to select that row's semantic
unit without guessing from a nearby source offset. A y-coordinate outside the
row does not match it. Overlapping nested rows prefer the deepest semantic unit
and then the smallest exact span.

Vertical gaps, outer List whitespace, and the area after the final item are
`NoEditableUnit`. They retain any currently valid focused region, create no
document revision, and add no Undo item.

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

Table, raw HTML, front matter, Mermaid/PlantUML, thematic break, raw/read-only
fallbacks, and giant bounded fallbacks remain non-editable in Rich mode.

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
