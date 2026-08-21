# Step 3C-2C real macOS IME trace index

## Capture metadata

- Evidence type: real macOS Simplified Pinyin input, one physical key at a
  time; no bulk text injection.
- Capture date: 2026-08-20 (Asia/Shanghai).
- Code baseline: `e222ea0869f8b657bc6e0cee1c08608d8e8e2c8e` plus the
  uncommitted Step 3C-2C policy change documented in this directory.
- Locked GPUI source: Zed
  `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.
- Locked gpui-component / gpui-base source:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Input control: user-authorized OpenAI bundled Computer Use through
  `node_repl` and `@oai/sky`; kimi-cu was not used.
- Process isolation: every critical scenario began in a newly launched Umark
  process so a retained native `NSTextInputContext` could not contaminate the
  next scenario.
- Schema: unchanged `umark-ime-trace-v1`.
- Privacy: all files parse as JSON and contain bounded summaries, ranges,
  Selection, marked state, history counts, and callback metadata. They contain
  no full controlled document or absolute user path.

The Rust binary was built from this working tree. A transient, untracked
`.app` wrapper under `/tmp` supplied a bundle identifier so the authorized
Computer Use integration could address the native process; it did not change
the binary or repository. The required `cargo run -p umark-app --locked`
launch was also executed separately.

## Evidence layers

The old real failure remains unchanged in
[`../../STEP_3C_2A_HANDOFF.md`](../../STEP_3C_2A_HANDOFF.md): Escape emitted an
empty marked update, removed temporary text, but failed to restore selected
`English` and its Selection under the former Ambiguous policy.

The files below are new real fixed/regression evidence. Evidence-derived Rust
replay tests live in `buffer.rs` and are not stored here or represented as real
macOS traces.

## Real trace files

| File | Real operation | Result |
|---|---|---|
| [`escape-selection-cancel-fixed.json`](escape-selection-cancel-fixed.json) | Select `English`, enter marked `xian zai`, Escape, then `cmd-z` | Empty `replace_and_mark_text`; `Marked -> Cancelled`; original UTF-8 Selection `12..19` / UTF-16 `10..17` restored; Undo/Redo remain 0; subsequent Undo has no transaction |
| [`escape-insertion-cancel-fixed.json`](escape-insertion-cancel-fixed.json) | Insert marked `xian zai` at byte 0, then Escape | Empty marked update; original text and caret `0..0` restored; no history |
| [`space-commit-regression.json`](space-commit-regression.json) | Per-key `zhongwen`, Space, keyboard Undo/Redo | Explicit `replace_text("中文")`; one transaction; Selection `0..0 <-> 6..6` UTF-8 restores |
| [`enter-commit-regression.json`](enter-commit-regression.json) | Per-key `zhongwen`, Return | Explicit `replace_text("zhongwen")`; raw Pinyin, no newline, one transaction |
| [`candidate-number-regression.json`](candidate-number-regression.json) | Per-key `shi`, candidate number 2 | Explicit `replace_text("时")`; one transaction |
| [`click-editor-regression.json`](click-editor-regression.json) | Marked `xian zai`, click another editor point | `point_index_requested -> replace_text("xianzai") -> selection_updated`; one commit before the independent Selection update |
| [`focus-other-control-regression.json`](focus-other-control-regression.json) | Marked `xian zai`, focus the dedicated GPUI control | `focus_lost` only; composition and mark remain active; no history |

## Policy demonstrated by these traces

```text
active composition + empty replace_and_mark_text
-> Cancelled; restore original fragment and exact Selection; no history

replace_text while composition is active
-> Committed; one CompositionCommit transaction

unmark_text while composition is active
-> AmbiguousTermination (unchanged; not observed in these real traces)
```

No physical-key name, timer, input-source identity, focus transition, or text
content participates in the runtime classification.

## Candidate-panel status

These traces validate callbacks and owned state, not the system-owned candidate
overlay. Ordinary first line, multiline middle, moved window, resized window,
and scrolled visible-bottom positions all remain **Needs user manual
verification**.
