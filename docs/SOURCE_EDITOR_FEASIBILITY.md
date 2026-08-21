# Umark Source Editor Feasibility Report

## Scope

This report covers M0 Step 3B only: the root cause of the observed Undo/Redo
shortcut failures and the feasibility of adapting the locked
`gpui-component::input::Editor` to Umark's future single-document architecture.
It does not implement `DocumentBuffer`, `EditTransaction`, a product Source
Editor, Markdown, a Rich Editor, Swift/FFI, or Quick Look.

The dependency revisions were not changed:

| Dependency | Revision |
|---|---|
| `gpui-component` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| `gpui-base` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| Zed GPUI source | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

Investigation and runtime checks were performed on 2026-08-20 with Rust
1.97.1 on `aarch64-apple-darwin`.

## Post-Spike Manual Correction

The user repeated the Step 3B checks with the real Editor focused and found
that `⌘Z` / `⌘⇧Z` can restore an incorrect caret/Selection. In particular,
Undo can move the caret to the beginning of the text and its result can vary
with the caret position at dispatch time. The earlier focused
single-character `Passed` result was therefore incorrect and is superseded by
this correction.

Two failures must be kept separate:

1. **Action routing failure:** with another focus leaf, the Editor Action may
   not reach the Editor.
2. **Editor Undo/Selection restoration failure:** with the Action delivered to
   a focused Editor, text/caret/Selection restoration is still unreliable.

The component Editor is excluded from the formal Umark Source Editor
candidates. Its private Undo will not be patched, wrapped, or mirrored. ADR 004
remains Decision B.

This file remains the Step 3B investigation record. The successor modular
low-level Proof and its completed acceptance results are documented in
`docs/LOW_LEVEL_INPUT_SPIKE.md`; that Proof is now the default application
page.

## Successor Evidence Update — Step 3C-2D

Steps 3C-2C and 3C-2D do not change the Step 3B rejection of
`gpui_component::input::Editor` or ADR 004 Decision B. Together they
strengthen the selected low-level direction:

- active composition plus an empty marked replacement is now treated as
  cancellation in the locked macOS Simplified Pinyin environment, based on the
  non-conflicting Step 3C-2B real callback matrix;
- cancellation reuses the saved composition snapshot and restores exact text
  and Selection without creating an Undo transaction;
- real Escape cancellation passed for both selected-text replacement and an
  insertion caret;
- Space, Enter, and candidate-number regressions still reached explicit
  `replace_text` commit callbacks and produced one transaction; and
- `unmark_text` remains ambiguous because it was not emitted by any accepted
  trace and carries no public intent flag.

The Step 3C-2C policy is classified **C2C-P1**. In Step 3C-2D, the user
visually verified the system candidate panel in all five required positions:
the ordinary first line, a multiline middle position, after moving the window,
after resizing the window, and at the visible bottom around lines 25–30 after
scrolling. The overall low-level Spike result is therefore **B1** for the
locked GPUI, current macOS, and Simplified Pinyin environment. No physical-key
or timer inference is used.

## Executive Result

The locked component has the expected Action types and shortcut mappings, but
its built-in Undo/Selection round trip is not reliable enough for Umark. Focus
routing explains one failure class only; it does not explain an Action that
arrives and then restores the wrong state:

```text
Editor is focus leaf
  -> `Input` KeyContext is present
  -> shortcut resolves to gpui_component::input::{Undo, Redo}
  -> Action dispatch path includes Editor's handler
  -> Action arrives
  -> text/caret/selection restoration can still be incorrect

Another control is focus leaf
  -> `Input` KeyContext is absent
  -> GPUI keymap does not resolve the Editor shortcut
  -> macOS may still invoke the Edit-menu Action
  -> Action dispatch starts at the other control
  -> Editor's handler is not on the focus path
  -> Action can be observed at UmarkRoot but Editor state does not change
```

Fixing routing does not make the component a viable Umark adapter. The public
Editor event exposes no edit range or replacement text, its internal Rope is
the true mutable store, and its private Undo manager cannot be disabled or
delegated. Reading `value()` after every `InputEvent::Change` copies the full
text. A full-text diff is therefore an O(n) observation path per input event and
does not meet the 10 MB requirement.

