# Umark Low-Level GPUI Input Spike

## Scope

This report originated in M0 Step 3C-1 and now includes the Step 3C-2A
observability work, the real Step 3C-2B evidence matrix, the narrowly scoped
Step 3C-2C composition-termination policy, and the Step 3C-2D user acceptance
of all five candidate-window positions. The implementation is technical
validation code backed by a short `String`; it is not
`DocumentBuffer`, a Rope, or a product Source Editor. It does not implement
Markdown, a Rich Editor, Swift/FFI, Quick Look, grapheme-safe editing, or a
10 MB benchmark.

The dependency revisions remain unchanged:

| Dependency | Revision |
|---|---|
| `gpui-component` / `gpui-base` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| Zed GPUI source | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

## 1. Step 3B Correction

The user's focused manual rerun supersedes the earlier Step 3B apparent pass.
The component Editor has two distinct problems:

1. When the Editor is outside the active focus path, its Action handler may not
   receive Undo/Redo at all.
2. When the Editor is focused and the Action arrives, Undo/Redo can restore an
   incorrect caret/Selection. Undo can move the caret to the beginning and the
   result can depend on the caret position at dispatch time.

The first is routing; the second is an internal history/Selection restoration
defect. Routing cannot explain or fix the second. The corresponding Step 3B
manual status is now `Failed — incorrect selection/caret restoration`.

ADR 004 remains Decision B. `gpui_component::input::Editor` is excluded from
the formal Umark Source Editor candidates, and this step does not patch, wrap,
or mirror its private Undo manager.

## 2. Public GPUI Input Path

The Proof directly implements the locked public
`gpui::EntityInputHandler` trait and installs
`gpui::ElementInputHandler<LowLevelInputSpike>` with
`Window::handle_input` during paint.

Relevant locked sources:

- `crates/gpui/src/input.rs:10–96`: public `EntityInputHandler` callbacks.
- `crates/gpui/src/input.rs:100–188`: public `ElementInputHandler` bridge.
- `crates/gpui/src/platform.rs:1638–1730`: `UTF16Selection` and the public
  platform `InputHandler` contract.
- `crates/gpui/src/window.rs:4739–4755`: focused input-handler installation.
- `crates/gpui_macos/src/window.rs:2873–2970`: AppKit
  `firstRectForCharacterRange`, `insertText`, `setMarkedText`, and
  `unmarkText` forwarding.

The key callbacks are pre-apply:

```text
replace_text_in_range(optional UTF-16 range, replacement text)
replace_and_mark_text_in_range(optional UTF-16 range,
                               marked replacement text,
                               relative UTF-16 selection)
```

Umark receives the requested range and replacement text before mutating its
own state. The Proof never observes `InputEvent::Change`, never asks a
gpui-component Editor for its value, and never infers a change with a
full-string prefix/suffix diff.

## 3. Technical-Proof Structure

```text
low_level_input_spike/
├── mod.rs           entity, Actions, diagnostics, scrolling
├── buffer.rs        short String state and edit application
├── offset.rs        explicit UTF-8/UTF-16 offsets and checked conversion
├── selection.rs     anchor/head Selection
├── transaction.rs   affected-fragment transaction
├── undo.rs          Umark-owned Undo/Redo stacks
├── composition.rs   marked-text transaction state
├── input_handler.rs public GPUI EntityInputHandler implementation
├── trace.rs         100-event structured in-memory IME trace and JSON export
├── geometry.rs      shared caret/scroll geometry
└── element.rs       minimal multiline native drawing and caret bounds
```

The `SpikeBuffer` owns:

- the actual text `String`;
- UTF-8 Selection;
- UTF-8 marked range;
- composition state;
- revision counter;
- Umark-owned Undo and Redo stacks.

No gpui-component Editor, EditorState, internal Rope, or internal Undo manager
participates in the new Proof.

## 4. Offset Conversion

The data model uses `Utf8Offset`, `Utf16Offset`, `Utf8Range`, and
`Utf16Range`. Platform ranges cross one checked conversion boundary before
editing logic runs.

The conversion rejects rather than clips:

- reversed ranges;
- offsets beyond the relevant text length;
- UTF-8 offsets inside a code point;
- UTF-16 offsets inside a surrogate pair.

Tests cover ASCII, Chinese, `😀`, `🇨🇳`, `👨‍👩‍👧‍👦`, precomposed `é`, and
decomposed `e` + combining acute. Invalid ranges return an error and do not
panic or mutate text.

This Proof scans its deliberately short `String` to translate an arbitrary
offset. That is not accepted as the future 10 MB strategy; a formal Buffer
will need indexed UTF-8/UTF-16/line conversion.

## 5. Transactions and Owned Undo

Each committed edit stores only its affected fragments:

