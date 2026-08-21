# Umark Implementation Status

## Current Milestone

M0 — Step 3C-2C: Evidence-backed composition termination policy

## Outcome

Step 3C-2C is complete with the narrow result:

> **C2C-P1 — the evidence-backed cancellation policy and its real macOS
> regressions passed.**

The broader low-level Source Editor feasibility result remains:

> **B2 — public low-level input and Umark-owned Undo are feasible, but the five
> system candidate-window positions still need user visual acceptance.**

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

- Baseline commit: `e222ea0869f8b657bc6e0cee1c08608d8e8e2c8e`.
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

The red marker and `bounds_for_range` share one geometry source. App-scoped
capture cannot visually accept the system-owned candidate panel, so all five
remain **Needs user manual verification**:

1. ordinary first line;
2. multiline middle;
3. after moving the window;
4. after resizing the window; and
5. lines 25–30 with the caret at the visible bottom after scrolling.

## Validation

| Command | Result |
|---|---|
| `./scripts/check-gpui-revision.sh` | Passed; component/base pins match and only one Zed GPUI source resolves |
| `cargo metadata --format-version 1 --locked` | Passed, exit 0 |
| `cargo tree -i gpui` | Passed; one `gpui 0.2.2` source at Zed `e0931d5a…` |
| `cargo check --workspace --locked` | Passed, exit 0 |
| `cargo fmt --all --check` | Passed, exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, exit 0 |
| `cargo test -p umark-source-editor --locked` | Passed: 43 passed, 0 failed |
| `cargo test --workspace --locked` | Passed: 43 passed, 0 failed across the Workspace |
| `cargo run -p umark-app --locked` | Built and launched the native application; the final validation process was stopped with `Ctrl-C` after launch, while real IME verification used the same built binary in isolated processes |

## Step 3C-2C modified files

Rust/UI:

- `crates/umark-source-editor/src/low_level_input_spike/buffer.rs`
- `crates/umark-source-editor/src/low_level_input_spike/composition.rs`
- `crates/umark-source-editor/src/low_level_input_spike/input_handler.rs`
- `crates/umark-source-editor/src/low_level_input_spike/mod.rs`
- `crates/umark-ui/src/shell.rs` (test-page milestone label only)

Documents/evidence:

- `docs/MACOS_IME_CALLBACKS.md`
- `docs/LOW_LEVEL_INPUT_SPIKE.md`
- `docs/SOURCE_EDITOR_FEASIBILITY.md`
- `docs/adr/004-source-editor-adapter.md`
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/STEP_3C_2C_HANDOFF.md`
- `docs/ime-traces/step-3c-2c/INDEX.md`
- seven real JSON traces under `docs/ime-traces/step-3c-2c/`

No Cargo manifest or lockfile changed.

## Known limitations

- The cancellation rule is evidence-backed only for the locked GPUI revisions,
  current macOS behavior, and tested Simplified Pinyin path; changes require
  revalidation.
- `unmark_text` remains unobserved and deliberately Ambiguous.
- The public GPUI API cannot reset a retained native IME context.
- Candidate-panel position still needs the five user visual checks.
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

Step 3C-2C is complete. No candidate-window fix, Grapheme work,
`DocumentBuffer`, formal Source Editor, Markdown, Swift/FFI, or Quick Look step
was started.
