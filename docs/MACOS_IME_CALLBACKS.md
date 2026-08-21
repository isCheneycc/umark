# Umark macOS IME Callback and Candidate-Position Spike

## Scope and status

This report includes the real evidence gathered in M0 Steps 3C-2B and 3C-2C
and the Step 3C-2D user acceptance of all five candidate-window positions.
Step 3C-2C applies the narrowly scoped cancellation rule justified by the
3C-2B matrix and verifies it with fresh real macOS Simplified Pinyin runs. It
describes a short-String technical Proof built on public GPUI low-level input
interfaces. It is not a formal Source Editor, `DocumentBuffer`, Rope,
Markdown implementation, grapheme editor, Swift/FFI bridge, or Quick Look
extension.

The dependency pins did not move:

| Dependency | Revision |
|---|---|
| `gpui-component` / `gpui-base` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| Zed GPUI | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

The termination-matrix traces are indexed in
[`ime-traces/step-3c-2b/INDEX.md`](ime-traces/step-3c-2b/INDEX.md), and the
fixed-policy/regression traces are indexed in
[`ime-traces/step-3c-2c/INDEX.md`](ime-traces/step-3c-2c/INDEX.md). They were
captured on 2026-08-20 with real macOS Simplified Pinyin and user-authorized
per-key control. Candidate overlays are system UI and are not visible in
app-scoped captures; on 2026-08-21 the user completed the required visual
checks and reported all five positions as **Passed**.

Step 3C-2B remains classified **E1**. Step 3C-2C is classified **C2C-P1**:
the policy and real Escape/commit regressions passed. With the Step 3C-2D
candidate-position acceptance, the architectural result is **B1** for the
locked environment.

## 1. Public low-level input path

The Proof implements `gpui::EntityInputHandler`, installs
`gpui::ElementInputHandler<LowLevelInputSpike>` with
`Window::handle_input`, and owns text, Selection, composition, and history.

Locked-source locations:

- Zed `crates/gpui/src/input.rs:10–96`: `EntityInputHandler`.
- Zed `crates/gpui/src/input.rs:100–188`: `ElementInputHandler`.
- Zed `crates/gpui/src/platform.rs:1635–1745`: UTF-16 platform input
  contract corresponding to `NSTextInputClient`.
- Zed `crates/gpui/src/window.rs:4739–4755`: focused handler installation.
- Zed `crates/gpui_macos/src/window.rs:2849–2969`: macOS forwarding for
  Selection, marked range, candidate bounds, committed text, marked text, and
  unmark.

