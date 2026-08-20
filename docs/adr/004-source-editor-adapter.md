# ADR 004: Source Editor Adapter Direction

## Status

Accepted for the M0 Step 3B feasibility decision on 2026-08-20. Reaffirmed by
Step 3C-1 and Step 3C-2A with a provisional B2 result: the public low-level
path and Umark-owned Undo are feasible, while real macOS IME callback semantics
and candidate-window positioning still require user verification.

## Context

Umark requires Markdown source bytes to live in one future `DocumentBuffer`.
All mutations, including input, paste, replacement, Undo, and Redo, must become
one unified `EditTransaction`. Source Editor and Rich Editor views cannot own
competing histories.

The locked `gpui-component::input::Editor` is a functional native input
component with macOS IME support and an internal Rope/Undo manager. Step 3A
found that its public `InputEvent::Change` carries no edit payload, external
consumers can only read full state after a change, and the internal Undo manager
is private. Step 3B also reproduced a keyboard Undo/Redo problem and needed to
separate binding/focus routing from history correctness.

## Requirements

- One Umark-owned text source and Undo/Redo history.
- Pre-apply replacement range and text, including IME marked updates.
- External transactions must update text and Selection without a full 10 MB
  replacement on every key.
- No second private history competing with `DocumentBuffer`.
- Grapheme-safe cursor and deletion behavior.
- No upstream revision change, upstream modification, AppKit `NSTextView`, or
  WebView.

## Investigated Options

### A. Direct gpui-component Editor Adapter

Observe `InputEvent::Change`, read full Editor text, infer a diff, submit an
external transaction, and synchronize it back into the Editor.

### B. Umark Source Editor on public lower-level GPUI input APIs

Own Buffer, Selection, marked state, and Undo in Umark. Implement the public
`EntityInputHandler` contract and install `ElementInputHandler` during paint so
GPUI/macOS supplies committed and marked replacement callbacks.

### C. Migrate, vendor, or fork an editor implementation

Copy selected upstream editor modules or maintain a fork to expose the private
editing and Undo internals.

## Evidence

- `cmd-z` and `cmd-shift-z` are correctly bound to the exact public
  `input::Undo` / `input::Redo` Actions on the `Input` KeyContext.
- Without Editor focus, the Action dispatch path may not include the Editor
  handler. This is a routing failure, not a second Action type.
- The user's focused rerun showed a separate failure after Action delivery:
  Undo can move the caret to the beginning and its result can depend on the
  caret position at dispatch time. The earlier focused `Passed` result is
  corrected to `Failed — incorrect selection/caret restoration`. Routing does
  not explain or repair this internal Undo/Selection failure.
- Public `InputEvent::Change` contains no range or replacement text.
- `EditorState::value()` materializes the complete internal Rope as a String.
- The internal `UndoManager`, history controls, and Editor Action handlers are
  private. `set_value` clears history only by replacing the complete value and
  resetting Selection/scroll.
- Scalar boundary methods allow movement and deletion inside multi-scalar
  graphemes.
- Public GPUI `EntityInputHandler` callbacks expose committed replacement,
  marked replacement, UTF-16 ranges, selected range, marked range, and caret
  bounds before client state mutation.
- The Step 3B proof receives committed input into an independently owned short
  String through only those public APIs. True Simplified Pinyin composition on
  that proof remains a manual acceptance item.

Detailed source locations, runtime observations, and the manual matrix are in
`docs/SOURCE_EDITOR_FEASIBILITY.md`.

## Decision

Choose **B: implement the future Umark Source Editor on the public lower-level
GPUI input interface**.

Do not create a formal adapter around `gpui-component::input::Editor`. It
cannot meet the single-buffer/single-history and 10 MB requirements through its
current public surface. It is explicitly excluded from the formal Source Editor
candidates, and Umark will not patch, wrap, or mirror its private Undo manager.

This decision approves only the architectural direction. The Step 3B
single-line proof is not a Source Editor implementation and must not be grown
incrementally into product code without a separately scoped plan.

