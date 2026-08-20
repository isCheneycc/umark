# Umark macOS IME Callback and Candidate-Position Spike

## Scope and status

This report covers M0 Step 3C-2A only. It extends the String-backed low-level
Proof from Step 3C-1 so a user can capture real Simplified Pinyin callback
sequences and compare the macOS candidate window with Umark's returned caret
bounds. It is not a formal Source Editor, `DocumentBuffer`, Rope, Markdown
implementation, grapheme editor, Swift/FFI bridge, or Quick Look extension.

The dependency revisions remain unchanged:

| Dependency | Revision |
|---|---|
| `gpui-component` / `gpui-base` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| Zed GPUI | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

With the user's explicit authorization, Codex used per-key computer control
against the macOS Simplified Pinyin input method. A bulk `type_text` attempt was
rejected as evidence because it bypassed IME and inserted ASCII directly; that
scenario was reset. Per-key input did produce real marked-text callbacks and
was used for the Space and Escape results below. Candidate-window overlays are
not included in the app-scoped capture, so their visual position remains
**Needs user manual verification**. The current decision remains **B2**.

## 1. Public low-level input path

The Proof implements `gpui::EntityInputHandler` and installs a public
`gpui::ElementInputHandler<LowLevelInputSpike>` with `Window::handle_input`
during paint.

Exact locked-source locations:

- Zed `crates/gpui/src/input.rs:10–96`: `EntityInputHandler`.
- Zed `crates/gpui/src/input.rs:100–188`: `ElementInputHandler` forwarding.
- Zed `crates/gpui/src/platform.rs:1635–1745`: UTF-16 platform
  `InputHandler` contract corresponding to `NSTextInputClient`.
- Zed `crates/gpui/src/window.rs:4739–4755`: focused handler installation.
- Zed `crates/gpui_macos/src/window.rs:2849–2969`: AppKit
  `selectedRange`, `markedRange`, `firstRectForCharacterRange`, `insertText`,
  `setMarkedText`, and `unmarkText` forwarding.

The structured tracer can capture these event kinds:

```text
replace_text
replace_and_mark_text
unmark_text
text_requested
selection_requested
selection_updated
marked_range_requested
bounds_requested
point_index_requested
focus_gained
focus_lost
```

No gpui-component Editor or EditorState owns text, Selection, composition, or
Undo in this Proof.

## 2. Trace format and privacy boundary

The application retains at most the latest 100 events in memory. Every event
contains:

- monotonic elapsed microseconds and sequence number;
- event kind;
- composition state before and after;
- requested UTF-16 and resolved UTF-8 ranges;
- replacement UTF-8-byte and UTF-16-unit lengths;
- Selection and marked ranges before and after in both encodings;
- Undo length before/after and Redo length before/after;
- the current caret bounds in GPUI window coordinates; and
- an error/classification note when applicable.

`Copy Trace as JSON` copies schema `umark-ime-trace-v1` to the clipboard.
Replacement text is not persisted or written to logs. The optional in-memory
summary is limited to 24 Unicode scalar values and is explicitly named
`replacement_summary_max_24_chars` in JSON. `Clear Trace` removes all retained
events and resets the monotonic trace clock.

## 3. Composition state machine

The runtime states are:

```text
Idle
Marked
Committed
Cancelled
AmbiguousTermination
```

The first non-empty `replace_and_mark_text_in_range` stores the original
replacement fragment and Selection. Further marked updates replace only the
temporary fragment and do not push Undo entries. A
`replace_text_in_range` received while that state is pending is the only
currently classified commit path; it creates one fragment-only
`CompositionCommit` transaction.

Neither `unmark_text` nor an empty marked update carries an explicit public
commit/cancel discriminator. The real tests now establish that Space commit
ends with `replace_text`, while this Escape scenario ends with an empty
`replace_and_mark_text`. The current Proof still handles an empty update
conservatively because click, focus-loss, and input-method-switch termination
have not yet been compared and could share that callback shape:

- marked range is cleared;
- no Undo entry is created;
- the original composition snapshot remains available;
- state becomes `AmbiguousTermination`;
- Undo/Redo remain blocked for that unresolved scenario; and
- `Reset Scenario` restores a controlled test state.

The `Cancelled` path still exists only in the modeled-sequence harness. The
real Escape callback is distinguishable from the tested Space callback, but
the runtime has not yet promoted the empty update to Cancel, so the Escape
restoration test currently fails.

No Space, Enter, number, Escape, text-content, or timer heuristic is used.

## 4. Real callback matrix

