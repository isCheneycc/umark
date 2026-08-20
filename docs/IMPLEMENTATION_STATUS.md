# Umark Implementation Status

## Current Milestone

M0 — Step 3C-2B: Real IME termination matrix and candidate-window acceptance
preparation

## Outcome

Step 3C-2B completed the requested real macOS Simplified Pinyin callback
matrix without changing the composition termination policy.

The callback-evidence result is:

> **E1 — evidence is sufficient to scope a separate Step 3C-2C policy change.**

The architectural result remains:

> **B2 — low-level input and Umark-owned Undo are feasible, but Escape
> restoration and candidate-panel visual acceptance remain open.**

The default Spike remains:

```text
GPUI EntityInputHandler / ElementInputHandler
  -> Umark-owned short String SpikeBuffer
  -> Umark-owned Selection and composition snapshot
  -> Umark-owned fragment transaction Undo/Redo
  -> GPUI shaped text, controlled 30-line scroll, caret bounds
```

It does not use `gpui_component::input::Editor` or its Buffer/Undo.

## Preserved baseline

- Workspace: existing 15 Cargo packages, unchanged.
- Rust: 1.97.1.
- Target: `aarch64-apple-darwin`.
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.
- No manifest, lockfile, dependency, upstream source, or Cargo Git checkout
  change.
- The known transitive `block v0.1.6` future-incompatibility warning remains;
  no dependency was moved to suppress it.

## Step 3C-1 user verification retained

These results apply only to Umark's low-level Proof:

| Check | Result |
|---|---|
| Undo | Passed |
| Redo | Passed |
| Clear | Passed |
| `cmd-z` | Passed |
| `cmd-shift-z` | Passed |

Umark Undo uses transaction ranges and does not depend on the caret position at
execution time. These results do not rehabilitate the excluded
`gpui_component::input::Editor`.

## Step 3C-2B real callback matrix

| Scenario | Result |
|---|---|
| Space commit | Passed in Step 3C-2A: `marked* -> replace_text`, one transaction |
| Enter commit | Captured: `marked* -> replace_text`; raw `zhongwen`, no newline, one transaction |
| Candidate number | Captured: `marked* -> replace_text`; candidate `时`, one transaction |
| Escape | Failed in Step 3C-2A: `marked* -> empty-marked`; current policy does not restore original Selection |
| Click editor location | Captured: point lookup, explicit commit, then Selection update |
| Focus another GPUI control | Captured: `focus_lost` only; marked composition remains |
| Native window focus loss | Captured: no handler termination callback; marked composition remains |
| Input-source switch | Captured: explicit `replace_text` of raw Pinyin |
| Replace existing Selection | Passed: `English` / `12..19` and `现在` / `18..18` Undo/Redo round-trip |
| Native Edit menu Undo/Redo | Passed: same Umark transaction, exact Selection/history restoration |
| Undo then new input | Passed: Redo stack becomes 0 and Redo does not restore the old branch |

All accepted explicit commit scenarios terminate with `replace_text`.
The empty marked update occurred only in the tested Escape scenario. No
accepted trace emitted `unmark_text`, and no two operations with conflicting
semantics shared the same termination Fingerprint.

## Composition policy deliberately unchanged

Step 3C-2B still uses:

```text
replace_text during composition
-> Explicit Commit

empty replace_and_mark_text during composition
-> AmbiguousTermination

unmark_text during composition
-> AmbiguousTermination
```

There is no key-name, text-content, input-source, or timer heuristic. Escape
still fails restoration under this conservative policy. Any fix belongs to a
separately authorized Step 3C-2C.

## Test-tool observability change

The bounded trace now includes Umark `undo` and `redo` events with action
source, transaction ID or unavailable-history result, before/after Selection,
and history lengths. GPUI reports a keyboard-resolved keystroke after Action
dispatch, so the latest matching action event is relabelled to `keyboard`
without changing its sequence or executing the action twice.

This is the only Rust behavior changed in Step 3C-2B. It does not alter text
input, composition classification, transaction application, or candidate
geometry.

## Real trace evidence

Index:
[`docs/ime-traces/step-3c-2b/INDEX.md`](ime-traces/step-3c-2b/INDEX.md)

Saved real traces:

- `enter-commit.json`
- `candidate-number-commit.json`
- `click-editor-location.json`
- `focus-other-control.json`
- `window-focus-loss.json`
- `input-source-switch.json`
- `replace-existing-selection.json`
- `native-menu-undo-redo.json`
- `redo-invalidation.json`

