# Step 16C-V2B-1 Handoff

## Identity

- Baseline: `d99534a7bed10252da5dc27f9a0e29e7ab129963`
- Commit: `7848dffbea7337c9827bda0c15573e6c9efe4f16`

- Rust: 1.97.1
- Target: Apple Silicon, macOS minimum 14.0

## Result

`CodeBlockMetrics` is now the renderer-neutral source of truth for 20 px
horizontal outer margins, 16 px horizontal inner padding, 14 px body top
padding, 16 px body bottom padding, 10/12 px badge offsets, and the shared
7 px radius. Light and Macchiato use the same validated geometry.

Rich code chrome is bounded by the semantic parent, not the full editor edge.
Its real layout height includes optional badge chrome, top padding, code lines,
and bottom padding. Exact mounted lines carry the final text inset, text clip,
interaction bounds, and scroll owner used by paint, caret, selection, hit
testing, and IME. No-wrap horizontal range uses the inner width and clamps on
resize; vertical-dominant gestures preserve V1F behavior.

Native Preview aligns code chrome to its paragraph content column and consumes
the same outer margin, body padding, font metrics, line height, and radius.
Header/Copy and bounded giant-code fallback remain intact. Finder Quick Look
HTML/CSS is unchanged.

Semantic parent indentation is represented explicitly for supported nested
geometry. Actual fenced code nested in a List or Blockquote remains on the
existing safe read-only/Split path when Markdown Core cannot provide an exact
editable content span; this step does not change parse semantics.

## Automated verification

- `umark-theme`: 35 passed plus one doc-test.
- `umark-preview`: 40 passed.
- `umark-rich-editor`: 294 passed.
- `umark-ui`: 239 passed, 11 ignored.
- Workspace: 1,285 passed, 23 ignored, 0 failed.
- Strict Clippy for Theme, Preview, and Rich all targets: passed with warnings
  denied.
- FFI: `F1`.
- Quick Look payload: `QLPayloadF1`.
- Quick Look core: `QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4
  bridgeCalls=101`.

Coverage includes exact shared metrics, invalid metrics, top-level and
semantic-parent-bounded geometry, no-language padding, badge bounds, final
line clipping, padding/margin hit testing, caret/selection/IME origins,
horizontal and vertical scroll arbitration, Preview alignment, bounded giant
code, Table/Raw regressions, both themes, and 10 MiB paths.

## Performance and candidate

The interleaved three-round source-map measurement used
`c9ee48684b0594e5b60168b8f7517fefa8f262fd` as A and this exact commit as B.
A averaged 256.639 us; B averaged 264.358 us, or +3.01%. Both moved above the
historical mean in the same local time window, the run envelopes overlap, and
B is below the unchanged 15% threshold. The result is classified as
`Historical environment drift; paired source-equivalent comparison passed.`
The complete method and all six confidence intervals are recorded in
`docs/PERFORMANCE_REGRESSION_V2A.md`; no baseline or threshold was changed.

The original local bundle below is retained for evidence but was superseded by
the pointer-viewport follow-up after user QA observed a visible jump:

```text
target/manual-candidate/editor-interaction-code-style/Umark.app
```

- Source commit: `7848dffbea7337c9827bda0c15573e6c9efe4f16`
- App version/build: `0.1.0 (72)`
- Executable SHA-256:
  `08c50b88f7131af0453fab6925eebeae5bfa8ba8eef2010fd3b85b75f973032e`
- Mach-O UUID: `EE4A3251-7A57-3B41-AE4E-DDAFF84EA1A4` (`arm64`)
- Minimum macOS: 14.0
- Signature: ad-hoc; deep strict verification passed

Do not use Build 72 for sign-off. The successor is documented in
`docs/STEP_16C_V2B_1_SCROLL_FOLLOWUP.md` and uses a new, non-overwriting
candidate path.

All 16 combined checks in `docs/STEP_16_MANUAL_QA.md` remain **Pending user
manual verification** for the successor. Automated evidence does not promote
them.

## Stop boundary

No Hosted RC3, Step 16D, Tag, GitHub Release, performance rebaseline, Finder
Quick Look CSS redesign, or Markdown semantic change is included.
