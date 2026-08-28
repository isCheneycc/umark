# Focused Block Source Editing

## V1E status

The former whole-block `FocusedSource` presentation is retired from the Edit
product path. Edit mode now uses **Focused Syntax Reveal**: the active safe
editing unit keeps its Rich typography and semantic chrome while its exact
Markdown markers and source spelling become visible and editable.

This document remains as the history of the V1A–V1D focused-block work. The
current contract is `docs/FOCUSED_SYNTAX_REVEAL.md` and the architectural
decision is `docs/adr/047-rich-syntax-reveal-presentation.md`.

## Preserved V1C and V1D guarantees

V1E changes presentation composition, not the accepted geometry and navigation
model:

- only the affected top-level block measurement is invalidated;
- prepaint uses at most two bounded shape passes;
- unrelated measured heights remain in `BlockViewportIndex`;
- final mounted bounds must remain monotonic and non-overlapping;
- pointer activation uses `PreserveViewport`;
- keyboard, committed input, Undo/Redo, and IME use `EnsureVisible`;
- Outline and explicit navigation use `AlignTop`;
- the source anchor, never `RenderNodeId`, remains the cross-revision identity.

The visible marker width may cause a genuine soft wrap. It must not change an
H2 into paragraph metrics, discard list indentation, remove quote chrome, or
replace a fenced-code block with ordinary source typography.

## One text authority

`DocumentBuffer` remains the only editable text authority. Focus activation
does not create a second document, retain a Markdown block string, synchronously
parse with Comrak, or add a dependency from `umark-rich-editor` to
`umark-source-editor`.

Committed input continues through the existing exact mapping and transaction
path:

```text
GPUI text input
→ exact visual UTF-16/source mapping
→ one EditTransaction
→ shared DocumentBuffer and unified Undo
→ existing committed parse debounce
→ accepted Rich / Preview / Outline reconciliation
```

## Safe editing units

The pure resolver chooses the deepest safe unit at the source offset:

```text
Paragraph | Heading | ListItem | QuoteParagraph | FencedCode
```

A list reveals only the active item. A task reveals only the active item's
marker and suppresses only that item's native checkbox. A quote reveals only
the active quote paragraph while retaining the quote bar. A fenced block is one
unit because its delimiters, info string, and content are structurally coupled.

Tables, raw HTML, front matter, Mermaid, PlantUML, ambiguous structures, raw
fallbacks, and oversized blocks continue to emit `RequestEditInSplit`. Split
still owns the complete Source Editor.

## State and failure policy

At most one `FocusedSyntaxRegion` exists. Activation, Escape, and unit switching
are presentation changes: they do not change the document revision or create an
Undo entry. A composition must finish or cancel before switching units.

After an accepted parse, the source anchor relocates the active unit and the
pure resolver proves its new kind and span. Stale revisions are rejected. If
the structure is no longer safe, the focused state is removed and the accepted
Rich/inert projection remains authoritative. Errors are not converted into a
second editing path.

## Historical root causes retained

V1C fixed first-frame overlap caused by resetting every measured block to the
28 px estimate during focus activation. V1D fixed viewport jumps caused by
routing an ordinary pointer activation through the AlignTop reveal path. V1E
continues both corrections and no longer performs whole-block raw identity
replacement, so the H2/paragraph typography collapse that prompted V1E is
removed at its source.