The trace records these public callbacks plus Umark history actions:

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
undo
redo
```

No gpui-component Editor or EditorState owns any part of this Proof.

## 2. Trace format and privacy

The in-memory ring retains at most 100 events. Each JSON event records sequence,
monotonic elapsed microseconds, callback kind, composition before/after,
requested UTF-16 and resolved UTF-8 range, replacement lengths, bounded
replacement summary, Selection, marked range, history lengths, caret bounds,
and a diagnostic note where relevant.

The schema remains `umark-ime-trace-v1`. Text summaries are capped at 24
Unicode scalar values. The saved evidence contains no complete document,
absolute user path, input-method account data, unrelated clipboard content, or
modeled sequence.

The Step 3C-2B test-only observability patch adds `undo` and `redo` trace
events. It records source and transaction ID, and reconciles the action source
to `keyboard` after GPUI's resolved-keystroke observation without executing
the action twice. It does not change composition classification.

## 3. Evidence-backed composition policy

| Public callback/state | Current Proof behavior |
|---|---|
| `replace_text` while composing | Explicit commit; one fragment-only `CompositionCommit` |
| empty `replace_and_mark_text` while composing | Validate the current temporary fragment, restore the saved original fragment and exact Selection, clear the mark/snapshot, and enter `Cancelled` without history |
| empty `replace_and_mark_text` with no active composition | Explicit ignored/no-op outcome; preserve text, Selection, history, and current phase |
| `unmark_text` while composing | `AmbiguousTermination`; preserve the snapshot and create no transaction |

No physical-key, input content, input-source identity, or timer heuristic is
part of the state machine.

## 4. Unified real callback Fingerprint matrix

| Scenario | Callback Fingerprint | Final text result | Undo delta | Selection result | Current semantic classification |
|---|---|---|---:|---|---|
| Space commit | `marked* -> replace_text` | `中文` committed | +1 | Undo/Redo restored `0..0 <-> 6..6` UTF-8 | Explicit Commit |
| Enter commit | `marked* -> replace_text` | raw `zhongwen` committed; no newline | +1 | Undo/Redo restored `0..0 <-> 8..8` | Explicit Commit |
| Candidate number | `marked* -> replace_text` | candidate 2 committed `时` | +1 | `0..0 -> 3..3` UTF-8; Undo/Redo restored | Explicit Commit |
| Escape | `marked* -> empty-marked` | original `English` restored | 0 | Passed; exact original `12..19` UTF-8 / `10..17` UTF-16 Selection restored | Explicit Cancel for the evidence-backed active-composition shape |
| Click editor | `marked* -> point lookup -> replace_text -> selection_updated` | raw `xianzai` committed, then caret moved | +1 | commit caret `7..7`, then click caret `121..121` | Explicit Commit, then Selection move |
| Focus control | `marked* -> focus_lost only` | temporary marked `xian zai` retained | 0 | `8..8`, marked `0..8` retained | Composition remains Marked |
| Window focus loss | `marked* -> no termination callback` | temporary marked `xian zai` retained after return | 0 | `8..8`, marked `0..8` retained | Composition remains Marked |
| Input-source switch | `marked* -> replace_text` | raw `xianzai` committed | +1 | final `7..7`, marked cleared | Explicit Commit |

The matrix contains no pair of semantically conflicting operations with an
identical termination Fingerprint. In particular, the tested Escape
`empty-marked` Fingerprint did not occur for editor click, control focus,
window focus loss, or input-source switching.

## 5. Scenario evidence

### 5.1 Space commit (accepted Step 3C-2A evidence)

Per-key `zhongwen` produced eight marked updates followed by
`replace_text("中文")`. Marked updates kept Undo at 0. The final callback
cleared marked range and changed Undo `0 -> 1`. One Undo and Redo restored
both text and Selection. No `unmark_text` occurred.

### 5.2 Enter commit

Per-key `zhongwen` followed by Enter produced eight marked updates and a final
`replace_text("zhongwen")`. On this machine Enter committed the raw Pinyin
instead of the highlighted Chinese candidate. It did not insert a newline,
cleared marked range, and created one transaction.

### 5.3 Candidate-number commit

Per-key `shi` followed by candidate number 2 produced three marked updates and
`replace_text("时")`. It cleared marked range and created one transaction.
Its termination shape matches Space and Enter: the content differs, but the
public semantic boundary is the same explicit committed-text callback.

### 5.4 Escape

The historical Step 3C-2A trace selected `English` at UTF-8 `12..19`, built
marked `xian zai`, and received an empty `replace_and_mark_text`. The former
conservative runtime entered `AmbiguousTermination` and failed restoration;
that old failure remains preserved as evidence.

Step 3C-2C replays the same real operation under the evidence-backed policy.
The empty marked callback changed `Marked -> Cancelled`, restored the original
`English`, restored UTF-8 Selection `12..19` / UTF-16 `10..17`, cleared the
mark and composition snapshot, and kept Undo/Redo at 0. A subsequent keyboard
Undo reported no transaction. A separate insertion-caret run restored the
original text and caret `0..0`, also with no history.

### 5.5 Click another editor location

The platform first requested a point index. It then sent
`replace_text("xianzai")`, creating one composition transaction and clearing
the mark, followed by `selection_updated` to the clicked caret
`121..121`. This is an explicit commit followed by an independent mouse
Selection change; it does not share Escape's empty-marked Fingerprint.

### 5.6 Focus another GPUI control

Clicking `Focus Other Control` emitted `focus_lost` after the marked
updates. It emitted no committed text, empty marked update, or unmark.
Temporary text and marked range remained, and Undo stayed 0.

### 5.7 Native window focus loss

Raising Finder and then returning to Umark emitted no input-handler
`focus_lost`, `focus_gained`, or text termination callback after the final
marked update. The GPUI FocusHandle remained the active input focus inside the
window even while the native application was inactive. Temporary text and
marked range remained, and Undo stayed 0.

### 5.8 Input-source switch

Switching from Simplified Pinyin to the U.S. layout during marked `xian zai`
sent `replace_text("xianzai")`. It explicitly committed raw Pinyin, cleared
the mark, and created one transaction. The input source was restored to
Simplified Pinyin after capture.

### 5.9 Replace an existing Selection

The fixed Selection was `English` at UTF-8 `12..19` / UTF-16 `10..17`.
Marked updates replaced only the current temporary range. Space committed
`现在` through `replace_text`, producing one transaction and final Selection
`18..18` UTF-8 / `12..12` UTF-16. Undo restored `English` and
`12..19`; Redo restored `现在` and `18..18`.

### 5.10 Native Edit menu Undo/Redo

The real macOS Edit menu invoked Umark-owned actions after the Chinese
Selection replacement. The trace records:

```text
undo source=menu transaction_id=1
  Selection 18..18 -> 12..19
  Undo 1 -> 0, Redo 0 -> 1

redo source=menu transaction_id=1
  Selection 12..19 -> 18..18
  Undo 0 -> 1, Redo 1 -> 0
