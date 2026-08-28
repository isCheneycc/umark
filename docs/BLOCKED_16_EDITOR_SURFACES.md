# Step 16 Editor Surface Blocker

## Status

Resolved in the local Step 16C-V1A implementation; manual candidate validation
remains required before either failed item in `STEP_16_MANUAL_QA.md` can change
state.

## Baseline

- Commit: `95655e4ad369a9b0a90a7f7bb353c16c9ed989e5`
- Commit subject: `feat(ui): redesign native editor shell`
- App under test: `target/distribution/Umark.app`
- Manual observation: Preview rendered normally; Edit was blank; Split showed
  the Source toolbar and Preview, but the Source Editor body was blank.

The existing local screenshots preserve the reported failure shape:

- `target/ui-qa/mode-edit.png`
- `target/ui-qa/mode-split.png`

These screenshots predate the final title-bar styling in the baseline commit;
they are evidence of the editor-surface failure only, not pixel evidence for
the final title bar. The baseline failure itself was reconfirmed by the manual
report that opened this blocker.

## Safe diagnostics

The diagnostic path records geometry, entity identity, byte count, and
revisions only. It never logs Markdown text.

The actual GPUI test viewport was 1920 × 1080 logical pixels.

### Source before

```text
DocumentSourceSurface root = 1920 × 1080
toolbar content bounds = 1920 × 39 (40 px fixed toolbar including border)
editor lane = 1920 × 1040
source-editor-container = 1920 × 0
SourceEditor custom viewport = 1920 × 0
DocumentBuffer len_bytes = 17
Document Revision = 0
SourceEditor Entity = present and unchanged
classification = L2 — Editor custom Element bounds were zero
```

The outer lane had the correct remaining height, while the container relied on
`flex_1` inside a non-flex menu-adapter parent. The custom element therefore
received zero height.

### Source after

```text
DocumentSourceSurface root = 1920 × 1080
toolbar content bounds = 1920 × 39 (40 px fixed toolbar including border)
editor lane = 1920 × 1040
source-editor-container = 1920 × 1040
SourceEditor custom viewport = 1920 × 1040
```

The root now has both zero minimum dimensions, the body owns the remaining
height through `flex_1`, and the menu-adapter child has an explicit 100% × 100%
contract.

### Rich before

The product shell installed the accepted parse before this measurement.

```text
rich menu adapter = 1683 × 1038
rich viewport wrapper = 1683 × 1038
RichEditor custom viewport = 1683 × 0
DocumentBuffer len_bytes = 32
Document Revision = 0
accepted ParsedDocument Revision = 0
projection.is_some() = true
RichEditor Entity = 22v1
mounted block count = 1
classification = L2 — Editor custom Element bounds were zero
```

The parse, projection, and entity were present. The Rich Editor render root did
not claim its parent's height, so its 100%-height custom element resolved to
zero even though both shell wrappers were non-zero.

### Rich after

```text
rich menu adapter = 1683 × 1038
rich viewport wrapper = 1683 × 1038
RichEditor custom viewport = 1683 × 1038
Document Revision = 0
accepted ParsedDocument Revision = 0
projection.is_some() = true
mounted block count = 3
RichEditor Entity = 22v1 (unchanged)
```

The formal Rich Editor now declares its reusable fill contract explicitly:
100% width and height, zero minimum dimensions, and clipped overflow. No new
Rich Editor, Source Editor, Preview, or DocumentBuffer is created.

## Split after

At a 70% Source ratio:

```text
Source surface = 1177.5 × 1038
Source editor lane = 1177.5 × 998
SourceEditor viewport = 1177.5 × 998
Preview viewport = 408.5 × 1038
```

Changing the ratio to 30% retained non-zero Source and Preview viewports and
preserved the exact DocumentBuffer, SourceEditor, RichEditor, and Preview
entity identities. A Source transaction advanced the document by one
revision; the existing committed parse debounce updated Preview and Outline;
Undo removed the new heading and reconciled Preview again.

## Resolution