```text
transaction id
original UTF-8 range
deleted fragment
inserted fragment
Selection before
Selection after
edit kind
```

Undo replaces the transaction's inserted range with its deleted fragment and
restores `selection_before`. Redo replaces the restored deleted range with the
inserted fragment and restores `selection_after`. Neither operation reads the
caret at execution time to choose a range.

The automated test moves the caret to byte 0 after typing `abc`, then proves
one Undo removes the transaction for `c` at its recorded range and restores
the transaction's own prior Selection. A new ordinary edit after Undo clears
the Redo stack.

`UmarkSpikeUndo` and `UmarkSpikeRedo` are Umark Actions bound to `cmd-z` and
`cmd-shift-z` only in the `UmarkLowLevelInputSpike` KeyContext. The native Edit
menu uses those exact types. Button, menu, shortcut, and programmatic dispatch
all end in the same `perform_undo` / `perform_redo` methods. Buttons do not
refocus the input or move Selection before editing history. One root bubble
handler performs each Action, so it is not processed twice.

The Action-source diagnostic and Trace are set directly for
button/menu/programmatic routes. A resolved keystroke observer relabels the
same completed Trace event as `keyboard`; it does not reorder the Trace or
execute Undo/Redo again.

## 6. Composition State Machine

The first non-empty marked update records:

- original replacement range and deleted fragment;
- Selection before composition;
- current marked range and temporary text.

Further marked updates replace only the current temporary marked range. They
update the visible short String and revision but add no Undo entry.

Termination behavior:

| Callback shape | Proof behavior | Certainty |
|---|---|---|
| `replace_text_in_range` while marked state is active | Replace current mark with final text and create one `CompositionCommit` transaction | Explicit committed-input callback |
| empty `replace_and_mark_text_in_range` while active | Validate the live marked fragment, restore the composition snapshot and exact pre-composition Selection, clear marked/composition state, and add no history | Evidence-backed Escape cancellation for the locked macOS Simplified Pinyin environment |
| empty `replace_and_mark_text_in_range` while no composition is active | Ignore as a no-op; preserve text, Selection, history, revision, and the last meaningful phase | No active composition exists to cancel |
| `unmark_text` while active | Preserve temporary text, retain the original composition snapshot, and add no history | Ambiguous; the callback has no public intent flag |

Only the `unmark_text` case remains deliberately ambiguous, and diagnostics
display:

```text
Ambiguous composition termination
```

No timer, physical-key inference, replacement-content inference, input-source
inference, or focus-loss inference is used.

Automated modeled-sequence tests prove multiple marked updates create no
intermediate history, one explicit commit creates one transaction, one Undo
restores the pre-composition text and Selection, and a modeled explicit cancel
creates no history. Step 3C-2C applies that existing cancellation primitive to
the real empty-marked Escape fingerprint. It reuses the original composition
snapshot rather than reconstructing text from the current caret. A live-fragment
mismatch is an explicit error and leaves all state unchanged.

## 7. Drawing and Candidate Bounds

The custom GPUI Element renders multiple native shaped lines, an insertion
caret, Selection quads, and an underline over marked text. It installs its
`ElementInputHandler` only while its own FocusHandle is focused.

`bounds_for_range` maps the requested UTF-16 range into the owned UTF-8 state,
finds the shaped visual line, and returns scroll-adjusted caret/range bounds in
GPUI window coordinates. Locked `gpui_macos` then adds the current native
window frame and flips the y coordinate for AppKit. The insertion caret, red
dashed debug marker, diagnostics, and callback share one `range_bounds`
function. Geometry uses shaped glyph x, actual line height, padding, element
origin, and vertical scroll offset rather than a hard-coded point.

The callback and geometry path compile and the native application launches.
Codex confirmed that the shared red caret marker follows the first, middle, and
last visible line and is recomputed after native resize. In Step 3C-2D, the
user visually verified that the system candidate panel stays anchored to that
marker in all five required scenarios: the ordinary first line, a multiline
middle position, after moving the window, after resizing the window, and at
the visible bottom around lines 25–30 after scrolling. Candidate positioning
is therefore `Passed` for the locked environment.

## 8. Diagnostics and Observability

The page displays:

- focus, UTF-8 bytes, UTF-16 units, revision;
- UTF-8 and UTF-16 Selection;
- UTF-8 and UTF-16 marked ranges;
- composition activity and termination classification;
- last callback, requested/resolved range, and replacement length;
- last transaction id and Undo/Redo stack lengths;
- caret bounds;
- last Action source/type and Selection before/after;
- the latest error.

A ring stores the latest 100 structured input/focus/history-action summaries. Each
entry includes monotonic time, before/after state, UTF-16/UTF-8 ranges,
replacement lengths, history lengths, and caret bounds. `Copy Trace as JSON`
exports the in-memory trace; it is never written to disk. An optional text
summary is capped at 24 characters.