The selected architectural decision is:

> **B. Build the Umark Source Editor on GPUI's public lower-level text-input
> interface, with Umark owning Buffer, Selection, and Undo.**

The public `EntityInputHandler` / `ElementInputHandler` path supplies pre-apply
replacement callbacks, marked-text callbacks, selection exchange, and caret
bounds without modifying GPUI, using `NSTextView`, or using a WebView. A small
single-line proof exercises that public path. It is deliberately not a product
editor.

## 1. Undo and Redo Root Cause

### 1.1 Exact upstream Actions and bindings

At the locked longbridge commit, the relevant source is
`crates/base/src/input/base/state.rs`:

- Lines 64–110 define the public `input::Undo` and `input::Redo` Action types.
- Line 120 defines the private KeyContext name `Input`.
- Lines 122–269 register the default input bindings.
- Line 234 binds `cmd-z` directly to `input::Undo` on the `Input` context.
- Line 236 binds `cmd-shift-z` directly to `input::Redo` on the same context.
- Lines 2997–3015 attach the `Input` context and the Undo/Redo handlers to the
  rendered Editor node.
- Lines 1990–2013 implement the internal Undo/Redo handlers.

`gpui_component::init(cx)` calls `gpui_base::init(cx)`, so these bindings are
registered once by the existing Umark bootstrap. Umark does not define another
Action named Undo or Redo. Both the diagnostic controls and the application
Edit menu import the exact public types from `gpui_component::input`.

### 1.2 GPUI dispatch behavior

At Zed GPUI commit `e0931d5a...`:

- `crates/gpui/src/window.rs:2159–2171` dispatches a Window Action on the
  currently focused node.
- `crates/gpui/src/window.rs:5469–5569` walks the focused node's dispatch path:
  root-to-leaf capture, then leaf-to-root bubble.
- `crates/gpui/src/platform/app_menu.rs:341–358` validates menu availability
  and dispatches a menu Action through the active application/window.
- `crates/gpui_macos/src/platform.rs:349–358` maps GPUI Undo/Redo menu items to
  `handleGPUIMenuItem:` rather than AppKit text-view selectors.
- `crates/gpui_macos/src/window.rs:2253–2382` first offers a command key event
  to GPUI. When GPUI does not handle a key equivalent, it returns control to
  AppKit, which can invoke the matching menu item.

The Editor handler only participates when its rendered node is in that focus
path. An Action being visible to the root capture listener is therefore not
proof that the Editor received it in the bubble phase.

### 1.3 Reproduction

Action-delivery case (previously misclassified as passing):

1. Press `Reset Test`.
2. Focus the real multiline Editor and insert `X`.
3. Press `⌘Z`, then `⌘⇧Z`.
4. The diagnostic context contains `Root > Input`.
5. The keystrokes resolve to `input::Undo` and `input::Redo`.
6. The Action reaches the component, but the user's focused rerun shows that
   the resulting caret/Selection can be incorrect and can depend on the caret
   position at dispatch time.

Failing case:

1. Insert an editable change in the real Editor.
2. Press `Focus Proof`, making the lower-level proof the focus leaf.
3. Press `⌘Z`.
4. The diagnostic context is `Root > UmarkLowLevelInputProof`; the GPUI keymap
   does not resolve an Undo/Redo Action for that context.
5. With the Edit menu installed, AppKit still dispatches the same
   `input::Undo` through the menu key equivalent. UmarkRoot captures it.
6. The dispatch path does not include the Editor node, so Editor text,
   selection, and Change count remain unchanged.

`Dispatch Undo Action` while the proof owns focus produces the same
"Action dispatched; no observable state change" result. This isolates a
focus-path delivery failure from physical-key interpretation. It does not
prove the component's internal history correct; the focused rerun demonstrates
a separate post-dispatch restoration defect.

### 1.4 Separate answers for each shortcut

