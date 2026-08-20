# Umark Low-Level GPUI Input Spike

## Scope

This report originated in M0 Step 3C-1 and now includes the Step 3C-2A
observability work plus the real Step 3C-2B evidence matrix. The implementation is technical validation code backed
by a short `String`; it is not `DocumentBuffer`, a Rope, or a product Source
Editor. It does not implement Markdown, a Rich Editor, Swift/FFI, Quick Look,
grapheme-safe editing, or a 10 MB benchmark. Step 3C-2B changes only test
observability: history actions are now represented in the bounded Trace. It
does not change composition termination behavior.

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
| empty `replace_and_mark_text_in_range` while active | Clear the temporary mark, retain the original composition snapshot, and add no history | Ambiguous until a real callback sequence proves cancel or commit |
| `unmark_text` while active | Preserve temporary text, retain the original composition snapshot, and add no history | Ambiguous; the callback has no public intent flag |

For both ambiguous cases the diagnostics display:

```text
Ambiguous composition termination
```

No timer and no Escape/Space/Enter key guess is used.

Automated modeled-sequence tests prove multiple marked updates create no
intermediate history, one explicit commit creates one transaction, one Undo
restores the pre-composition text and Selection, and a modeled explicit cancel
creates no history. Empty marked updates and `unmark_text` are deliberately not
classified as a real cancel or commit until user traces supply evidence.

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
last visible line and is recomputed after native resize. Candidate-window
accuracy cannot be asserted from an app-scoped screenshot and remains
`Needs user manual verification`.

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
`umark-source-editor` currently runs 34 tests. The Step 3C-2B addition verifies
that resolved keyboard-source metadata is updated without reordering events.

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
| Escape cancel callback sequence | Captured, but Failed — empty marked update entered ambiguity and did not restore selected `English` or Selection |
| Undo, new input, Redo disabled | Passed with U.S. input `A -> Undo -> B -> Redo`; text remained `B`, Redo 0 |
| Chinese replacement of selected `English` | Passed; `English` / `12..19` and `现在` / `18..18` round-trip |
| Enter commit | Passed; explicit `replace_text`, raw `zhongwen`, no newline |
| Candidate-number commit | Passed; candidate `时`, explicit `replace_text` |
| Click another editor location | Passed as explicit commit followed by Selection move |
| Focus another GPUI control | Captured; `focus_lost` only, composition remains marked |
| Native window focus loss | Captured; no handler termination callback, composition remains marked |
| Input-source switch | Passed as explicit raw-Pinyin commit |
| Candidate window follows caret after move/resize | Needs user manual verification |

The passed Undo/Redo checks establish that Button, shortcut, and Umark-owned
Actions reach the same `SpikeBuffer` transaction history. Each transaction
stores its affected range and Selection before/after, so Undo does not consult
the caret position at execution time. This does not rehabilitate the component
Editor: its private Undo/Selection behavior remains excluded by ADR 004.

The Step 3C-2B callback matrix is classified E1 because all requested
termination scenarios are captured without a conflicting public Fingerprint.
The architectural result stays B2: Escape restoration remains deliberately
unfixed and the system candidate overlay still requires user visual acceptance.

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
   loss retained marked composition. This is sufficient evidence to scope a
   separate 3C-2C rule, but the current runtime still enters
   `AmbiguousTermination` and fails restoration.
7. **Candidate positioning:** the public bounds callback accepts Umark's shaped
   caret geometry; real placement remains manual.
8. **Undo independence from caret:** yes in the state model and automated test.
9. **Selection restoration:** exact before/after Selection is restored in
   automated transaction and composition tests. The real Space commit
   Undo/Redo round trip restored `0..0 ↔ 6..6` UTF-8, while the real Escape
   path failed to restore the original `12..19` Selection.
10. **No full-text read/diff:** input application uses callback range/text and
    affected fragments only. Rendering and short-string offset conversion may
    inspect the owned Proof text, but no post-change whole-value diff exists.
11. **Private GPUI API:** none.
12. **Upstream modification:** none.
13. **ADR 004:** the evidence continues to support Decision B.

## 12. Decision

> **B2. Input and Umark-owned Undo are feasible, but IME/caret behavior still
> has explicit risks.**

The public callbacks and pure transaction model establish the required
ownership boundary without gpui-component Editor. B1 is not selected because
Escape restoration is intentionally still unfixed and candidate-window
placement after move, resize, and scroll has not been visually verified.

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
- `unmark_text` was not emitted in any accepted real trace. The empty marked
  update appeared only in the tested Escape path, but Step 3C-2B intentionally
  does not promote it to Cancel. No transaction is silently created.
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
| `cargo test --workspace --locked` | Passed: 34 passed, 0 failed; all 34 tests are in `umark-source-editor` |
| `cargo run -p umark-app --locked` | Built and launched; native window close ended the process normally with exit 0 |

Step 3C-2B added real Trace evidence and minimal history-action observability
only. It did not change composition termination policy. No Grapheme, formal
editor, document-core, or Swift FFI work was executed.