Invalid ranges and history mismatches are surfaced in the panel and stderr;
they are not silently clipped or replaced with guessed ranges.

## 9. Automated Tests

Step 3C-1 adds 18 focused tests:

- 5 UTF-8/UTF-16 conversion and invalid-boundary tests;
- 7 ordinary transaction/Undo/Redo tests;
- 6 composition grouping, commit, cancel, unmark, and Selection tests.

Together with the 2 retained Step 3B proof tests and the Step 3C-2A trace,
modeled-sequence, ambiguity, scroll, resize, Chinese/Emoji, and caret tests,
`umark-source-editor` currently runs 43 tests. Step 3C-2C adds focused coverage
for exact Selection cancellation, insertion cancellation, incremental marked
updates, reversed Selection, history preservation, cancellation atomicity,
post-cancel Undo/Redo, explicit commit regressions, and Trace ordering/privacy.

The tests establish pure state-machine behavior. They do not substitute for
real macOS keyboard, input-source, native-menu, or candidate-window tests.

## 10. Manual Verification Matrix

The user completed the Step 3C-1 checks below. With explicit later
authorization, Codex also used per-key computer control through the real macOS
Simplified Pinyin service for the Step 3C-2A/2B rows. These results do
**not** apply to the excluded `gpui_component::input::Editor`:

| Scenario | Status |
|---|---|
| Native app starts and renders without an observed panic | Passed (launch only) |
| Umark-owned Undo | Passed |
| Umark-owned Redo | Passed |
| Clear | Passed |
| Keyboard `⌘Z` | Passed |
| Keyboard `⌘⇧Z` | Passed |
| `abc`, move caret to start, `⌘Z` / `⌘⇧Z` | Passed; recorded transaction range, not the current caret, determines Undo |
| Button Undo / Redo | Passed |
| Programmatic Umark Action Undo / Redo | Passed; same owned history path |
| Native Edit-menu Undo / Redo | Passed; one Umark transaction, `source=menu`, Selection restored |
| Keyboard `⌘Z` / `⌘⇧Z` source/routing | Passed |
| Simplified Pinyin marked updates | Passed for per-key `zhongwen` and `xianzai`; marked updates did not grow Undo |
| Space Chinese commit creates one Undo transaction | Passed; final callback was `replace_text`, Undo `0 → 1` |
| Chinese Undo/Redo restores Selection | Passed for Space commit: `0..0 ↔ 6..6` UTF-8 |
| Escape cancel over selected `English` | Passed in Step 3C-2C: empty marked update restored the exact original fragment and `12..19` UTF-8 / `10..17` UTF-16 Selection; history stayed `0/0` |
| Escape cancel at insertion caret | Passed in Step 3C-2C: temporary marked text was removed, caret returned to `0..0`, and history stayed `0/0` |
| Undo, new input, Redo disabled | Passed with U.S. input `A -> Undo -> B -> Redo`; text remained `B`, Redo 0 |
| Chinese replacement of selected `English` | Passed; `English` / `12..19` and `现在` / `18..18` round-trip |
| Enter commit | Passed; explicit `replace_text`, raw `zhongwen`, no newline |
| Candidate-number commit | Passed; candidate `时`, explicit `replace_text` |
| Click another editor location | Passed as explicit commit followed by Selection move |
| Focus another GPUI control | Captured; `focus_lost` only, composition remains marked |
| Native window focus loss | Captured; no handler termination callback, composition remains marked |
| Input-source switch | Passed as explicit raw-Pinyin commit |
| Candidate window on the ordinary first line | Passed by user visual verification |
| Candidate window at a multiline middle position | Passed by user visual verification |
| Candidate window after moving the window | Passed by user visual verification |
| Candidate window after resizing the window | Passed by user visual verification |
| Candidate window at the visible bottom around lines 25–30 after scrolling | Passed by user visual verification |

The passed Undo/Redo checks establish that Button, shortcut, and Umark-owned
Actions reach the same `SpikeBuffer` transaction history. Each transaction
stores its affected range and Selection before/after, so Undo does not consult
the caret position at execution time. This does not rehabilitate the component
Editor: its private Undo/Selection behavior remains excluded by ADR 004.

The Step 3C-2B callback matrix was classified E1 because all requested
termination scenarios were captured without a conflicting public Fingerprint.
Step 3C-2C is classified **C2C-P1**: the narrow policy is implemented and its
real Escape and explicit-commit regressions pass. Step 3C-2D records the
user's visual acceptance of all five system candidate-window positions. The
architectural result is therefore **B1** for the locked environment.

## 11. Required Questions

