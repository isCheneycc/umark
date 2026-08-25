# Rich Editor Inline Formatting

Step 11B adds lossless inline-format operations to the source-driven Rich
Editor. Markdown source remains the only text authority: formatting produces
one checked `EditTransaction` against the existing `DocumentSnapshot`; it does
not edit a rich tree or serialize a paragraph.

## Planning boundary

`FormattingPlanner` is pure. Its inputs are a committed snapshot, the matching
`ParsedDocument`, the directional source `Selection`, and a
`FormattingCommand`. It returns an applicable plan, a no-op, or one of the
explicit fail-closed outcomes (`RequiresSplit`, `InvalidSelection`, or
`AmbiguousMarkers`). It never mutates `DocumentBuffer`.

An applicable plan contains the exact source transaction, the directional
selection after the edit, and a bounded inline projection patch. The caller
applies the transaction through `DocumentBuffer`, then requests the existing
background analysis lane. A stale parse or an unprovable marker never becomes
permission to guess.

## Marker policy

New syntax uses conservative defaults:

- strong: `**label**`;
- emphasis: `*label*`;
- strikethrough: `~~label~~`;
- inline code: a backtick run one character longer than the longest run in the
  selected bytes;
- link: `[label](destination)`.

Removing syntax uses only exact spans owned by the matching parsed node in the
`MarkerMap`. Existing `_`, `__`, or longer backtick choices are removed as
found and are never normalized. Nested formatting outside the selected owner
is untouched. Formatting is limited to one `LosslessEditable` Paragraph or ATX
Heading; Raw, Table, Code, multiline, cross-block, reference-link, and
ambiguous-marker cases request Split instead.

Before adding a delimiter, the planner checks the surrounding source bytes,
whitespace and punctuation, delimiter runs, escape context, selected content,
and every inline marker in the owning block. Only marker owners on the exact
semantic ancestor chain may participate; a remote sibling delimiter that could
be reassociated by CommonMark requests Split before mutation. The proof uses a
single fail-closed Parsed/Render lockstep traversal and a single marker scan.

## Inline code and links

Inline-code content is literal. Unicode and embedded NUL bytes pass through
unchanged. When CommonMark requires separation from a leading or trailing
backtick or space, the planner places one source space inside the dynamic
fence; the visible selection continues to represent only the original content.
Bold, emphasis, and strikethrough are not applied inside an inline-code node.

`Cmd+K` requests a UI-owned link editor. The Rich Editor event carries the
source selection and, for a safely recognized simple inline link, an exact
descriptor. The UI owns only transient destination input. Confirmation asks
the pure planner to create or update `[label](destination)` in one transaction;
an empty destination cancels. Removing a simple link deletes its exact label
brackets, destination parentheses, and destination bytes while preserving the
label bytes. Destinations are stored verbatim and are never executed by this
editing path; Preview retains the link-opening safety policy.

## Pending format and platform input

A collapsed Bold, Italic, Strike, or Inline Code command stores
`PendingInlineFormat`; it does not insert empty markers. The next ordinary
committed input emits opening marker, literal replacement, and closing marker
as one document history unit. The active formatted range expands while the
caret remains at its owned boundary. Moving away or pressing Enter clears the
state.

Marked IME updates remain transient document composition and create neither
markers nor history. An explicit composition commit is wrapped once and
produces one formatting transaction/history unit. Escape cancellation restores
the pre-composition state and clears pending formatting without an empty edit.
All platform ranges continue through the visual UTF-16/source UTF-8 boundary
checks established in Step 11A.

## Clipboard

Copy exports visible plain text and omits hidden Markdown markers. Cut writes
the clipboard first and mutates only when every selected visual segment maps
to safe editable source without leaving structural markers orphaned. An unsafe
cut remains a successful copy plus an explicit non-mutating diagnostic. Paste
uses plain text; a single-line paste at the active inline-format boundary uses
the current format, while multiline paste is delegated to block rules rather
than injected as rich HTML.

## Complexity and scope

Planning streams the selected owning block, exact marker spans, and relevant
Rope chunks. The Parsed/Render proof is allocation-free, depth-capped at 128,
linear in the block's inline and marker counts, and rejects structural
mismatches. It does not materialize or reserialize a 10 MiB document. Accepted
parsing, Undo/Redo, dirty state, save, Autosave, Recovery, watcher, and conflict
behavior remain owned by their existing authorities.

Step 11B does not make Lists, Tasks, Quotes, Code Blocks, Tables, or Raw content
structurally editable, and it does not enable the product Edit mode. Those are
Step 11C and Step 11D boundaries.
