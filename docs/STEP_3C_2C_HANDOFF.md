# Umark Step 3C-2C Handoff

## 1. Scope and baseline

This handoff covers only the evidence-backed composition termination policy:

> restore the pre-composition fragment and exact Selection when the locked
> macOS Simplified Pinyin path terminates an active composition with an empty
> `replace_and_mark_text` callback.

- Baseline commit: `e222ea0869f8b657bc6e0cee1c08608d8e8e2c8e`.
- Rust: 1.97.1.
- Target: `aarch64-apple-darwin`.
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.
- Existing 15-package Workspace: unchanged.
- Cargo manifests, `Cargo.lock`, and dependency revisions: unchanged.

This is still a short-`String` technical Spike. It is not the formal Source
Editor, `DocumentBuffer`, Rope, Markdown, grapheme editing, Swift/FFI, or Quick
Look.

## 2. Evidence used

Step 3C-2B established this real callback matrix for the locked environment:

- Space, Enter, candidate-number, editor-click, and input-source-switch commits
  all terminate through explicit `replace_text`.
- Escape alone terminates through an empty `replace_and_mark_text` update.
- Focusing another GPUI control emits only `focus_lost` and keeps the mark.
- Native window focus loss does not terminate the composition.
- No accepted real scenario emitted `unmark_text`.
- No two tested operations with conflicting semantics shared a termination
  Fingerprint.

The old Escape failure remains preserved in `STEP_3C_2A_HANDOFF.md`. Step
3C-2C does not rewrite that historical evidence.

## 3. Implemented state rules

The final rules are:

```text
active composition + empty replace_and_mark_text
-> verify current temporary range still equals current_text
-> cancel_composition()
-> restore original_range with original_text
-> restore selection_before exactly, including anchor/head direction
-> clear marked range and composition snapshot
-> CompositionPhase::Cancelled
-> CompositionOutcome::Cancelled
-> no transaction and no Undo/Redo/last-transaction mutation

no active composition + empty replace_and_mark_text
-> CompositionOutcome::IgnoredNoActiveComposition
-> no mutation; preserve the current phase

active composition + replace_text
-> explicit commit through the existing commit_composition path
-> one CompositionCommit transaction

active composition + unmark_text
-> AmbiguousTermination
-> preserve the temporary composition snapshot
-> no transaction
```

The active empty-marked path reuses the existing `cancel_composition()`; the
old ambiguous empty-marked helper was deleted. If the current affected text no
longer matches the saved temporary composition text, cancellation returns an
error before any restoration mutation. The snapshot, Selection, mark, and
history remain available for diagnosis.

No physical Escape/Space/Enter/number key, timer, input content, input-source
identity, focus transition, or candidate visibility is consulted.

## 4. Automatic evidence

`umark-source-editor` now has 43 tests, all passing. New coverage proves:

- evidence-derived Escape Selection replay restores `English`, exact
  Selection, mark, phase, and history;
- insertion cancellation restores the original caret and text;
- `z -> zh -> zho -> zhong -> empty` performs one restoration with no residue;
- reversed Selection restores the original anchor/head direction;
- pre-existing Undo, Redo, and `last_transaction_id` survive cancellation and
  remain usable;
- ordinary input, Undo, and Redo work immediately after cancellation;
- an empty marked update without an active composition is an explicit no-op;
- failed consistency validation is atomic;
- `unmark_text` remains Ambiguous;
- Chinese, raw-Pinyin, and existing-Selection commits remain one transaction
  with exact Undo/Redo Selection restoration; and
- Cancel Trace retains order, zero history delta, bounded privacy, and schema
  `umark-ime-trace-v1` without the former `modeled-only cancel` note.

These replay tests are explicitly evidence-derived from the current trace
matrix, not a claim about every macOS or input-method version.

## 5. Real macOS results

Real Simplified Pinyin was entered one physical key at a time using the
user-authorized OpenAI bundled Computer Use integration. Kimi-cu was not used.
Critical scenarios used fresh application processes because the locked public
GPUI API cannot clear a retained native `NSTextInputContext` session.

### Escape replacing an existing Selection — Passed

Selected `English` at UTF-8 `12..19` / UTF-16 `10..17`, entered marked
`xian zai`, then pressed Escape.

Final callback:

```text
replace_and_mark_text(empty)
Marked -> Cancelled
temporary range UTF-8 12..20
Selection 20..20 -> 12..19 UTF-8
Selection 18..18 -> 10..17 UTF-16
marked 12..20 -> None
Undo 0 -> 0; Redo 0 -> 0
```

The controlled text again contained the original `English`. A subsequent
keyboard Undo reported `no transaction available` and left text and Selection
unchanged.

### Escape at an insertion caret — Passed