All nine files parse as JSON and contain no absolute user path. Modeled
sequences are not stored in this evidence directory.

## Scenario isolation finding

`Reset Scenario` clears Umark's text, Selection, history, trace, and
composition snapshot, but the locked public GPUI API has no method that discards
a native `NSTextInputContext` marked session. After focusing another GPUI
control, the system composition survived a Umark reset and contaminated the
first attempted window-focus-loss run.

That invalid trace was discarded. Subsequent scenarios capable of retaining
platform composition started in a new GPUI application process. No private
AppKit call, upstream patch, physical-key inference, or timer workaround was
added.

## Candidate-window acceptance

Codex confirmed the app-local red marker uses the same geometry source as
`bounds_for_range`, follows first/middle/last-line controls and scroll, and is
recomputed after native resize. The system candidate overlay is outside the
app-scoped capture, so these remain:

| Scenario | Status |
|---|---|
| Ordinary first line | Needs user manual verification |
| Multiline middle | Needs user manual verification |
| Window moved | Needs user manual verification |
| Window resized | Needs user manual verification |
| Lines 25–30, caret at visible bottom after scroll | Needs user manual verification |

Application launch or a visible red marker alone is not a candidate-position
pass.

## Automatic-test coverage

`umark-source-editor` now has 34 tests:

- 2 retained Step 3B public-input proof tests;
- checked UTF-8/UTF-16 conversions and invalid boundaries;
- fragment transactions, caret-independent Undo/Redo, Selection restoration,
  and Redo invalidation;
- modeled composition update/commit/cancel/ambiguity behavior;
- bounded Trace/JSON privacy behavior;
- first/middle/last-line, padding, scroll, resize, Chinese/Emoji, and UTF-16
  caret mapping; and
- Step 3C-2B history-action source reconciliation without Trace reordering.

Modeled tests remain labelled modeled and are not presented as macOS callback
evidence.

## Validation

| Command | Result |
|---|---|
| `./scripts/check-gpui-revision.sh` | Passed; component/base pins match and GPUI/platform have one Zed source at `e0931d5a…` |
| `cargo metadata --format-version 1 --locked` | Passed, exit 0 |
| `cargo tree -i gpui` | Passed; one `gpui 0.2.2` package source at Zed `e0931d5a…` |
| `cargo check --workspace --locked` | Passed, exit 0 |
| `cargo fmt --all --check` | Passed, exit 0 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, exit 0 |
| `cargo test --workspace --locked` | Passed: 34 passed, 0 failed; the other Workspace crates have 0 tests |
| `cargo run -p umark-app --locked` | Built and launched; native window close ended the process normally with exit 0 |

The known `block v0.1.6` notice is expected and is not a failure.

## Step 3C-2B modified files

- `crates/umark-source-editor/src/low_level_input_spike/mod.rs`
- `crates/umark-source-editor/src/low_level_input_spike/trace.rs`
- `docs/MACOS_IME_CALLBACKS.md`
- `docs/LOW_LEVEL_INPUT_SPIKE.md`
- `docs/adr/004-source-editor-adapter.md`
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/STEP_3C_2B_HANDOFF.md`
- `docs/ime-traces/step-3c-2b/INDEX.md`
- nine real JSON files under `docs/ime-traces/step-3c-2b/`

No Cargo manifest or lockfile changed.

## Known limitations

- Escape restoration remains failed and unfixed.
- `unmark_text` remains unobserved.
- Native IME context cannot be reset through the locked public GPUI API.
- Candidate-panel position still needs the user's five visual checks.
- The Proof uses a short `String`; it makes no Rope or 10 MB claim.
- The 30-line scroll/painter is not a formal editor viewport.
- Grapheme-safe navigation/deletion is still deferred.
- The app remains a Cargo binary rather than a packaged product application.

## Explicitly not implemented

No formal `DocumentBuffer`, Rope, formal Source Editor API, Grapheme editor,
Markdown, syntax highlighting, Rich Editor, Preview, file/workspace UI, Swift,
Rust FFI, Quick Look, AppKit `NSTextView`, WebView, upstream fork, dependency
upgrade, or 10 MB benchmark was implemented.

## Next step

Not started. If authorized separately, Step 3C-2C may implement only the
evidence-backed composition termination policy. Candidate-window visual
acceptance can be supplied independently by the user. No next implementation
step was executed here.