| User operation | Real callback sequence | Classification | Status |
|---|---|---|---|
| Commit with Space | Eight marked updates, then `replace_text` | Explicit commit | Passed |
| Commit with Enter | Not captured yet | Unresolved | Needs user manual verification |
| Choose candidate with number | Not captured yet | Unresolved | Needs user manual verification |
| Cancel with Escape while replacing `English` | Seven marked updates, then empty `replace_and_mark_text`; no `unmark_text` | Current runtime enters ambiguity and fails restoration | Failed |
| Click another editor location | Not captured yet | Unresolved | Needs user manual verification |
| Click `Focus Other Control` | Not captured yet | Unresolved | Needs user manual verification |
| Window focus loss and return | Not captured yet | Unresolved | Needs user manual verification |
| Replace an existing Selection | Not captured yet | Unresolved | Needs user manual verification |
| Switch input method | Not captured yet | Unresolved | Needs user manual verification |

### Space commit sequence

**Passed for `zhongwen` → `中文` at the start of the buffer.** The real callback
sequence was:

```text
replace_and_mark_text: z
replace_and_mark_text: zh
replace_and_mark_text: zho
replace_and_mark_text: zhon
replace_and_mark_text: zhong
replace_and_mark_text: zhong w
replace_and_mark_text: zhong we
replace_and_mark_text: zhong wen
replace_text: 中文
```

Every marked update kept Undo at 0. The final callback resolved UTF-8 range
`0..9`, replaced it with 6 UTF-8 bytes / 2 UTF-16 units, cleared marked range,
changed state `Marked → Committed`, and changed Undo `0 → 1`. There was no
`unmark_text`. One `⌘Z` restored the original text and Selection `0..0`; one
`⌘⇧Z` restored `中文` and Selection `6..6` UTF-8 (`2..2` UTF-16).

### Enter commit sequence

**Needs user manual verification.** Select scenario 2 and repeat with Enter.

### Candidate-number sequence

**Needs user manual verification.** Select scenario 3 and choose one candidate
with its number key.

### Escape cancel sequence

**Failed — original text and Selection were not restored.** The test selected
`English` at UTF-8 `12..19` / UTF-16 `10..17`, entered marked `xian zai`, and
then pressed Escape. The termination callback was:

```text
replace_and_mark_text(
    replacement range: implicit, resolved UTF-8 12..20,
    replacement text length: 0
)
```

It changed `Marked → AmbiguousTermination`, cleared the marked range, kept Undo
at 0, and moved Selection from `20..20` to `12..12`. It did not call
`replace_text` or `unmark_text`. The current conservative implementation
removed the temporary marked text but did not restore the original `English`
fragment or its `12..19` Selection. `Reset Scenario` restored the controlled
fixture after the trace was copied.

### Click and focus-loss sequences

**Needs user manual verification.** Scenarios 5–7 separately record an editor
click, focus transfer to a rendered GPUI control, and native window
deactivation/reactivation. Focus events and input-handler callbacks share one
monotonic sequence, making their order observable.

### Input-method switch sequence

**Needs user manual verification.** Scenario 8 starts a Simplified Pinyin
composition and then changes the active macOS input method. The result must be
classified only from the captured public callbacks, not from observing the
input-source switch itself.

## 5. Meaning of `unmark_text`

The locked public trait describes `unmark_text` only as removal of the IME
composing state. The macOS bridge forwards AppKit `unmarkText` directly; it
does not add a commit/cancel flag. The locked gpui-component Editor commits its
private Undo transaction on this callback, but that is component policy, not
extra information in the public callback.

The Space and Escape traces did not call `unmark_text`, so its real meaning
remains:

> **Needs user manual verification.** If semantically different user actions
> produce the same public callback sequence, record
> `Public callback sequence is semantically ambiguous` and do not choose a
> commit or cancel policy.

## 6. Composition transaction and Selection evidence

Pure modeled-sequence tests prove:

- multiple marked updates add no Undo item;
- an explicit modeled commit adds exactly one transaction;
- one Undo restores the original affected fragment and Selection;
- one Redo restores committed text and Selection;
- a modeled cancel restores the original fragment and Selection with no Undo;
- an ambiguous empty-mark or unmark sequence creates no transaction; and
- an explicit later commit can resolve the retained ambiguous composition as
  one transaction.

The real Space test now confirms one Chinese commit transaction plus correct
Undo/Redo Selection restoration for the tested insertion. The real Escape test
confirms that the current runtime does not restore an existing Selection when
it receives the observed empty marked update.

## 7. Caret bounds coordinate path

The public `InputHandler` comment calls the return value screen coordinates,
but the locked macOS implementation defines the operative contract more
precisely:

1. Umark shapes each real line with GPUI's text system.
2. `ShapedLine::x_for_index` provides x for the checked UTF-8 caret offset.
3. Umark combines the element's window-coordinate content origin, real line
   height, padding, line index, and vertical scroll offset.
4. Umark returns that **GPUI window-coordinate** rectangle.
5. `gpui_macos::first_rect_for_character_range` adds the native window frame
   origin and flips y to create AppKit's screen rectangle.

This is the same pattern used by the locked gpui-component Editor, which adds
the `ElementInputHandler` bounds origin before returning its rectangle.

The insertion caret, red dashed debug marker, diagnostics value, and
`bounds_for_range` callback all use the same `range_bounds` geometry function.
There is no fixed window origin, fixed first-line y, fixed glyph width, or
fixed line height.

## 8. Multiline and scroll test area

The controlled String contains 30 lines. The editor viewport is height-limited
and handles vertical wheel/trackpad deltas. Every shaped-line origin is:

```text
content window y + real line height × line index - vertical scroll offset
```

The test controls provide first/middle/last caret placement and top/middle/
bottom scrolling. The caret bounds returned after scrolling are derived from
the already scroll-adjusted shaped-line origins. This is only a candidate-
position Spike; it is not virtualized product scrolling.

## 9. Candidate-window visual matrix

| Scenario | Caret marker implementation | macOS candidate result |
|---|---|---|
| Ordinary single visible line | Implemented | Needs user manual verification |
| Multiple visible lines | Implemented | Needs user manual verification |
| Window moved | Window-local bounds plus current native frame path | Needs user manual verification |
| Window resized | Layout rebuilt from new element bounds | Needs user manual verification |
| Vertically scrolled | Scroll offset subtracted from line origins | Needs user manual verification |
| Caret at visible bottom | `Go to Last Line` / `Scroll to Bottom` available | Needs user manual verification |

The red dashed marker makes the diagnostic split observable:

- marker wrong: Umark layout/range calculation is wrong;
- marker right but system panel wrong: GPUI/AppKit coordinate handoff is suspect;
- both aligned: candidate path passes that scenario.

## 10. Automatic tests

`umark-source-editor` currently has 33 tests: the two retained Step 3B tests
and 31 low-level Proof tests. Step 3C-2A adds modeled callback replay, strict
ambiguity, the 100-event trace/JSON privacy boundary, first/middle/last-line
geometry, padding, scrolling, resize, Chinese/Emoji byte positions, and
UTF-16-to-UTF-8 caret-path coverage.

The tests use only sequences labelled **modeled sequence**. They are not
documented as standard macOS callback sequences.

## 11. Manual procedure

Run:

```bash
cargo run -p umark-app --locked
```

For each remaining in-app scenario (Space and Escape are already recorded):

1. select the scenario;
2. click `Reset Scenario`;
3. perform only the stated operation with macOS Simplified Pinyin;
4. compare the candidate panel with the red dashed caret marker when relevant;
5. click `Copy Trace as JSON` before unrelated interaction; and
6. return the JSON and the visual result using `Passed`, `Failed`, or
   `Needs user manual verification`.

For commit scenarios, also run one `⌘Z` and one `⌘⇧Z` and report text,
Selection, marked range, and Undo delta. For the scroll scenario, use lines
25–30 and place the caret near the visible viewport bottom.

## 12. Current decision

> **B2. Input and Umark-owned Undo are feasible, but real IME callback
> semantics and candidate positioning still have explicit risks.**

B1 is not selected because Escape restoration currently fails, Enter and
candidate-number commits remain uncaptured, click/focus/input-method-switch
termination remains unclassified, and candidate placement remains visually
unchecked. C is not selected because the public interfaces exposed distinct
Space and Escape callback shapes and can express the needed state; the safe
policy for empty marked updates still requires comparison with the remaining
termination scenarios.

## 13. Known risks

- The tested Escape sequence uses an empty marked update and currently loses
  the replaced fragment/Selection. It must not be classified globally until
  click, focus-loss, and input-method-switch traces are compared.
- `unmark_text` was not emitted by either the tested Space or Escape sequence.
- An ambiguous scenario intentionally blocks Undo/Redo until reset or a later
  explicit committed callback; this is diagnostic behavior, not product UX.
- Candidate-window position has not yet been visually verified in any required
  scenario on this build.
- The String and UTF-16 conversion remain short-Proof implementations and make
  no 10 MB claim.
- The 30-line painter is not virtualized, wrapped, or a formal editor viewport.
- Scalar navigation/deletion remains unchanged; grapheme work is explicitly
  deferred.
- The locked `block v0.1.6` future-incompatibility notice remains recorded and
  no dependency revision was moved.
