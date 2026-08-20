# Step 3C-2B real macOS IME trace index

## Capture metadata

- Evidence type: real macOS Simplified Pinyin input, not modeled replay.
- Input source: `com.apple.inputmethod.SCIM.ITABC` unless a scenario explicitly
  switches to the U.S. keyboard layout.
- Capture date: 2026-08-20 (Asia/Shanghai).
- Application base commit: `08c2f02acb5bb97eab6a73140ea1bd51175e751f`.
- Input control: user-authorized per-key control through the OpenAI bundled
  Computer Use integration. Bulk text injection was not used as IME evidence.
- Schema: `umark-ime-trace-v1`.
- Privacy: each JSON contains callback kinds, bounded summaries, ranges,
  lengths, Selection, marked range, history counts, state, and caret bounds.
  It contains no full document, absolute user path, clipboard history, input
  method account data, or modeled sequence.

The first seven captures used the code at the base commit. The native-menu and
Redo-invalidation captures additionally used the uncommitted Step 3C-2B test
observability patch that records `undo` / `redo` events and their resolved
source. That patch does not change composition classification or editing
semantics.

## Trace files

| File | Real scenario | Result |
|---|---|---|
| [`enter-commit.json`](enter-commit.json) | Enter after marked `zhongwen` | `marked* -> replace_text`; commits raw `zhongwen`, no newline, Undo `0 -> 1` |
| [`candidate-number-commit.json`](candidate-number-commit.json) | Number 2 after marked `shi` | `marked* -> replace_text`; commits `时`, Undo `0 -> 1` |
| [`click-editor-location.json`](click-editor-location.json) | Click another editor location during marked `xian zai` | `marked* -> point_index_requested -> replace_text -> selection_updated`; commits raw `xianzai`, then moves caret |
| [`focus-other-control.json`](focus-other-control.json) | Click the dedicated GPUI control during marked `xian zai` | `marked* -> focus_lost only`; temporary marked text remains and Undo stays 0 |
| [`window-focus-loss.json`](window-focus-loss.json) | Raise Finder, then return, during marked `xian zai` | No termination or focus callback after the marked updates; composition remains marked and Undo stays 0 |
| [`input-source-switch.json`](input-source-switch.json) | Switch Simplified Pinyin to U.S. during marked `xian zai` | `marked* -> replace_text`; commits raw `xianzai`, clears mark, Undo `0 -> 1` |
| [`replace-existing-selection.json`](replace-existing-selection.json) | Replace selected `English` with Space-committed `现在` | One composition transaction; Selection `12..19 -> 18..18`; Undo/Redo restores both states |
| [`native-menu-undo-redo.json`](native-menu-undo-redo.json) | Native Edit menu Undo and Redo after the Chinese Selection replacement | `undo` and `redo` both have `source=menu`, transaction 1, and exact Selection/history restoration |
| [`redo-invalidation.json`](redo-invalidation.json) | U.S. input `A`, keyboard Undo, input `B`, keyboard Redo attempt | New input clears Redo; attempted Redo reports no transaction, text remains `B`, Undo 1 / Redo 0 |

The already accepted real Space and Escape evidence remains documented in
[`../../MACOS_IME_CALLBACKS.md`](../../MACOS_IME_CALLBACKS.md) and
[`../../STEP_3C_2A_HANDOFF.md`](../../STEP_3C_2A_HANDOFF.md). It is not
duplicated here as invented JSON.

## Scenario isolation note

`Reset Scenario` resets Umark's `SpikeBuffer`, history, Selection, trace, and
composition snapshot. The locked public GPUI API does not expose a method to
discard the native `NSTextInputContext` marked session. A control-focus test
proved that macOS can retain that platform session after Umark resets its own
state. To prevent cross-scenario contamination, every subsequent scenario that
could retain a platform composition began in a newly launched GPUI application
process. The invalid contaminated window-focus-loss attempt was discarded and
was not saved as evidence.
