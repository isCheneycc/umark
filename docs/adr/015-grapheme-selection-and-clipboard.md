# ADR 015: Grapheme-Safe Selection, Editing, and Clipboard

## Status

Accepted on 2026-08-21 by Step 6C. The verification record is
`docs/STEP_6C_HANDOFF.md`; resolve the completion commit with
`git log -1 --format=%H -- docs/STEP_6C_HANDOFF.md`.

## Context

Step 6B delivered the formal document-backed editor, but caret movement,
deletion, and clipboard behavior were deliberately absent. Naive
implementations move and delete by Unicode scalar or byte, which corrupts
Emoji (supplementary pairs), flags (Regional Indicator pairs), ZWJ families,
combining sequences, keycap/skin-tone/variation sequences, and CRLF. The
workspace also had no chunk-level API for bounded context around an offset:
word and grapheme algorithms need neighbors without materializing 10 MiB.

## Decision

1. **One pinned segmentation dependency.** `unicode-segmentation = 1.12.0`
   (exact) becomes a production dependency of `umark-source-editor` only. No
   other crate may use it; the internal crate graph gains no Umark edge.
2. **Narrow document chunk API.** `umark-document` gains
   `chunk_at_utf8(offset) -> (&str, Utf8Offset)` and
   `chunk_beginning_at_utf8(offset)` on both `DocumentBuffer` and
   `DocumentSnapshot`. They are renderer-neutral, expose no Ropey type, and
   cost O(log N). This is the sanctioned extension path ADR 007 reserved.
3. **Grapheme engine.** `GraphemeEngine` drives `GraphemeCursor` with chunk
   feeding for `PreContext`/`NextChunk`, snaps non-scalar offsets outward
   first, and exposes at-or-before/at-or-after boundary queries plus cluster
   expansion. CRLF is one cluster; document edges are exact; nothing
   materializes.
4. **Word policy is explicit.** UAX #29 segments; whitespace runs are one
   transparent segment for Option+arrows; punctuation stops; CJK ideographs
   segment per character (plain UAX #29 — dictionary grouping is a documented
   non-goal). Double-click selects the raw segment. Windows grow on demand.
5. **Deletion is cluster-atomic and history-atomic.** Backspace/Delete expand
   to whole clusters or the whole selection, apply one `EditKind::Delete`
   transaction, and refuse during composition. One user gesture is one undo
   unit.
6. **Navigation semantics.** macOS movement table (grapheme arrows, desired-x
   vertical motion, line/document edges, word movement, Cmd+A) implemented
   against a `VisualXProvider` so the algorithm is testable without a window.
   Caret positions are always resolved boundaries.
7. **Mouse.** Shift+Click extends; drag keeps an anchor and updates the head
   from shaped-frame hit testing with edge autoscroll; double/triple click
   select word/line. Composition clicks only focus.
8. **Clipboard atomicity.** Cut stages the copy, writes, and deletes only on
   write success — a clipboard failure cannot destroy text. Paste is one
   transaction; NUL and newlines pass through; empty clipboard is an explicit
   no-op. The platform seam is trait-abstracted so failure atomicity is
   unit-tested with fakes.

## Consequences

- Editing correctness no longer depends on scalar arithmetic anywhere in the
  editor path.
- `umark-document` gained two public methods; its dependency set is unchanged
  and Ropey stays private.
- CJK double-click selects one ideograph (plain UAX #29); dictionary-based
  CJK word grouping remains future work and is documented, not hidden.
- Clipboard failure reporting depends on the locked GPUI API, which reports
  no failure for plain-text writes today; the trait seam keeps the atomicity
  contract enforceable the moment the platform reports failures.

## Verification

`docs/STEP_6C_HANDOFF.md` records the full gate: 114 source-editor tests
(flag/ZWJ/combining/keycap/skin-tone/variation/CRLF deletion, chunk-boundary
clusters, 10 MiB mid-document operations, navigation matrix with synthetic
geometry, clipboard atomicity), workspace totals, clippy `-D warnings`,
rustdoc `-D warnings`, unchanged GPUI pins, the reflected graph check, and
FFI F1 arm64/macOS 14.0.