- **`⌘Z`:** the upstream binding is correct. When `Input` is absent, routing
  can prevent delivery. When the Editor is focused and delivery is confirmed,
  Undo can still restore an incorrect, caret-position-dependent state.
- **`⌘⇧Z`:** the upstream macOS mapping is directly
  `cmd-shift-z -> input::Redo`; no alternative Redo Action or `cmd-y` mapping is
  involved. It has the same routing requirement and the same unreliable
  internal text/Selection round trip after delivery.

This explains the observed discrepancy between buttons and shortcuts: the
Button controls explicitly refocus the Editor before dispatching, whereas a
physical shortcut and an Edit-menu command target the current focus path.

## 2. Route Test Results

### 2.1 Entry-point result

| Entry point | Editor focused | Other proof focused | Evidence |
|---|---|---|---|
| Button Undo / Redo | Failed — incorrect selection/caret restoration | Refocusing can route the Action, but cannot repair internal restoration | Action delivery and state correctness are separate |
| Dispatch Undo / Redo | Failed — incorrect selection/caret restoration | Action dispatched but no state change | A focused delivery can still restore the wrong state |
| macOS Edit menu | Failed — incorrect selection/caret restoration | Action dispatched but no Editor state change | Same Action type; internal round trip remains unreliable |
| `⌘Z` / `⌘⇧Z` | Failed — incorrect selection/caret restoration | Action may not resolve outside `Input` | Focused shortcuts can arrive and still restore the wrong caret/Selection |

The Edit menu uses the same `gpui_component::input::{Undo, Redo}` types as the
Editor. No Umark Action shadows them, and `gpui_component::Root` does not
intercept them.

### 2.2 Required scenario matrix

These statuses describe direct Step 3B interaction coverage, not conclusions
inferred from source alone.

| Scenario | Button Undo | Action Undo | Edit menu Undo | `⌘Z` | Button Redo | Action Redo | Edit menu Redo | `⌘⇧Z` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Single English character | Failed — incorrect selection/caret restoration | Failed — incorrect selection/caret restoration | Failed — incorrect selection/caret restoration | Failed — incorrect selection/caret restoration | Failed — incorrect selection/caret restoration | Failed — incorrect selection/caret restoration | Failed — incorrect selection/caret restoration | Failed — incorrect selection/caret restoration |
| Continuous English word | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification |
| One paste | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification |
| Selection replacement | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification |
| Insert newline | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification |
| One Chinese candidate commit | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification |
| Multiple Chinese phrases | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification |
| Chinese replacement of selection | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification |
| Emoji insertion | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification | Needs user verification |

The locked upstream test suite provides additional implementation evidence for
typing coalescing, paste transaction separation, multiline replacement,
selected replacement, composition grouping, composition cancellation,
selection restoration, and Redo invalidation. Those source tests are not
misreported as manual Step 3B matrix results.

## 3. Chinese IME Transaction Boundary

The locked implementation begins a private transaction when the first marked
update arrives (`state.rs:2796–2799`). Subsequent marked updates replace the
pending change rather than append visible intermediate transactions
(`undo_manager.rs:60–70`). `unmark_text` commits that transaction
(`state.rs:2639–2642`). Undo also commits an open transaction before taking the
latest group (`undo_manager.rs:150–156`).

The exact locked upstream test
`test_undo_manager_composition_is_one_undo_group`
(`state.rs:4368–4387`) performs `s -> sh -> 是`, then proves one Undo restores
the pre-composition text and one Redo restores the committed character.

Accordingly, the source-supported expected granularity for one composition
commit is: **Undo the complete committed composition, not an intermediate
marked-text update.** A real Simplified Pinyin Step 3B keyboard rerun remains
`Needs user manual verification`; application launch alone is not counted as
that verification.

### Undo/Redo events and selection

- Every internal Undo/Redo replacement calls
  `replace_text_in_range_silent`. "Silent" suppresses UI interactions such as
  completion; it still reaches the normal `InputEvent::Change` emission at
  `state.rs:2772–2777`.
- The runtime single-character cases emitted one Change for Undo and one for
  Redo.
