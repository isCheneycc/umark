# Focused Syntax Reveal

## Product contract

Edit mode presents Markdown as Rich content. Activating one safe editing unit
does not turn it into a miniature Source Editor. Its existing typography,
spacing, indentation, backgrounds, and semantic chrome remain, while the exact
Markdown markers and source spelling inside that unit become visible and
editable.

Only one unit can be active:

```text
Paragraph | Heading | ListItem | QuoteParagraph | FencedCode
```

Escape hides the markers and returns the unit to its normal Rich presentation.
Activation, Escape, and switching units preserve source-anchored selection and
viewport and create neither a document revision nor an Undo item.

For a normal mouse click, preservation means keeping the already-visible
viewport stationary rather than forcing the clicked caret to retain one exact
screen Y coordinate across local reflow. The pointer path uses
`EnsureVisible`; its delta is zero while the final caret remains within the
safe viewport. Programmatic focus may still use `PreserveViewport`, and only
explicit navigation uses `AlignTop`.

## Projection patch

`focused_syntax_unit_at_source` is the pure resolver. It selects the deepest
parser-proven semantic region and returns a source/revision-local
`FocusedSyntaxUnit`; mouse handling does not reconstruct these rules.

`RichProjection::activate_focused_syntax` creates a local
`FocusedSyntaxPatch`. It does not own Markdown text. Inside the selected span:

- `HiddenMarker` becomes an exact visible source segment;
- `EditableIdentity` stays mapped to the original source and retains Rich
  style runs;
- `AtomicSemantic` exposes its exact source spelling while preserving its
  applicable semantic style;
- marker segments receive `RichStyleKind::SyntaxMarker`;
- semantic regions outside the unit remain unchanged.

The patch stores the remapped visual/source segments, visible marker metadata,
retained style runs, semantic regions, and restore projection required for the
one active owner block. The full Markdown document and a block-sized duplicate
string are never materialized.

## Presentation rules

- Heading marker and content use the same heading font role, size, weight, line
  height, and block spacing. Marker color is quieter, not smaller.
- Paragraph and inline content keep their paragraph metrics and Strong,
  Emphasis, Strikethrough, InlineCode, and Link style runs.
- A list reveals the exact marker for only the active `ListItem`; other items
  retain their semantic bullets.
- A task reveals only its active source marker and suppresses only that item's
  native checkbox to avoid duplication.
- A quote keeps its quote bar and indentation and reveals only the active quote
  paragraph markers.
- A fenced-code unit keeps its code background, border, monospace metrics, and
  horizontal-overflow behavior. Its exact fences and info string are visible,
  so the language badge is omitted only while that unit is active.

The only new theme semantic is `syntax_marker`. It maps to the existing syntax
punctuation color in both Light and Macchiato; no global theme value changes.

## Editing and reconciliation

Focused input uses the normal transaction path:

```text
GPUI EntityInputHandler
→ exact source mapping
→ TextEdit
→ EditTransaction
→ DocumentBuffer
→ unified Undo
```

Selection replacement, grapheme-safe deletion, clipboard input, and IME use
the same source-bounded authorization. Composition commit is one transaction;
cancel is transient. Preview and Outline remain on the existing committed parse
debounce. There is no synchronous Comrak parse.

The active identity is a `TextAnchor` plus unit kind, not `RenderNodeId`. An
accepted parse re-resolves the anchor and installs a new local patch only if the
same safe unit kind is still proven. A stale parse is rejected. Unsafe or
oversized structures return `RequiresSplit` rather than silently broadening
the unit; only a double click or explicit product command performs the mode
change.

## Explicit Split boundary

These structures remain outside Rich editing and require explicit Split intent:

- tables;
- raw HTML and front matter;
- Mermaid and PlantUML;
- ambiguous/pending/raw fallback structures;
- blocks above the bounded interactive shaping limit.

Single click selects or focuses them without switching modes. Double click and
the existing `Edit in Split` command may emit `RequestEditInSplit`. Split
continues to use the existing complete Source Editor. Rich Editor has no
dependency on it and no second `DocumentBuffer` exists.

`MissingSemanticUnit` and `MissingOwner` are geometry misses, not proof of an
unsupported structure. They now produce `NoEditableUnit`. Mounted List Item,
Quote Paragraph, and Fenced Code row bounds extend through the right-side blank
area so that only blank space on the same shaped row may retain that unit.
Vertical gaps and outer block whitespace do nothing beyond focusing the Rich
surface and preserve any valid active region.

## Geometry and observability

V1C's two-pass bounded reflow and V1D's `PreserveViewport`, `EnsureVisible`, and
`AlignTop` policies remain authoritative. Marker width may create a real soft
wrap, but changing state does not reset the block to a default height or swap
its font metrics. Final mounted bounds remain validated as monotonic and
non-overlapping.

Existing diagnostics retain only revision, source-span, block/unit identity,
geometry, and reveal policy. Markdown text and clipboard/IME contents are not
logged.

## Verification

Automated coverage proves heading typography/style retention, exact inline
markers with Rich styles, one-item list/task activation, one-paragraph quote
activation, fenced-code chrome without a duplicate badge, source/revision
identity, exact edit/Undo, stale-parse rejection, Split requests, IME behavior,
viewport preservation, bounded giant-block behavior, single/double-click Split
intent, 50 focus/restore cycles, and 50 alternating pointer clicks without
projection, revision, history, or mode drift.

Native Light/Macchiato appearance, candidate-window placement, typing feel, and
the full 18-item product check remain user-manual in
`docs/STEP_16_MANUAL_QA.md`.