- Source: replace the full-height sibling body with a remaining-height flex
  lane, then give the Source Editor container an explicit fill contract.
- Rich: keep the shell wrapper and give the reusable Rich Editor render root an
  explicit fill contract.
- Keep low-cost bounds accessors and layout tests. No high-frequency logging
  remains.
- Preview remains the existing NativePreview entity and data flow.

Manual QA items 74 and 76 remain `Failed` until the named local candidate is
opened and both behaviors are rechecked by a person.

## V1C Source overflow root cause and correction

The visible Source surface exposed a second, independent geometry defect after
the zero-height container was fixed. Static inspection and the Debug geometry
trace confirmed the pre-fix frame contract:

```text
line.origin.x = whole SourceEditor element left
text paint origin = line.origin.x + 12 px - horizontal scroll
gutter = whole element left .. computed gutter width
horizontal clamp viewport = whole SourceEditor element width
text ContentMask = absent
gutter ContentMask = absent
```

Consequently the source text began underneath the line-number gutter and a
no-wrap line could paint beyond the Source pane into the Split divider and
Preview. Caret, selection, hit testing, and candidate bounds also did not all
consume the same horizontal-scroll transform.

V1C introduces one `SourceViewportGeometry`. For an element at x = 0 with a
single-digit 23.4 px gutter, its partition is now:

```text
gutter bounds  = 0.0 .. 23.4
divider bounds = 23.4 .. 24.4
text bounds    = 24.4 .. element.right
line base x    = 24.4 - horizontal_scroll
text start x   = 24.4 + 12.0 - horizontal_scroll
```

The exact gutter width varies only with line-count digits and the configured
editor typography. Debug builds emit bounds, first-line x, horizontal scroll,
widest shaped width, clip width, caret, and candidate rectangles without
logging document text. Text-bearing primitives paint under the text mask;
gutter background and line numbers paint under the gutter mask. Horizontal
clamping now uses the text width after both 12 px insets, and resize or Split
divider changes reclamp the retained offset before the frame is painted.

## V1C Focused Block overlap root cause and correction

Focused source activation and restoration previously called `reset_blocks`,
which replaced every measured Rich block height with the 28 px default. The
same prepaint pass shaped the expanded exact-source block against that prefix,
updated the height index, and only notified a later frame. Paint still consumed
the layouts positioned with the old prefix, so the focused bottom could extend
past the following block's top during the first visible frame.

The controlled multiline-list trace captured:

```text
Rich height before focus        = 96 px
focused invalidation estimate   = 28 px
focused shaped height           = 80 px
recorded height after pass 1    = 80 px
following top before pass       = 28 px
following top after pass        = 80 px
prefix generation               = 2 → 3
pass 2 measurement_changed      = false
focused bottom                  = 80 px
following top                   = 80 px
overlap                         = false
```

V1C retains measurements for unrelated blocks and invalidates only the block
whose Rich/source presentation changed. Prepaint shapes and measures once,
then performs one bounded re-plan/shape pass when the prefix changed. It aligns
final origins to the measured prefix and validates all mounted bounds before
building structured paint. A measurement error or overlap is recorded and
fails closed; it cannot enter an unbounded notify loop.

## V1D Focused Block viewport jump root cause and correction

The V1C reflow retained `scroll_y` through activation and local measurement
invalidation. A separate integration event then discarded that preservation:

```text
pointer activation
→ activate_focused_source_block
→ RequestRevealSelection
→ Shell
→ reveal_source_span(selection)
→ scroll_y = focused block top
```

`RequestRevealSelection` incorrectly combined ordinary pointer activation,
keyboard/IME caret visibility, and explicit Outline navigation. The last step
therefore changed a visible middle-of-viewport click into an AlignTop request.
The operation changed neither document revision nor Undo history, but it made
the viewport appear to jump.

