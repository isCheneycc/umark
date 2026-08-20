# Umark Implementation Status

## Current Milestone

M0 — Step 3C-2A: Real macOS Chinese IME callbacks and candidate positioning

## Outcome

Step 3C-2A instrumentation and controlled geometry are implemented within the
technical-Spike boundary. The default native page still uses only:

```text
GPUI EntityInputHandler / ElementInputHandler
  -> Umark-owned short String SpikeBuffer
  -> Umark-owned Selection and composition snapshot
  -> Umark-owned fragment transaction Undo/Redo
  -> GPUI shaped text, 30-line controlled scroll, caret bounds
```

It does not use `gpui_component::input::Editor` or its Buffer/Undo. The current
decision remains:

> **B2. Input and Umark-owned Undo are feasible, but real IME callback
> semantics and candidate positioning still have explicit risks.**

The application builds and launches. With the user's explicit authorization,
Codex captured real macOS Simplified Pinyin marked callbacks using per-key
computer control. Space commit and its Undo/Redo round trip passed. Escape
produced a distinct empty marked callback but the current conservative runtime
failed to restore the selected original text and Selection. Candidate-window
overlays remain outside the app-scoped capture and are not reported as Passed.

Detailed evidence and the manual matrix are in
`docs/MACOS_IME_CALLBACKS.md`. ADR 004 remains Decision B.

## Step 3C-1 User Verification Update

The user completed these checks on the **Umark-owned low-level Proof**:

| Check | Status |
|---|---|
| Undo | Passed |
| Redo | Passed |
| Clear | Passed |
| `⌘Z` | Passed |
| `⌘⇧Z` | Passed |

These results do not apply to the excluded
`gpui_component::input::Editor`. They confirm that Umark's Button, shortcut,
and programmatic Action routes use the same `SpikeBuffer` Undo/Redo methods. Undo replays
the range stored in the transaction and is independent of the caret position
at execution time.

That Step 3C-1 checkpoint remains B2. Step 3C-2A has since captured real Space
and Escape callbacks, but Escape restoration failed and candidate-window
placement remains unverified.

## Corrected Step 3B Finding

The component Editor has two separate failures:

- focus routing can prevent an Editor Action from arriving; and
- after a delivered Action, private Undo can restore an incorrect,
  caret-position-dependent Selection.

The status remains `Failed — incorrect selection/caret restoration`.
`gpui_component::input::Editor` is excluded from formal Source Editor
candidates and its private Undo was not patched, wrapped, or mirrored.

## Preserved Baseline

- Existing 15-package Cargo Workspace: unchanged.
- Rust toolchain: Rust 1.97.1.
- Target: `aarch64-apple-darwin`.
- GPUI dependency pins: unchanged.
- No manifest or `Cargo.lock` change.
- No upstream source or Cargo Git checkout change.
- The known transitive `block v0.1.6` future-incompatibility notice remains.

## Selected Revisions

| Dependency | Repository | Full commit SHA |
|---|---|---|
| `gpui-component` | `https://github.com/longbridge/gpui-component.git` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| `gpui-base` | `https://github.com/longbridge/gpui-component.git` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| Zed GPUI | `https://github.com/zed-industries/zed` | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

## Completed in Step 3C-2A

- [x] Read the architecture, 3A/3B/3C-1 reports, ADR 004, status, exact locked
  GPUI input traits, and macOS `NSTextInputClient` forwarding source.
- [x] Recorded the user's Step 3C-1 Undo/Redo/Clear/shortcut results without
  transferring them to the excluded component Editor.
- [x] Added structured event kinds for committed input, marked input, unmark,
  text/Selection/marked queries, Selection updates, bounds, point lookup, and
  focus gain/loss.
- [x] Added a 100-event in-memory ring with monotonic timestamps, before/after
  state, UTF-16 and UTF-8 ranges, replacement lengths, Selection, marked range,
  history lengths, and caret bounds.
- [x] Added `Clear Trace` and `Copy Trace as JSON`; no full document is logged
  or persisted, and optional text summaries are capped at 24 characters.
- [x] Replaced the Step 3C-1 unmark policy with conservative
  `AmbiguousTermination`: no silent commit, cancel, or Undo transaction.
- [x] Applied the same conservative policy to empty marked updates until real
  macOS traces establish a reliable cancel sequence.
- [x] Retained original composition text/Selection so a later explicit commit,
  modeled cancel, or Reset Scenario remains deterministic.
- [x] Added 12 in-app real-input scenarios for Space, Enter, candidate number,
  Escape, editor/control clicks, focus loss, input-method switching, selection
  replacement, window move/resize, and scrolled-bottom caret.
- [x] Added 30 controlled lines, a height-limited viewport, wheel/trackpad
  vertical scrolling, and first/middle/last plus top/middle/bottom controls.
- [x] Made shaped glyph x, actual line height, padding, element window origin,
  line index, and scroll offset part of caret geometry.
- [x] Made the visible insertion caret, red debug marker, diagnostics, and
  `bounds_for_range` use the same `range_bounds` function.
- [x] Documented that locked `gpui_macos` converts the returned GPUI
  window-coordinate rectangle into AppKit screen coordinates.
- [x] Added modeled callback replay, ambiguity, trace/JSON privacy, scrolling,
  resize, Chinese/Emoji, and UTF-16 caret-path tests.
- [x] Did not add dependencies, change revisions, or modify an upstream
  checkout.

## Current Automatic-Test Coverage

`umark-source-editor` has 33 tests:

- 2 retained Step 3B low-level input tests;
- checked UTF-8/UTF-16 conversions and invalid boundaries;
- fragment transactions, caret-independent Undo/Redo, Selection restoration,
  and Redo invalidation;
