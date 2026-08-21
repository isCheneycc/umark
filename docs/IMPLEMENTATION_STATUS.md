# Umark Implementation Status

## Current Milestone

M0 — Step 3C-2D: Candidate-window B1 acceptance

## Outcome

Step 3C-2D is complete with the result:

> **B1 — under the currently locked GPUI revisions, current macOS, and the
> Simplified Pinyin environment, low-level GPUI input, Umark-owned
> Buffer/Selection/Undo, Composition, and the candidate-window coordinate
> path are verified.**

The user visually verified the ordinary first-line, multiline-middle,
moved-window, resized-window, and scrolled-bottom candidate positions. The
Step 3C-2C cancellation result remains **C2C-P1**.

The default page remains a short-`String` technical Spike:

```text
GPUI EntityInputHandler / ElementInputHandler
  -> Umark-owned SpikeBuffer and Selection
  -> Umark-owned composition snapshot
  -> Umark-owned fragment transaction Undo/Redo
  -> GPUI shaped text, controlled scroll, and caret bounds
```

It does not use `gpui_component::input::Editor` or its private Buffer/Undo.

## Preserved baseline

- Baseline commit: `13b14f05f920bfbbcfbecd2ebb728ad8d9f06367`.
- Workspace: existing 15 Cargo packages, unchanged.
- Rust: 1.97.1.
- Target: `aarch64-apple-darwin`.
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.
- Cargo manifests, `Cargo.lock`, dependency revisions, and upstream sources:
  unchanged.
- The known transitive `block v0.1.6` future-incompatibility notice remains;
  no dependency was moved to suppress it.

## Step 3C-1 user verification retained

These passed results apply only to Umark's low-level Proof:

| Check | Result |
|---|---|
| Undo | Passed |
| Redo | Passed |
| Clear | Passed |
| `cmd-z` | Passed |
| `cmd-shift-z` | Passed |

Umark Undo uses saved transaction ranges and Selection, so it does not depend
on the caret at execution time. This does not rehabilitate the excluded
`gpui_component::input::Editor`.

## Step 3C-2C policy

```text
active composition + empty replace_and_mark_text
-> validate the current temporary fragment
-> reuse cancel_composition()
-> restore original text and exact selection_before
-> clear marked/composition state
-> Cancelled, with no transaction or history mutation

no active composition + empty replace_and_mark_text
-> explicit no-op

active composition + replace_text
-> explicit CompositionCommit, one transaction

active composition + unmark_text
-> AmbiguousTermination
```

The rule uses no physical-key name, timer, replacement-content, input-source,
focus-loss, or candidate-visibility inference. A consistency mismatch returns
an error before mutation rather than partially restoring state.

## Real macOS verification

Simplified Pinyin was entered one physical key at a time with the
user-authorized OpenAI bundled Computer Use integration; kimi-cu was not used.
For Space commit, the Pinyin keys were entered first and Space was then pressed
to commit the Chinese candidate.

| Scenario | Result |
|---|---|
| Escape over selected `English` | Passed: original text and Selection `12..19` UTF-8 / `10..17` UTF-16 restored; history stayed 0/0 |
| Escape at insertion caret | Passed: temporary text removed, caret restored to `0..0`, history stayed 0/0 |
| Space commit after per-key `zhongwen` | Passed: explicit `replace_text("中文")`, one transaction, keyboard Undo/Redo restored `0..0 <-> 6..6` UTF-8 |
| Enter commit after per-key `zhongwen` | Passed: explicit raw-Pinyin `replace_text`, no newline, one transaction |
| Candidate number 2 after per-key `shi` | Passed: explicit `replace_text("时")`, one transaction |
| Click another editor point | Passed: explicit commit occurred before the independent Selection move |
| Focus another GPUI control | Passed as an observation: `focus_lost` only; mark stayed active and history did not change |

Fresh application processes isolated critical scenarios because the locked
public GPUI API cannot discard a retained native `NSTextInputContext` session.

Real trace index:
[`docs/ime-traces/step-3c-2c/INDEX.md`](ime-traces/step-3c-2c/INDEX.md).

## Automatic-test coverage

`umark-source-editor` has 43 tests. Step 3C-2C adds focused coverage for:

- selected-text and insertion-point Escape cancellation;
- incremental marked updates and reversed Selection restoration;
- pre-existing Undo/Redo/last-transaction preservation;
- ordinary input and Undo/Redo after cancellation;
- no-active empty-update no-op and atomic mismatch failure;
- explicit Chinese, raw-Pinyin, and Selection-replacement commit regressions;
  and
- Trace order, zero history delta, bounded privacy, and unchanged
  `umark-ime-trace-v1` schema.

All 43 tests pass. Evidence-derived replay tests are not mislabeled as real
macOS traces.

## Candidate-window acceptance

The red marker and `bounds_for_range` share one geometry source. Because the
candidate panel is system-owned, the Step 3C-2D result comes from direct user
visual inspection rather than app-scoped capture:

| Scenario | Result |
|---|---|
| Ordinary first line | Passed |
| Multiline middle | Passed |
| After moving the window | Passed |
| After resizing the window | Passed |
| Lines 25–30 with the caret at the visible bottom after scrolling | Passed |

This acceptance is scoped to the locked GPUI revisions, current macOS, and
verified Simplified Pinyin environment. Any of those changing requires a new
callback and candidate-position verification pass.

## Validation

| Command | Result |
|---|---|
| `cargo test -p umark-source-editor --locked` | Passed: 43 passed, 0 failed |
| `git diff --check` | Passed |

The full Step 3C-2C quality-gate results remain recorded in
`docs/STEP_3C_2C_HANDOFF.md`; Step 3C-2D changes documentation only.

## Step 3C-2D modified files

- `docs/MACOS_IME_CALLBACKS.md`
- `docs/LOW_LEVEL_INPUT_SPIKE.md`
- `docs/SOURCE_EDITOR_FEASIBILITY.md`
- `docs/adr/004-source-editor-adapter.md`
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/STEP_3C_2D_HANDOFF.md`

No Rust/UI code, Cargo manifest, lockfile, dependency pin, or trace changed.

## Known limitations

- The cancellation rule is evidence-backed only for the locked GPUI revisions,
  current macOS behavior, and tested Simplified Pinyin path; changes require
  revalidation.
- `unmark_text` remains unobserved and deliberately Ambiguous.
- The public GPUI API cannot reset a retained native IME context.
- Candidate-panel acceptance is environment-specific and must be repeated after
  a GPUI, macOS, or supported input-method change.
- The Proof is a short `String` with a controlled 30-line non-virtualized
  viewport; it makes no Rope, 10 MB, or formal-editor claim.
- Grapheme-safe navigation/deletion remains deferred.
- The app remains a Cargo binary rather than a packaged product application.

## Explicitly not implemented

No formal `DocumentBuffer`, Rope, formal Source Editor API, grapheme editor,
Markdown, syntax highlighting, Rich Editor, Preview, file/workspace UI, Swift,
Rust FFI, Quick Look, AppKit `NSTextView`, WebView, upstream fork, dependency
upgrade, or 10 MB benchmark was implemented.

## Stop statement

Step 3C-2D is complete. No candidate-window code fix, Grapheme work,
`DocumentBuffer`, formal Source Editor, Markdown, Swift/FFI, or Quick Look work
was included in this step.
