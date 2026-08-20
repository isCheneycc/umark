# Umark Step 3C-2A Cloud Handoff

## 1. Document purpose

This document is the compact handoff for another GPT or engineer continuing
Umark after M0 Step 3C-2A. It records the implemented Proof boundary, actual
macOS Simplified Pinyin evidence, current architecture decision, failed cases,
and the remaining acceptance work.

It must be read together with:

- `docs/MACOS_IME_CALLBACKS.md` for the detailed callback report;
- `docs/LOW_LEVEL_INPUT_SPIKE.md` for the owned Buffer/Undo Proof;
- `docs/SOURCE_EDITOR_FEASIBILITY.md` for the component-Editor investigation;
- `docs/adr/004-source-editor-adapter.md` for the architecture decision; and
- `docs/IMPLEMENTATION_STATUS.md` for the current milestone status.

Status date: **2026-08-20**.

## 2. Locked environment

Do not move these revisions while investigating this Spike:

| Item | Locked value |
|---|---|
| Rust | `1.97.1` |
| Target | Apple Silicon macOS |
| `gpui-component` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| `gpui-base` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| Zed GPUI | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

The dependency graph has one GPUI source. The known `block v0.1.6`
future-incompatibility notice is recorded but is not a reason to update the
locked GPUI dependencies.

## 3. Architecture boundary already established

`gpui_component::input::Editor` is excluded from consideration as Umark's
formal Source Editor. Its public API exposes whole-value observation after a
change, keeps an inaccessible internal Undo history, and demonstrated incorrect
caret/Selection restoration during the Step 3B keyboard tests.

The active technical Proof uses only the public low-level path:

```text
macOS keyboard / input method
        ↓
GPUI EntityInputHandler / ElementInputHandler
        ↓
UTF-16 replacement range + replacement text
        ↓
Umark-owned short String SpikeBuffer
        ↓
Umark-owned Selection + CompositionState
        ↓
Umark-owned fragment transactions and Undo/Redo
        ↓
GPUI shaped-text drawing and caret bounds
```

This is technical validation code. It is not `DocumentBuffer`, Rope, the
formal Source Editor API, a 10 MB implementation, or a product editor.

## 4. Step 3C-1 accepted evidence

The user manually verified the Umark-owned low-level Proof:

| Check | Result |
|---|---|
| Undo button | Passed |
| Redo button | Passed |
| Clear | Passed |
| `⌘Z` | Passed |
| `⌘⇧Z` | Passed |

Button, shortcut, and Umark Action routes call the same transaction history.
Undo uses the edit range and Selection stored in the transaction; it does not
derive the edit location from the caret at Undo execution time. These results
do not apply to the excluded gpui-component Editor.

## 5. Step 3C-2A implementation

The low-level Proof now includes:

- a bounded 100-event structured IME trace;
- callback kind, monotonic time, UTF-16/UTF-8 ranges, replacement lengths,
  before/after composition state, Selection, marked range, history lengths,
  and caret bounds;
- `Clear Trace` and `Copy Trace as JSON`;
- controlled scenarios for commit, cancel, focus changes, window changes,
  selection replacement, and scrolling;
- 30 lines of controlled content and minimal vertical scrolling;
- one shaped-text caret calculation shared by the painted caret/debug marker,
  diagnostics, and `bounds_for_range`; and
- modeled composition replay and geometry tests.

No physical-key classification, timer inference, input-content inference,
private GPUI interface, upstream modification, AppKit `NSTextView`, or WebView
was added.

## 6. Actual Simplified Pinyin test method

The macOS input source was switched to Simplified Pinyin. Input was sent one
physical key at a time through authorized computer control so it passed through
the real system input method.

An initial bulk `type_text("zhongwen")` attempt inserted ASCII directly and
bypassed IME. It was rejected as evidence and the scenario was reset. Only the
per-key marked-text traces below count as evidence. Kimi CU was not used; only
the explicitly authorized OpenAI bundled Computer Use integration was used.

## 7. Actual Space commit result — Passed

Scenario: caret at the start of the controlled document, type `zhongwen` one
key at a time, then press Space.

Observed callbacks:

```text
replace_and_mark_text: "z"
replace_and_mark_text: "zh"
replace_and_mark_text: "zho"
replace_and_mark_text: "zhon"
replace_and_mark_text: "zhong"
replace_and_mark_text: "zhong w"
replace_and_mark_text: "zhong we"
replace_and_mark_text: "zhong wen"
replace_text:            final Chinese candidate
```

The final `replace_text` transition was:

```text
composition: Marked -> Committed
resolved UTF-8 replacement range: 0..9
replacement: 6 UTF-8 bytes / 2 UTF-16 units ("中文")
Selection: 9..9 -> 6..6 UTF-8
marked range: 0..9 -> None
Undo stack: 0 -> 1
```

`unmark_text` was not emitted.

One `⌘Z` removed the entire committed Chinese candidate and restored Selection
to `0..0`. One `⌘⇧Z` restored the candidate and Selection to UTF-8 `6..6`
(UTF-16 `2..2`). The commit therefore forms one Umark-owned transaction for
this tested path.

## 8. Actual Escape result — Failed restoration