- A coalesced transaction can contain multiple Changes, and the handlers loop
  over them. Public consumers may therefore observe more than one
  `InputEvent::Change` for one Undo Action; there is no public transaction ID.
- The internal handlers restore `selection_before` / `selection_after`
  (`state.rs:1990–2013`). The locked upstream test at
  `state.rs:4408–4427` proves the selected-replacement round trip.
- Runtime single-character cursor restoration is **Failed — incorrect
  selection/caret restoration** based on the user's focused rerun. Selection
  restoration for a physical Chinese composition remains `Needs user manual
  verification`.
- A new non-no-op transaction clears the private Redo stack
  (`undo_manager.rs:93–95`). A physical post-Undo typing check remains in the
  manual checklist.
- The marked range is cleared on a committed replacement. No marked range
  remained in the basic runtime Undo/Redo snapshots; Chinese Undo must still be
  checked manually for macOS behavior.

## 4. Public Editor Adapter Capabilities

The following table evaluates the locked public
`gpui-component::input::EditorState` surface, not private implementation
possibilities.

| Required capability | Status | Evidence / limitation |
|---|---|---|
| 1. Obtain incremental edit UTF-8 range | Not available | `InputEvent::Change` has no payload |
| 2. Obtain replacement text | Not available | Must read component state after Change |
| 3. Intercept before applying input | Not available | Platform callback is consumed inside private Editor implementation |
| 4. Convert to external `EditTransaction` before commit | Not available | No pre-apply hook or veto/transform result |
| 5. Use an external Buffer as real storage | Not available | Internal private Rope remains the mutable source |
| 6. Apply arbitrary external incremental edit | Public but insufficient | Selection can be set and `replace` called, but this mutates internal history and is not an atomic external-buffer sync API |
| 7. Preserve Selection during external sync | Public but insufficient | Read/set APIs exist, but full `set_value` resets selection and no atomic text+selection API exists |
| 8. Preserve scroll position | Public but insufficient | Read/set APIs exist, but `set_value` resets scroll and restoration is separate |
| 9. Preserve active IME composition | Not available | No public external-sync contract preserves the private marked range/transaction |
| 10. Disable internal Undo | Not available | `UndoManager` and ignoring flag are private |
| 11. Clear internal Undo independently | Public but insufficient | Public `set_value` clears it only as a side effect of replacing the entire value |
| 12. Delegate internal Undo to external Action | Not available | Handlers and history implementation are private |
| 13. Restore external Undo text and Selection | Public but insufficient | `set_value` plus `set_selected_range` is full-text, non-atomic, and resets history/scroll/composition |
| 14. Grapheme-safe movement/deletion | Not available | Current actions use scalar boundaries; handlers cannot be overridden through the Editor API |

Other public facts:

- `selected_range()` and `set_selected_range()` use UTF-8 byte offsets.
- `scroll_offset()` and `set_scroll_offset()` are public.
- `text()` exposes a read-only `&Rope`; it does not expose ownership or edit
  callbacks.
- `value()` constructs a new `SharedString` from `self.text.to_string()`.
- `set_value()` suppresses Change, resets selection and scroll, and clears the
  private Undo manager.
- `replace_all()` replaces the whole value and records it in the same private
  history.
- `insert()` / `replace()` operate at the current cursor/selection and still
  record private history.

## 5. Why Full-Text Diff Is Rejected

The only component-level notification is payload-free
`InputEvent::Change`. Deriving a single edit from old and new complete strings
would require:

```text
read/copy old full text
read/copy new full text
scan common prefix
scan common suffix
infer one replacement
```

For a 10 MB document this has the following properties:

- `value()` itself materializes the complete Rope as a String: O(n) time and
  O(n) allocation per read.
- Prefix/suffix diff adds another O(n) scan in the worst and common
  near-end-edit cases.
- Retaining old and new snapshots requires at least two large text images in
  addition to the component Rope and the future Umark buffer.
- Multiple disjoint programmatic changes cannot be represented by one inferred
  range without ambiguity.
- IME marked updates and final commit have different callback semantics that
  are erased at `InputEvent::Change`.