V1D makes the policies explicit: `PreserveViewport`, `EnsureVisible`, and
`AlignTop`. Pointer activation captures the exact source anchor and its
viewport-relative y before changing the projection. After V1C's final measured
layout, one bounded correction restores that anchor and then re-aligns existing
layout origins; it never adds a third shape pass. Keyboard, committed input,
Undo/Redo, and IME use a pure minimal-delta EnsureVisible calculation with a
16 px safe margin. Outline keeps the intentional AlignTop path and no longer
depends on an ordinary Selection event.

The controlled middle-viewport evidence was:

```text
source anchor window y before focus = 312 px
scroll_y before focus               = 192 px
source anchor window y after focus  = 312 px
scroll_y after focus                = 192 px
document revision changed           = false
Undo item created                   = false
```

Fifty alternating activations bound every per-activation anchor error to at
most 1 px, accumulated no correction error, retained monotonic non-overlapping
block origins, and kept scroll inside `0 ... max_scroll`. The temporary
diagnostic recorded only geometry, block/source identities, and reveal policy;
no Markdown text was logged, and no high-frequency runtime trace remains.

## V1E Rich typography loss root cause and correction

The V1A–V1D focused path replaced the complete selected top-level projection
with one `EditableIdentity` source map, replaced its style runs with source
marker styling, and removed its semantic regions. Exact bytes remained safe,
but a heading necessarily lost heading metrics, inline styles disappeared, and
selecting one list item activated the whole top-level list.

V1E removes that whole-block raw replacement from the Edit product path. The
pure `focused_syntax_unit_at_source` resolver selects the deepest safe
Paragraph, Heading, ListItem, QuoteParagraph, or FencedCode unit. A local
`FocusedSyntaxPatch` makes only hidden/atomic source spelling visible, remaps
the existing Rich style runs, and retains semantic regions and chrome outside
the exact unit. The active task checkbox and fenced-code language badge are
suppressed only where the visible source would duplicate them.

The correction preserves the accepted V1C two-pass bounded reflow and V1D
reveal policies. It adds no second document, block string, synchronous parse,
AST serialization, or Rich-to-SourceEditor dependency. Stale parse and unsafe
structure decisions remain explicit; tables, raw/front matter, diagrams, and
oversized blocks still request Split.

## V1F Code/Table wheel dead-zone root cause and correction

The Rich wheel handler formerly selected horizontal whenever `delta.x` was
nonzero. Once a Code/Table block was found, it returned regardless of real
overflow or offset movement. Normal trackpad x noise could therefore prevent a
y-dominant event from reaching document scrolling.

V1F establishes a pure 1.25 axis-dominance rule gated by real overflow and
separates intent from consumption. Horizontal returns only after the block
offset changes. No-overflow, clamped-boundary, and unchanged-offset mixed
events fall through to vertical; pure horizontal boundary input remains a
no-op. Code and Table retain their real horizontal lanes and no nested vertical
surface or animation is added.

The last bounded diagnostic records deltas, Shift, target kind, horizontal
geometry, chosen axis, and vertical before/after without retaining document
text. Actual GPUI tests cover 100 continuous Code events and independent wide
Table vertical/horizontal routing.

## V1G accidental Split root cause and correction

The focused activation path previously collapsed three distinct outcomes into
one side effect:

```text
MissingSemanticUnit | MissingOwner | UnsupportedStructure
→ RequestEditInSplit
```

For a List, a click on unowned whitespace can legitimately lack a semantic
child even though the List is safe in Rich mode. This was the precise cause of
normal browsing unexpectedly replacing Edit with Split.

V1G introduces a pure typed activation result. Missing semantic/owner evidence
is now `NoEditableUnit`; an actually unsupported structure is
`RequiresSplit`. The activation routine itself cannot emit a product mode
change. Final shaped row geometry supplies exact right-side blank targets and
keeps vertical gaps unowned. Unsupported structures select on single click and
request Split only on double click or the existing explicit command.

Giant-block drag and IME candidate paths also stopped emitting implicit Split
requests. The correction changes no Markdown, revision, Undo history, viewport
policy, parser semantics, buffer ownership, or Source Editor dependency.
