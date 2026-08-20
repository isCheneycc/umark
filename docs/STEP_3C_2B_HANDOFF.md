# Umark Step 3C-2B Handoff

## 1. Scope and application revision

This handoff covers only:

> real macOS Simplified Pinyin termination evidence and candidate-window
> acceptance preparation, without changing composition termination policy.

- Base commit: `08c2f02acb5bb97eab6a73140ea1bd51175e751f`
- Capture date: 2026-08-20 (Asia/Shanghai)
- Rust: 1.97.1
- Target: `aarch64-apple-darwin`
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`

The worktree contains a small Step 3C-2B trace-observability change after the
base commit. It adds Umark `undo` / `redo` events and accurate keyboard
source reconciliation; it does not change input or composition semantics.

## 2. Completed real scenarios

| Scenario | Status |
|---|---|
| Enter commit | Completed |
| Candidate-number commit | Completed |
| Click another editor location | Completed |
| Focus another GPUI control | Completed |
| Native window focus loss and return | Completed |
| Input-source switch | Completed |
| Chinese replacement of an existing Selection | Completed |
| Native Edit-menu Undo / Redo | Completed |
| Undo, new input, Redo invalidation | Completed |

Previously accepted Step 3C-2A evidence remains:

- Space commit: Passed.
- Escape restoration: Failed under current conservative policy.

## 3. Incomplete acceptance items

Only the system candidate-overlay visual checks remain:

1. ordinary first line;
2. multiline middle;
3. after moving the window;
4. after resizing the window; and
5. lines 25–30 with the caret at the visible bottom after scrolling.

All are **Needs user manual verification**. App-scoped capture can verify the
red marker, but cannot see or accept the system-owned candidate panel.

## 4. Real trace paths

Index:
[`ime-traces/step-3c-2b/INDEX.md`](ime-traces/step-3c-2b/INDEX.md)

- [`enter-commit.json`](ime-traces/step-3c-2b/enter-commit.json)
- [`candidate-number-commit.json`](ime-traces/step-3c-2b/candidate-number-commit.json)
- [`click-editor-location.json`](ime-traces/step-3c-2b/click-editor-location.json)
- [`focus-other-control.json`](ime-traces/step-3c-2b/focus-other-control.json)
- [`window-focus-loss.json`](ime-traces/step-3c-2b/window-focus-loss.json)
- [`input-source-switch.json`](ime-traces/step-3c-2b/input-source-switch.json)
- [`replace-existing-selection.json`](ime-traces/step-3c-2b/replace-existing-selection.json)
- [`native-menu-undo-redo.json`](ime-traces/step-3c-2b/native-menu-undo-redo.json)
- [`redo-invalidation.json`](ime-traces/step-3c-2b/redo-invalidation.json)

The JSON files use `umark-ime-trace-v1`, parse successfully, retain callback
order, and contain no absolute user path. No modeled sequence is stored in the
real evidence directory.

## 5. Callback Fingerprint table

| Scenario | Public termination Fingerprint | Final semantic result |
|---|---|---|
| Space | `marked* -> replace_text` | Explicit Chinese commit |
| Enter | `marked* -> replace_text` | Explicit raw-Pinyin commit; no newline |
| Candidate number | `marked* -> replace_text` | Explicit selected-candidate commit |
| Escape | `marked* -> empty-marked` | Ambiguous in current runtime; restoration failed |
| Editor click | `marked* -> point lookup -> replace_text -> selection_updated` | Explicit raw-Pinyin commit, then click Selection |
| Other control | `marked* -> focus_lost only` | Composition remains marked |
| Native window focus loss | `marked* -> no termination callback` | Composition remains marked |
| Input-source switch | `marked* -> replace_text` | Explicit raw-Pinyin commit |

## 6. Commit-scenario common features

Every accepted explicit commit:

- ended in the public `replace_text` callback;
- cleared the marked range;
- changed the state to `Committed`;
- added exactly one Undo transaction; and
- did not emit `unmark_text`.

The content selected by the system varies. Enter and input-source switching
committed raw Pinyin on this machine, while Space and candidate-number
selection committed Chinese. That content difference does not change the
public commit boundary.

## 7. Cancel or non-terminating scenario features

- Escape alone emitted the tested empty marked update. The current runtime
  enters `AmbiguousTermination`, creates no Undo entry, and fails to restore
  the original selected fragment/Selection.
- Focusing another GPUI control emitted only `focus_lost`; marked text and
  temporary content remained.
- Native window deactivation/reactivation emitted no input-handler focus or
  termination callback; marked text remained.
- Neither focus path reused Escape's empty-marked Fingerprint.

## 8. `unmark_text`

`unmark_text` did not appear in Space, Enter, candidate-number, Escape,
editor-click, control-focus, native-focus-loss, input-source-switch, or
Selection-replacement evidence. No real semantic meaning is assigned to it.

## 9. Public callback ambiguity

No two completed operations with conflicting final semantics produced the same
termination Fingerprint. No identical public sequence led to both restored and
committed final text.

The matrix therefore does **not** trigger the Step 3C-2B E2 stop condition.

## 10. Is Escape safe to repair now?

The evidence is sufficient to propose a narrow Step 3C-2C rule for the
observed empty marked update:

- the empty marked update occurred only for the tested Escape cancellation;
- all tested commits used `replace_text`;
- click, control focus, window focus loss, and input-source switching did not
  share the empty-marked shape.

This is evidence for a future implementation decision, not an implementation.
Step 3C-2B still leaves empty marked updates and `unmark_text` in
`AmbiguousTermination`.

## 11. Selection and history evidence

Chinese Selection replacement:

- original `English`: UTF-8 `12..19`, UTF-16 `10..17`;
- committed `现在`: final UTF-8 Selection `18..18`, UTF-16 `12..12`;
- one Undo restored `English` and `12..19`;
- one Redo restored `现在` and `18..18`.

Native Edit-menu actions used transaction 1 and the same Umark-owned methods.
The separate U.S.-layout sequence `A -> Undo -> B -> Redo` left text `B`
and Redo 0; the attempted Redo had no available transaction.

## 12. Candidate-window acceptance

The red dashed caret marker is visible and shares the exact
`range_bounds` result returned to GPUI. It followed middle/last-line scrolling
and was recomputed after native resize during this run.

| Visual check | Result |
|---|---|
| Ordinary first line | Needs user manual verification |
| Multiline middle | Needs user manual verification |
| Window moved | Needs user manual verification |
| Window resized | Needs user manual verification |
| Scrolled lines 25–30, visible-bottom caret | Needs user manual verification |

Pass only when the macOS candidate panel is near the marker and follows window
movement, resize, and scroll.

## 13. Scenario isolation limitation

The Umark Reset action cannot clear a marked session retained inside the native
`NSTextInputContext`; no such operation is exposed by locked public GPUI.
The first window-focus-loss attempt was contaminated by the previous control
focus test, rejected, and not saved. Later potentially non-terminating
scenarios used a newly launched GPUI process.

No private AppKit call, upstream modification, key-based semantic guess, or
timer was introduced.

## 14. Result

> **E1 — evidence sufficient.**

E1 means the callback matrix is complete enough for a separately scoped
Step 3C-2C decision. It does not mean B1 or product readiness. ADR 004 remains
Decision B and overall low-level status remains B2.

## 15. Validation

Final Step 3C-2B validation commands and exit results are recorded in
[`IMPLEMENTATION_STATUS.md`](IMPLEMENTATION_STATUS.md).

## 16. Recommended next action

After user review, the next separately authorized task may be:

> Step 3C-2C: implement and test only the evidence-backed composition
> termination policy.

The five candidate-panel checks can be completed independently by the user.
Do not begin formal Source Editor, DocumentBuffer, Rope, Markdown, Grapheme
editing, Swift FFI, or Quick Look as part of that policy change.

## 17. Explicit non-change statement

Step 3C-2B did **not** change:

- empty marked update classification;
- `unmark_text` classification;
- focus-loss behavior;
- Selection-change behavior; or
- any Composition commit/cancel rule.

Step 3C-2C and every later implementation step remain unexecuted.
