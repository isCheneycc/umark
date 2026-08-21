# ADR 014: Document-backed Formal Source Editor

## Status

Accepted on 2026-08-21 by Step 6B. The verification record is
`docs/STEP_6B_HANDOFF.md`; resolve the completion commit with
`git log -1 --format=%H -- docs/STEP_6B_HANDOFF.md`.

## Context

ADR 004 chose the public low-level GPUI input path over the
`gpui-component` Editor. Steps 3C-1 through 3C-2D proved the input bridge,
the evidence-backed composition policy, and candidate-window anchoring on a
short `String` spike. Steps 4B–4D then delivered the Ropey-backed
`DocumentBuffer` with typed offsets, revision-guarded transactions, unified
undo, and transient composition APIs. Step 5C added the parse service that
consumes committed snapshots.

The remaining gap was the formal editor: a view that binds one shared
`Entity<DocumentBuffer>`, routes every mutation through the transaction and
composition APIs, and paints with native GPUI text — without owning text,
history, or revisions of its own.

## Decision

`umark-source-editor::SourceEditor` is the formal editor:

1. **Injection.** The constructor receives `Entity<DocumentBuffer>` from the
   caller. The editor never constructs, copies, or materializes a document.
   Two editors over one entity share one revision stream and one history;
   stale transactions fail atomically.
2. **Input.** The locked GPUI `EntityInputHandler` surface converts UTF-16
   ranges exclusively through the document's checked typed-offset APIs.
   Mid-surrogate and out-of-bounds requests fail without mutation.
3. **Committed edits.** Every replacement becomes one `EditTransaction`
   carrying expected revision, both directional selections,
   `EditKind::Insert|Replace`, and no implicit grouping. Typing coalescing is
   deferred; the unified history boundary is never bypassed.
4. **Composition.** The verified Step 3C-2C state machine maps callbacks onto
   `begin/update/commit/cancel/unmark`. Empty marked updates cancel only an
   active composition; idle empty updates are explicit no-ops; `unmark_text`
   stays ambiguous while active. No key/timer/content/focus inference exists.
5. **Undo/Redo.** Umark actions (`SourceEditorUndo`/`SourceEditorRedo`) bind
   `cmd-z`/`cmd-shift-z` in the editor's own key context; keyboard, buttons,
   and menus converge on one method that replays history and restores the
   recorded selection.
6. **Viewport v0.** No-wrap physical lines; only visible-plus-overscan lines
   are read and shaped per frame against a bounded, fully keyed layout cache.
   Caret, selection, marked underline, and IME candidate bounds derive from
   one shared shaped-frame geometry.
7. **Theme.** The Step 6A semantic theme enters through
   `umark-source-editor/src/theme.rs`, the single sanctioned conversion point
   into GPUI types.
8. **Spike retirement.** The default product page becomes the formal demo;
   spikes remain compiled behind an explicit dev action so their 43 tests and
   real-IME traces stay available.

The internal dependency graph gains exactly one documented edge,
`umark-ui → umark-document`, because the demo page must construct the shared
buffer entity (ADR 006 requires every new edge to be reflected in the ADR and
the executable graph check, which this step does).

## Consequences

- One document truth serves Source Editor now and Rich Editor later.
- The editor stays testable headlessly: all edit/composition/history logic
  lives in `buffer_bridge.rs` free of GPUI types.
- Platform input remains responsible for marked-text protocol, focus, and
  candidate coordinates; Umark owns bytes, positions, and history.
- Keyboard navigation, grapheme-safe deletion, word movement, drag selection,
  and clipboard are explicitly deferred to Step 6C; horizontal scrolling,
  gutter, search, and highlighting to Step 6D.
- Real-system IME behavior must be revalidated by hand on the formal page;
  until then the Step 3C B1 evidence applies to the identical callback rules,
  not to a completed manual pass.

## Rejected options

- Growing the Step 3C spike into the product (violates ADR 004's scope rule).
- Wrapping `gpui_component::input::Editor` (excluded by ADR 004).
- Keeping a shadow copy of the text in the view for cheap hit testing
  (duplicates truth; violates the single-buffer invariant).

## Verification

`docs/STEP_6B_HANDOFF.md` records the full gate: 92 source-editor tests,
workspace totals, clippy `-D warnings`, rustdoc `-D warnings`, unchanged GPUI
pins, the reflected graph check, and FFI F1 arm64/macOS 14.0.