1. **Low-level Trait:** public `gpui::EntityInputHandler`, bridged by public
   `gpui::ElementInputHandler` and `Window::handle_input`.
2. **Pre-apply range and text:** yes; both committed and marked callbacks
   provide the optional UTF-16 replacement range and replacement text before
   Umark mutates its state.
3. **UTF-16/UTF-8 conversion:** reliable for the tested short-string domain;
   invalid boundaries are errors, not clipping. It is not the future indexed
   10 MB implementation.
4. **Marked updates:** available through the distinct
   `replace_and_mark_text_in_range` callback.
5. **One composition transaction:** the state machine and tests produce one
   final `CompositionCommit`, not one entry per marked update.
6. **Cancel identification:** the complete Step 3C-2B matrix found the empty
   marked update only in the tested Escape path. Editor click and input-source
   switch used explicit `replace_text`; control focus and native window focus
   loss retained marked composition. Step 3C-2C therefore classifies an empty
   marked update while active as cancellation in this locked environment. An
   empty update without an active composition is a no-op; `unmark_text` remains
   ambiguous.
7. **Candidate positioning:** the public bounds callback accepts Umark's shaped
   caret geometry, and user visual verification passed for the ordinary first
   line, multiline middle, moved window, resized window, and scrolled-bottom
   scenarios.
8. **Undo independence from caret:** yes in the state model and automated test.
9. **Selection restoration:** exact before/after Selection is restored in
   automated transaction and composition tests. The real Space commit
   Undo/Redo round trip restored `0..0 ↔ 6..6` UTF-8. The real Escape
   selection-cancel path restored `12..19` UTF-8 / `10..17` UTF-16 exactly,
   and insertion cancel restored `0..0`.
10. **No full-text read/diff:** input application uses callback range/text and
    affected fragments only. Rendering and short-string offset conversion may
    inspect the owned Proof text, but no post-change whole-value diff exists.
11. **Private GPUI API:** none.
12. **Upstream modification:** none.
13. **ADR 004:** the evidence continues to support Decision B.

## 12. Decision

> **B1 — under the currently locked GPUI revisions, current macOS, and the
> Simplified Pinyin environment, low-level GPUI input, Umark-owned
> Buffer/Selection/Undo, Composition, and the candidate-window coordinate
> path are verified.**

The public callbacks and pure transaction model establish the required
ownership boundary without gpui-component Editor. Escape restoration is
verified for insertion and Selection replacement, and the five required
candidate-window positions passed user visual verification.

## 13. Known Limitations

- Short `String` only; no Rope and no 10 MB claim.
- UTF-16 conversion scans the short Proof text.
- Controlled 30-line vertical scrolling exists only for candidate-position
  testing; there is no wrapping, virtualization, or product viewport.
- Up/down movement preserves a byte column approximately.
- Backspace/Delete operate on Unicode scalar boundaries; grapheme-safe behavior
  is explicitly deferred beyond Step 3C-2A.
- No full mouse selection, drag selection, word selection, clipboard command
  suite, syntax highlighting, line numbers, accessibility completion, or
  virtualized layout.
- `unmark_text` was not emitted in any accepted real trace and remains
  `AmbiguousTermination`; Step 3C-2C does not silently treat it as cancel or
  commit.
- The empty-marked cancellation policy is scoped to the locked GPUI revisions,
  macOS, and the verified Simplified Pinyin callback matrix. It must be
  revalidated when any part of that environment changes.
- Candidate-window acceptance is likewise scoped to the locked GPUI revisions,
  current macOS, and the verified Simplified Pinyin environment; it is not a
  permanent guarantee across platform or dependency changes.
- `Reset Scenario` clears Umark state but cannot discard a retained native IME
  context through the locked public GPUI API. Fresh application processes were
  used to isolate scenarios after a non-terminating focus transition.
- The known locked `block v0.1.6` future-incompatibility notice remains and was
  not addressed by changing dependency revisions.

## 14. Validation

| Command | Result |
|---|---|
| `./scripts/check-gpui-revision.sh` | Passed; single component/base commit and one Zed GPUI source |
| `cargo metadata --format-version 1 --locked` | Passed |
| `cargo tree -i gpui` | Passed; only Zed `e0931d5a…` |
| `cargo check --workspace --locked` | Passed |
| `cargo fmt --all --check` | Passed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed |
| `cargo test --workspace --locked` | Passed: 43 passed, 0 failed; all 43 tests are in `umark-source-editor` |
| `cargo run -p umark-app --locked` | Built and launched; final command was stopped after launch, while real IME scenarios ran against the same built binary in isolated processes |

Step 3C-2D changes documentation only and records the user's five passed
candidate-window checks. It does not modify the Spike or add Grapheme, formal
editor, document-core, Rope, 10 MB, or Swift FFI work.