Scenario: select the first `English` fixture fragment, type `xianzai` one key at
a time so it becomes marked text, then press Escape.

Composition start state:

```text
original selected fragment: "English"
Selection UTF-8: 12..19
Selection UTF-16: 10..17
Undo stack: 0
```

Seven non-empty `replace_and_mark_text` callbacks produced marked text through
`xian zai`. Escape then emitted:

```text
callback: replace_and_mark_text
replacement: empty
composition: Marked -> AmbiguousTermination
resolved UTF-8 replacement range: 12..20
Selection: 20..20 -> 12..12
marked range: 12..20 -> None
Undo stack: 0 -> 0
```

There was no `replace_text` and no `unmark_text`.

The temporary marked text was removed, but the original selected `English`
fragment and original `12..19` Selection were not restored. This is a real
failure, not an unverified item. The conservative runtime intentionally did not
create an Undo transaction and reported `AmbiguousTermination`.

## 9. Interpretation of the callback evidence

The tested Space and Escape operations have distinguishable public callback
shapes:

- Space commit ends with non-marked `replace_text`.
- Escape ends with an empty `replace_and_mark_text`.

However, an empty marked update must not yet be promoted to a universal Cancel
signal. Click-in-editor, focus-another-control, native focus loss, and
input-source switching may reuse the same public sequence with different
semantics. Those traces must be compared first. The implementation must not use
the last physical key, a timer, or text content to guess intent.

`unmark_text` remains unobserved in both real paths, so its real macOS semantics
are still unresolved.

## 10. Candidate-window status

Candidate-window positioning is **Needs user manual verification** in all
required cases:

- ordinary single-line and multiline positions;
- after moving the window;
- after resizing the window;
- after vertical scrolling; and
- at a caret near the visible viewport bottom.

The app-scoped Computer Use capture did not include the system-owned candidate
overlay, so application launch and caret-marker geometry cannot be treated as
visual acceptance. The user must compare the macOS candidate panel with the red
dashed caret marker directly on screen.

## 11. Automated validation baseline

The completed Step 3C-2A implementation previously passed:

```text
./scripts/check-gpui-revision.sh
cargo metadata --format-version 1 --locked
cargo tree -i gpui
cargo check --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -p umark-app --locked
```

`umark-source-editor` had 33 passing tests and 0 failures. The later real Space
and Escape exercise changed documentation only, so the full Cargo suite was not
rerun for that documentation-only update.

Automated modeled sequences prove state-machine mechanics; they do not prove
real macOS callback semantics or candidate-window placement.

## 12. Current decision

The decision remains:

> **B2. Input and Umark-owned Undo are feasible, but IME/caret behavior still
> has explicit risks.**

B1 is not justified because:

- real Escape restoration currently fails;
- Enter and candidate-number commit traces are not captured;
- editor click, control click, focus loss, and input-source-switch termination
  semantics are not classified; and
- candidate positioning has not been visually accepted after move, resize, or
  scroll.

C is not selected because the public interfaces do provide pre-apply
replacement range/text, distinguish marked updates from explicit committed
replacement, accept Umark-owned caret bounds, and support a Umark-owned Buffer
and transaction history without upstream changes.

ADR 004 therefore remains Decision B, with Step 3C-2A at B2.

## 13. Remaining real-input matrix

| Scenario | Current status |
|---|---|
| Space commit callback | Passed |
| Space commit one Undo transaction | Passed |
| Space Undo/Redo Selection restoration | Passed |
| Escape cancellation/restoration | Failed |
| Enter commit callback | Needs user manual verification |
| Candidate-number commit callback | Needs user manual verification |
| Click another editor location | Needs user manual verification |
| Focus another GPUI control | Needs user manual verification |
| Native window focus loss | Needs user manual verification |
| Switch input source during composition | Needs user manual verification |
| Chinese commit replacing existing Selection | Needs user manual verification |
| Native Edit-menu Undo/Redo | Needs user manual verification |
| Candidate position: ordinary/multiline | Needs user manual verification |
| Candidate position after move | Needs user manual verification |
| Candidate position after resize | Needs user manual verification |
| Candidate position after scroll/bottom caret | Needs user manual verification |

## 14. Constraints for the next investigator

Until the remaining Step 3C-2A evidence is captured:

1. Keep all locked GPUI revisions unchanged and preserve a single GPUI source.
2. Do not reintroduce `gpui_component::input::Editor` as the formal input
   owner or attempt to wrap its private Undo.
3. Do not classify composition termination from Space, Enter, Escape, candidate
   number, or any other physical key.
4. Do not use a timer or candidate-text content to infer commit/cancel.
5. Do not modify upstream GPUI/gpui-component and do not add a Fork,
   `NSTextView`, or WebView.
6. Do not promote this short-String model to `DocumentBuffer` or claim 10 MB
   suitability.
7. Preserve full structured traces for every remaining manual scenario.
8. Compare all empty-marked-update and `unmark_text` termination traces before
   changing the conservative state machine.
9. Keep the result at B2 unless every B1 manual acceptance condition is met.

Do not proceed to Grapheme work, formal Source Editor implementation,
DocumentBuffer, Markdown, Rich Editor, Swift FFI, or Quick Look as part of this
unfinished Step 3C-2A validation.