Entered marked `xian zai` at the initial caret, then pressed Escape. The
temporary text disappeared, original content remained byte-for-byte, caret
returned to `0..0`, marked range cleared, phase became Cancelled, and history
remained 0/0.

### Commit regressions — Passed

| Scenario | Terminal callback | Result |
|---|---|---|
| Space after per-key `zhongwen` | `replace_text("中文")` | `Marked -> Committed`; one transaction; keyboard Undo/Redo restored `0..0 <-> 6..6` UTF-8 |
| Enter after per-key `zhongwen` | `replace_text("zhongwen")` | raw Pinyin committed; no newline; one transaction |
| Candidate number 2 after per-key `shi` | `replace_text("时")` | selected candidate committed; one transaction |
| Click another editor point during marked `xian zai` | point lookup, `replace_text("xianzai")`, Selection update | explicit commit occurs before independent Selection movement |
| Focus another GPUI control during marked `xian zai` | `focus_lost` only | mark and composition remain active; no commit, cancel, or history |

Real traces are indexed at
[`ime-traces/step-3c-2c/INDEX.md`](ime-traces/step-3c-2c/INDEX.md).

## 6. Result classification

> **C2C-P1 — strategy and real verification passed.**

The policy passes because both Escape cases restore exact state without
history pollution, all explicit commit regressions retain `replace_text`,
`unmark_text` remains Ambiguous, and no key/timer/content heuristic exists.

The broader architecture status remains:

> **B2 — public low-level input and Umark-owned Undo are feasible, but the
> five candidate-panel visual checks remain incomplete.**

B1 is not selected merely because the cancellation policy now passes.

## 7. Candidate-window status

All five system-overlay checks remain **Needs user manual verification**:

1. ordinary first line;
2. multiline middle;
3. after moving the window;
4. after resizing the window; and
5. lines 25–30 with the caret at the visible bottom after scrolling.

The red marker and GPUI callback share one geometry source, but app-scoped
capture cannot visually accept the system-owned candidate panel.

## 8. Validation

| Command | Result |
|---|---|
| `./scripts/check-gpui-revision.sh` | Passed; component/base pins match; one Zed GPUI source |
| `cargo metadata --format-version 1 --locked` | Passed, exit 0 |
| `cargo tree -i gpui` | Passed; one `gpui 0.2.2` source at `e0931d5a…` |
| `cargo check --workspace --locked` | Passed, exit 0 |
| `cargo fmt --all --check` | Passed, exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, exit 0 |
| `cargo test -p umark-source-editor --locked` | Passed: 43 passed, 0 failed |
| `cargo test --workspace --locked` | Passed: 43 passed, 0 failed across the Workspace |
| `cargo run -p umark-app --locked` | Built and launched the native app; the final validation process was stopped with `Ctrl-C` after launch, while real IME scenarios ran against the same built binary in isolated processes |

The known locked `block v0.1.6` future-incompatibility notice remains and was
not addressed by moving dependencies.

## 9. Modified files

Rust/UI:

- `crates/umark-source-editor/src/low_level_input_spike/buffer.rs`
- `crates/umark-source-editor/src/low_level_input_spike/composition.rs`
- `crates/umark-source-editor/src/low_level_input_spike/input_handler.rs`
- `crates/umark-source-editor/src/low_level_input_spike/mod.rs`
- `crates/umark-ui/src/shell.rs` (test-page milestone label only)

Documents:

- `docs/MACOS_IME_CALLBACKS.md`
- `docs/LOW_LEVEL_INPUT_SPIKE.md`
- `docs/SOURCE_EDITOR_FEASIBILITY.md`
- `docs/adr/004-source-editor-adapter.md`
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/STEP_3C_2C_HANDOFF.md`
- `docs/ime-traces/step-3c-2c/INDEX.md`
- seven real JSON traces under `docs/ime-traces/step-3c-2c/`

No manifest, lockfile, dependency pin, upstream source, or Cargo Git checkout
changed.

## 10. Known limitations

- The policy is evidence-backed for the locked GPUI revision, current macOS,
  and tested Simplified Pinyin behavior. It must be revalidated after any of
  those change.
- `unmark_text` remains unobserved and deliberately Ambiguous.
- The public GPUI API still cannot reset a retained native IME context.
- Candidate-panel position has not passed the five user visual checks.
- The implementation remains a short-String, 30-line, non-virtualized Spike;
  no Rope, 10 MB claim, formal editor, or grapheme-safe editing is implied.
- The transient `.app` used for Computer Use targeting was a test-only wrapper
  under `/tmp`, not product packaging and not a repository artifact.

## 11. Stop statement

Step 3C-2C is complete. No candidate-window fix, Grapheme work,
`DocumentBuffer`, formal Source Editor, Markdown, Swift/FFI, or Quick Look step
was started.