- modeled composition update/commit/cancel/ambiguous replay;
- commit after an ambiguous unmark/empty-mark sequence;
- 100-event trace retention and truncated-summary JSON output; and
- first/middle/last-line, padding, scroll, resize, Chinese/Emoji, and UTF-16
  caret mapping.

All callback sequences in tests are labelled modeled. They are not claimed as
real macOS standard sequences.

## Manual Verification

| Scenario | Status |
|---|---|
| Umark-owned Undo / Redo / Clear | Passed (user) |
| Umark-owned `⌘Z` / `⌘⇧Z` | Passed (user) |
| Space commit callback sequence | Passed: marked updates followed by explicit `replace_text` |
| Enter commit callback sequence | Needs user manual verification |
| Candidate-number callback sequence | Needs user manual verification |
| Escape cancel callback sequence | Failed: empty marked update entered ambiguity; selected `English` and Selection were not restored |
| End by clicking editor | Needs user manual verification |
| End by focusing another GPUI control | Needs user manual verification |
| End by native window focus loss | Needs user manual verification |
| End by switching input method | Needs user manual verification |
| Chinese replacement of existing Selection | Needs user manual verification |
| Chinese commit Undo/Redo granularity and Selection | Passed for Space commit: one transaction, `0..0 ↔ 6..6` UTF-8 |
| Candidate position at ordinary/multiline caret | Needs user manual verification |
| Candidate position after window move | Needs user manual verification |
| Candidate position after resize | Needs user manual verification |
| Candidate position after vertical scroll at visible bottom | Needs user manual verification |

Application launch is not counted as any IME or candidate-window pass.

## Validation

| Command | Result |
|---|---|
| `./scripts/check-gpui-revision.sh` | Passed; component/base are both `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`, GPUI/platform resolve only Zed `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |
| `cargo metadata --format-version 1 --locked` | Passed (exit 0) |
| `cargo tree -i gpui` | Passed; one `gpui 0.2.2` package source at Zed `e0931d5a…` |
| `cargo check --workspace --locked` | Passed (exit 0) |
| `cargo fmt --all --check` | Passed (exit 0) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed (exit 0) |
| `cargo test --workspace --locked` | Passed: 33 passed, 0 failed; all 33 are `umark-source-editor` tests |
| `cargo run -p umark-app --locked` | Built and launched without an observed panic; stopped with `Ctrl-C` after the startup smoke check, so normal close and all real UI/IME behavior remain unverified |

The unchanged transitive `block v0.1.6` future-incompatibility notice appeared
during Cargo build/test commands. It did not fail the commands, and no locked
dependency was moved to suppress it.

## Modified Files

- `crates/umark-source-editor/src/low_level_input_spike/mod.rs`
- `crates/umark-source-editor/src/low_level_input_spike/buffer.rs`
- `crates/umark-source-editor/src/low_level_input_spike/composition.rs`
- `crates/umark-source-editor/src/low_level_input_spike/input_handler.rs`
- `crates/umark-source-editor/src/low_level_input_spike/element.rs`
- `crates/umark-source-editor/src/low_level_input_spike/geometry.rs` (new)
- `crates/umark-source-editor/src/low_level_input_spike/trace.rs` (new)
- `crates/umark-ui/src/shell.rs`
- `docs/MACOS_IME_CALLBACKS.md` (new)
- `docs/LOW_LEVEL_INPUT_SPIKE.md`
- `docs/adr/004-source-editor-adapter.md`
- `docs/IMPLEMENTATION_STATUS.md`

No Cargo manifest or lockfile changed.

## Known Limitations and Risks

- Real Simplified Pinyin Space and Escape callbacks have been captured on this
  build. Enter, candidate-number, click, focus-loss, and input-source-switch
  semantics remain unclassified.
- Escape emitted an empty `replace_and_mark_text`, not `unmark_text`; the
  current runtime removed temporary text but failed to restore the selected
  original fragment and Selection.
- `unmark_text` remains unobserved. The empty marked update identifies the
  tested Escape path, but whether the same public sequence is reused by click,
  focus loss, or input-source switching remains unresolved; ambiguous scenarios
  intentionally create no Undo item and block history until resolution or
  reset.
- Candidate placement remains visually unverified in ordinary, moved,
  resized, and scrolled cases.
- This remains a short-String Spike; UTF-16 mapping scans it and makes no 10 MB
  performance claim.
- The 30-line painter and scroll model are controlled test code, not a formal
  wrapped/virtualized editor viewport.
- Up/down behavior is minimal; scalar movement/deletion remains unchanged.
  Grapheme-safe editing is deferred.
- No complete mouse Selection, accessibility, clipboard suite, syntax
  highlighting, or product editor API exists.
- The app remains a Cargo binary rather than a packaged `.app`.
- `block v0.1.6` retains its known future-incompatibility notice.

## Explicitly Not Implemented

- Formal `DocumentBuffer`, Rope, formal `EditTransaction`, or Source Editor.
- Grapheme-safe movement/deletion or a 10 MB benchmark.
- Markdown, Comrak, Tree-sitter, highlighting, Rich Editor, or Preview.
- File I/O, workspace UI, file tree, tabs, outline, or autosave.
- Swift, Rust FFI, Xcode, Quick Look, AppKit `NSTextView`, or WebView.
- Upstream fork, vendor, patch, or dependency revision change.

## Next Step

Not started. Ten scenarios plus visual candidate results remain, and the empty
marked-update policy requires an explicit follow-up decision after comparing
the remaining termination traces. No Grapheme, formal editor, document-core,
or Swift FFI step was executed.
