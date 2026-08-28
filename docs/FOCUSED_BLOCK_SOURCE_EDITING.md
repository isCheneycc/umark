# Focused Block Source Editing

## Product behavior

Edit mode keeps every unfocused Markdown block in its parser-backed Rich
presentation. Clicking one losslessly editable block changes only that block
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

## Supported and rejected blocks

Focused source requires parser-proven `LosslessEditable` geometry and a block
below the interactive shaping limit. This covers supported paragraphs, ATX
headings, exact lists, exact block quotes, and closed ordinary fenced code.

The following stay out of focused source and retain the existing Split
fallback:

- tables;
- raw HTML and front matter;
- Mermaid and PlantUML fenced blocks;
- ambiguous markers and `ReadOnlyStructured` blocks;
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