Step 3C-1 replaces that observation-only proof as the default Spike with a
modular, short-String implementation of the public input path and Umark-owned
fragment transactions. Its 18 focused tests verify checked UTF-8/UTF-16
conversion, caret-independent Undo/Redo, Selection restoration, Redo
invalidation, and one-history-entry composition commits. This evidence
supports B, but it does not promote the Spike to a formal Source Editor.

The user's Step 3C-1 rerun passed Umark-owned Undo, Redo, Clear, `cmd-z`, and
`cmd-shift-z`. These results apply only to the low-level Proof: its transactions
store affected ranges and Selection, so Undo is independent of the caret at
execution time, and Button/shortcut/Umark Action routes reach the same owned
history. They do not rehabilitate the excluded component Editor.

Step 3C-2A adds a bounded 100-event callback trace, 30-line controlled scroll,
and one shared shaped-text caret-bounds calculation for the insertion caret,
debug marker, diagnostics, and platform callback. The locked macOS bridge
converts Umark's GPUI window-coordinate rectangle to an AppKit screen
rectangle. Neither `unmark_text` nor an empty marked update is silently treated
as commit or cancel. The tested Escape path produced the empty marked update,
but other termination paths have not yet been compared, so the conservative
runtime still enters `AmbiguousTermination` with no Undo entry.

The first real Simplified Pinyin traces establish two distinct paths. Space
commit emitted repeated `replace_and_mark_text` updates followed by
`replace_text`; it created one transaction and its Undo/Redo restored
Selection correctly. Escape while replacing selected `English` emitted an
empty `replace_and_mark_text`, with no `replace_text` or `unmark_text`. The
current conservative policy consequently failed to restore the original
fragment and Selection. This keeps the result at B2 and requires comparison
with click, focus-loss, and input-method-switch termination before adopting an
empty marked update as a general Cancel signal.

## Consequences

- Umark can make its future `DocumentBuffer` the sole mutable truth and can
  define transaction/Undo boundaries itself.
- GPUI remains responsible for the platform input bridge, marked-text protocol,
  focus, and candidate-coordinate handoff.
- Umark must implement editor layout, viewport behavior, hit testing,
  Selection, navigation, grapheme-safe deletion, accessibility, and efficient
  UTF-8/UTF-16 mapping.
- The work is materially larger than wrapping gpui-component Editor, but it
  avoids a known impossible synchronization architecture.
- The current GPUI dependency pins remain unchanged.
- B1 is not approved. Space passed, but Escape restoration failed;
  Enter/candidate-number, click/focus loss/input-method switch, and
  move/resize/scroll candidate placement still need real evidence.

## Rejected Options

### A rejected

A requires full-string materialization and at least O(n) prefix/suffix work per
observed edit. It cannot intercept before apply, cannot make the external
Buffer the component's real store, cannot preserve an active composition
during resync, and cannot disable or delegate the private Undo history. It also
inherits scalar-oriented grapheme behavior that cannot be overridden through
the public Editor API.

### C deferred and rejected for this step

The required input bridge is public, so a fork or source migration is not yet
necessary. Forking would add license-notice, upstream-merge, API-drift, and
maintenance obligations without first proving that the public GPUI foundation
is insufficient. No upstream code was copied or modified in Step 3B.

## Follow-up

Before any formal Source Editor implementation:

1. Have the user complete the 12 real Pinyin/candidate scenarios in
   `docs/MACOS_IME_CALLBACKS.md` and return the copied JSON traces plus visual
   candidate results.
2. Design the future Buffer's indexed UTF-8/UTF-16/line mapping and benchmark
   it against a 10 MB fixture.
3. Define grapheme-safe cursor/selection/delete semantics.
4. Define Umark Actions and a single transaction/Undo boundary before adding
   rich layout behavior.
5. Scope a separate Source Editor implementation milestone. Do not begin Swift
   FFI or formal document-core work as part of this ADR.
