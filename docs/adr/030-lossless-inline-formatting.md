# ADR 030: Lossless Inline Formatting

## Status

Accepted for Step 11B, subject to the independent gate recorded in
`STEP_11B_HANDOFF.md`.

## Context

The Rich Editor hides Markdown markers but must preserve the source bytes and
syntax choices that users already have. Formatting a semantic rich tree and
serializing the enclosing paragraph would normalize delimiters, escapes,
nested nodes, and whitespace. Empty delimiter insertion for a collapsed caret
also creates invalid transient source and breaks IME history semantics.

## Decision

Inline formatting is expressed by a pure `FormattingPlanner`. It consumes a
revision-matching document snapshot, parsed source maps, the directional
selection, and a typed command. It returns an exact multi-edit transaction and
post-edit source selection, or a typed non-applicable result. The planner has no
`DocumentBuffer` mutation capability.

Existing syntax can be removed only from exact `MarkerMap` spans owned by one
matching inline node. Added syntax uses documented default delimiters after a
conservative CommonMark flanking check. Uncertain adjacency, missing or
ambiguous markers, cross-block selection, and unsupported nodes request Split
before any edit. The proof covers the complete owning block: delimiter markers
outside the selected node's exact ancestor chain are treated as an unproved
CommonMark reassociation risk. A single depth-capped Parsed/Render lockstep
walk and a single marker scan keep that proof linear and allocation-free.
Inline-code fences are derived from the selected literal's longest backtick
run. Simple inline links are the only editable link form; reference links,
titles that cannot be delimited exactly, and ambiguous destinations remain
source/Split work.

Collapsed formatting is represented by a renderer-state
`PendingInlineFormat`, not empty Markdown source. The first committed input
creates one transaction; marked IME updates remain transient, and the explicit
commit creates one history unit. Copy and Paste use plain text. Cut is allowed
only after all selected visual bytes are proven safe source bytes.

## Source-preservation consequences

- Existing `_` and `__` delimiter choices are not rewritten.
- Removing an inner format leaves outer and sibling syntax byte-identical.
- Selected label/code bytes, Unicode, NUL, escapes, and unrelated paragraph
  bytes are never serialized or normalized.
- The same document transaction/history, dirty, save, Recovery, and watcher
  paths continue to observe Rich edits.
- A bounded optimistic patch may keep the current projection responsive, but
  only a matching accepted parse becomes the next structural authority.

## UI boundary

The Rich Editor emits a typed link-edit request with source geometry and an
optional exact descriptor. `umark-ui` presents transient controls and returns a
destination; it does not parse Markdown or own document text. The editor stores
the destination verbatim but never opens it. Existing Preview policy remains
the only URL-execution boundary.

## Rejected alternatives

- **Serialize the inline or paragraph tree:** rewrites unrelated source.
- **Guess delimiter spans from visible text:** loses exact source identity.
- **Insert empty markers at a caret:** creates invalid transient syntax and
  multiple IME/Undo units.
- **Parse synchronously after commands:** blocks the input loop.
- **Put link parsing or transactions in UI:** duplicates editor policy and text
  authority.
- **Treat parser success as post-hoc delimiter validation:** mutates before the
  operation is proven safe.

## Follow-up

Step 11C builds block operations over the same exact-source planning boundary.
Step 11D wires the Rich surface into formal application modes. Parser or GPUI
upgrades must revalidate marker completeness, delimiter safety, virtual UTF-16
composition, single-unit Undo, and the 10 MiB no-reserialization proof.