```

Both routes use the same `perform_undo` / `perform_redo` transaction system
as buttons, shortcuts, and programmatic dispatch. No gpui-component Editor
action is involved.

### 5.11 Redo invalidation

With the U.S. layout, the real sequence `A -> keyboard Undo -> B -> keyboard
Redo attempt` ended with only `B`, Selection `1..1`, Undo 1, and Redo 0.
The attempted Redo records `source=keyboard; no transaction available`.
The new edit therefore clears the prior Redo branch.

## 6. Evidence comparison answers

1. Every tested explicit commit ends with `replace_text`.
2. Enter committed raw Pinyin on this machine and did not insert a newline.
3. Candidate-number, Space, Enter, editor-click commit, and input-source-switch
   commit share the same terminal `replace_text` semantic boundary.
4. The empty marked update appeared only in the tested Escape scenario.
5. Editor click is distinct: point lookup, explicit commit, then Selection.
6. Control focus is distinct: `focus_lost` only, composition retained.
7. Native window focus loss is distinct: no termination callback, composition
   retained.
8. Input-source switch is distinct: explicit `replace_text` commit.
9. `unmark_text` did not occur in any accepted real trace.
10. There is no observed user behavior to which a real `unmark_text` meaning
    can be assigned.
11. No two tested operations with conflicting final semantics produced the same
    termination Fingerprint.
12. No identical public termination sequence produced conflicting final text
    semantics in this matrix.

The Step 3C-2B evidence was sufficient for the narrowly scoped rule, and Step
3C-2C now applies and verifies it. This does not make empty marked updates a
universal macOS specification: the rule is scoped to the locked revision and
must be revalidated when GPUI, macOS, or input-method behavior changes.

## 7. Scenario isolation limitation

`Reset Scenario` clears Umark state and trace, but the locked public GPUI API
does not expose a way to discard the native `NSTextInputContext` marked
session. After the control-focus scenario, macOS retained the platform
composition across a Umark reset. The contaminated first window-focus-loss
attempt was rejected and not saved.

Every later scenario capable of retaining a platform composition began in a
newly launched GPUI process. This preserves evidence isolation without private
AppKit calls, an upstream patch, key-based inference, or a timer.

## 8. Candidate bounds and manual acceptance

Umark uses one `range_bounds` geometry source for the insertion caret, red
dashed marker, diagnostics, and `bounds_for_range`. It combines shaped glyph
x, actual line height, padding, element origin, line index, and vertical scroll
offset. Locked `gpui_macos` converts that GPUI window rectangle to screen
coordinates.

Codex confirmed that the red marker:

- appears on the first line;
- follows the middle-line control and controlled scroll;
- appears beside line 30 at the visible bottom; and
- is recomputed after native window zoom/resize.

Those app-local observations alone do not validate the macOS candidate
overlay. Step 3C-2D records the user's direct visual verification of the
system-owned panel.

| Candidate scenario | Current result |
|---|---|
| Ordinary first line | Passed — user visual verification |
| Multiline middle | Passed — user visual verification |
| After moving the window | Passed — user visual verification |
| After resizing the window | Passed — user visual verification |
| Lines 25–30 with caret at visible bottom after vertical scroll | Passed — user visual verification |

The user confirmed that the system candidate panel is anchored near the red
dashed marker and follows move, resize, and scroll. The result is based on
direct visual inspection, not an app-scoped screenshot.

## 9. Automatic tests

`umark-source-editor` now has 43 tests. Step 3C-2C adds evidence-derived
Escape Selection/insertion, reversed Selection, existing-history, no-active
empty update, failed-consistency atomicity, commit-regression, and Trace tests.
All replay tests remain explicitly evidence-derived or modeled; none is
presented as a universal macOS callback specification.

## 10. Result and decision boundary

> **Step 3C-2C: C2C-P1 — policy and real verification passed.**

Both real Escape cases restore exact owned state with zero history delta, and
Space, Enter, candidate-number, editor-click, and control-focus regressions
retain their observed callback semantics. `unmark_text` remains Ambiguous.
Overall status is now:

> **B1 — under the currently locked GPUI revisions, current macOS, and the
> Simplified Pinyin environment, low-level GPUI input, Umark-owned
> Buffer/Selection/Undo, Composition, and the candidate-window coordinate
> path are verified.**

## 11. Known limitations

- The active-composition empty-marked rule is evidence-backed for the locked
  environment and must be revalidated after GPUI, macOS, or input-method
  changes.
- `unmark_text` remains unobserved.
- Umark Reset cannot clear a retained native IME context through the locked
  public GPUI API; evidence capture used fresh processes where required.
- Candidate positioning must be revalidated after a GPUI revision, macOS, or
  supported input-method change; Step 3C-2D does not generalize beyond the
  locked environment.
- This remains a short-`String`, non-virtualized, 30-line test painter.
- UTF-16 mapping is not the future indexed 10 MB strategy.
- Grapheme-safe movement/deletion remains deferred.
- The locked `block v0.1.6` future-incompatibility warning remains recorded;
  no dependency was changed to suppress it.

Step 3C-2D is documentation-only. No formal editor, DocumentBuffer, Rope,
Markdown, Grapheme implementation, or Swift/FFI work was added.