- One Undo Action may replay multiple private Changes, so full-text snapshots
  do not recover its transaction boundary.
- `set_value` can change text without a Change event; `replace_all` is a
  whole-document transaction; large paste remains a large allocation.

This is incompatible with Umark's 10 MB target and its requirement that
`DocumentBuffer` be the sole truth. The Spike does not implement or recommend
this diff as an adapter.

## 6. Public Lower-Level GPUI Input Path

### 6.1 Source investigation

At the locked Zed commit, `crates/gpui/src/input.rs` publicly exposes:

- `EntityInputHandler` (lines 10–96), including text, selection, marked range,
  commit replacement, marked replacement, unmark, caret bounds, point-to-index,
  and selection-set callbacks;
- `ElementInputHandler::new` (lines 98–115), the public platform bridge for an
  Entity implementing that trait; and
- public forwarding of those calls to the owned Entity (lines 117 onward).

`Window::handle_input` is public and installs that handler for the focused
element during paint (`crates/gpui/src/window.rs:4731–4753`). On macOS the
platform asks the handler for `bounds_for_range` to position the candidate
window. This is the same public mechanism used internally by gpui-component.

The replacement callbacks receive the platform's optional UTF-16 replacement
range and the actual replacement text **before** the client mutates its own
buffer. The marked callback is distinct from the committed callback and also
receives the selected subrange inside marked text. This is the missing
transaction boundary at the component facade.

### 6.2 Minimal proof

`umark_source_editor::input_handler_proof::InputHandlerProof` demonstrates:

```text
Umark-owned short String + UTF-8 Selection + marked range
  -> public EntityInputHandler callbacks
  -> UTF-16/UTF-8 range conversion
  -> Umark applies replacement to its own state
  -> public ElementInputHandler installed during paint
  -> caret bounds returned from shaped text
```

The UI exposes only callback type, requested/resolved range, replacement byte
length, selection, and marked range. It does not log the whole input text.

Verified:

- The proof receives committed English and direct Unicode input in
  `replace_text_in_range` and mutates its own String.
- UTF-16 ranges map to UTF-8 owned-buffer ranges in two focused unit tests.
- Selection and marked-range query/set methods are implemented through the
  public trait.
- The proof creates no second Undo history.

Superseded by the modular Step 3C proof:

- Real Simplified Pinyin exercised `replace_and_mark_text_in_range`, candidate
  bounds, and final `replace_text_in_range` using the active system input
  source.
- Step 3C-2D user visual verification passed all five candidate-window
  positions in the multiline proof.

The original Step 3B proof was intentionally single-line and short-string
only. It does not
implement keyboard movement, deletion, scrolling, wrapping, multi-line layout,
grapheme segmentation, Rope, syntax highlighting, or Undo. Extending it to
those features would be writing the formal Source Editor and is outside Step
3B.

### 6.3 Sufficiency judgment

The public lower-level interface is sufficient as an architectural input
foundation because Umark can own the text and decide when/how a replacement is
applied. It is not a ready-made editor. A future implementation must still
provide:

- an indexed Rope/Buffer with efficient UTF-8/UTF-16/line conversions;
- layout, hit testing, scrolling, wrapping, and viewport virtualization;
- grapheme-safe cursor, selection, Backspace, and Delete;
- Umark Actions that create the sole `EditTransaction`/Undo history;
- marked-text state and accurate bounds across scrolling; and
- accessibility behavior beyond this proof.

A naïve String scan for every UTF-16 conversion would also be O(n); the proof
uses it only because its state is explicitly a short string. Decision B assumes
the formal buffer provides indexed conversion and does not bless this proof's
algorithm for 10 MB files.

## 7. Grapheme Behavior

Runtime checks on the real locked gpui-component Editor produced:

| Text | Backspace from end | Result |
|---|---|---|
| `😀` | Passed for one-scalar grapheme | Empty |
| precomposed `é` | Passed for one-scalar grapheme | Empty |
| `🇨🇳` | Failed grapheme expectation | `🇨` remains |
| `👨‍👩‍👧‍👦` | Failed grapheme expectation | `👨‍👩‍👧‍` remains, including trailing ZWJ |
| decomposed `e` + combining acute | Failed grapheme expectation | `e` remains |

One Left movement from the end of `🇨🇳` placed the cursor at UTF-8 byte 4,
inside the displayed flag grapheme. The implementation confirms the behavior:
`previous_boundary` and `next_boundary` clip one UTF-8 scalar boundary
(`state.rs:2258–2278`). Backspace and forward Delete use those scalar
boundaries (`state.rs:1424–1446`).

| Question | Result |
|---|---|
| Left/right movement unit | Unicode scalar value, not extended grapheme cluster |
| Backspace unit | Unicode scalar value |
| Forward Delete unit | Source confirms next scalar; physical key remains Needs user verification |
| Can Selection stop inside grapheme? | Yes; verified with the flag cursor |
| Can component public API override it? | No public Action-handler override was found |
| Scope of impact | Both Source and Rich editing; source text remains valid UTF-8, but cursor/deletion UX and transaction ranges are wrong for both |

Umark's lower-level Source Editor can implement grapheme-safe behavior because
it owns movement and deletion Actions. No Unicode grapheme algorithm was
implemented in this Spike.

## 8. Step 3B Manual Checklist (Historical)

This checklist predates the modular Step 3C low-level Spike. Its Pinyin and
composition items have since been exercised through the real callback traces
documented in `docs/MACOS_IME_CALLBACKS.md`; use the completed five-item
candidate-window results there instead of treating this section as current
status.

Run the application, keep the diagnostics visible, and use a real macOS
Simplified Pinyin input source.

1. For every remaining cell in the route matrix, press `Reset Test`, perform
   exactly one scenario, and exercise each Undo/Redo entry point.
2. Confirm the diagnostic Action count, before/after hash and length, Change
   count, Selection, and marked range after every entry.
3. For `中文输入测试`, leave Pinyin marked, commit the candidate once, then
   verify whether one Undo removes the whole committed phrase and one Redo
   restores it.
4. Verify Undo and Redo emit Change, restore Selection, and leave no marked
   range.
5. Undo, enter new text, and verify Redo does nothing.
6. Focus the low-level proof, type Pinyin without committing, and confirm the
   callback changes to `replace_and_mark_text_in_range (composition)` with a
   non-empty marked range.
7. Commit and confirm the callback changes to
   `replace_text_in_range (commit)` and the marked range clears.
8. Confirm the candidate window is at the proof caret. The proof is
   single-line, so scrolled multi-line candidate positioning remains future
   Source Editor work.
9. Verify physical forward Delete for the four grapheme samples.

Use only these result labels when updating the matrix:

```text
Passed
Failed
Unexpected grouping
Action not dispatched
Action dispatched but no state change
Not applicable
Needs user verification
```

## 9. Risks and Recommendation

Resolved in this Spike:

- The shortcuts have real bindings and there is no duplicate Action type.
- Focus-path routing is one reproducible delivery failure, but it is not the
  cause of the incorrect state observed after a delivered Action.
- `⌘⇧Z` maps to the correct upstream Redo Action.
- Button, focused Action, native Edit menu, and focused shortcut routes target
  the same internal operation; its Selection/caret restoration is unreliable.
- A public lower-level GPUI input path exists without a fork.

Still open after Step 3C-2D:

- The real Pinyin callback, owned-composition path, and five candidate-window
  positions are verified for the locked environment. They must be revalidated
  after a GPUI revision, macOS, or supported input-method change.
- A formal Umark Source Editor must supply substantial layout/navigation/
  accessibility behavior; Decision B is an architecture direction, not a
  completed editor.
- Efficient UTF-16 mapping for a 10 MB Rope must be designed and benchmarked.
- Grapheme handling must be owned by Umark.
- The locked `block v0.1.6` future-incompatibility warning remains unchanged.

Recommendation: do not build an adapter around the public gpui-component
Editor. It is excluded from the formal Umark Source Editor candidates. Do not
patch or wrap its private Undo; validate a Umark-owned Source Editor using
public lower-level GPUI input APIs.
