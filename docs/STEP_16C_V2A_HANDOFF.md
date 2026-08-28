# Step 16C-V2A Handoff — Default Typography and Icon Scale

## Commit

- Baseline: `f3dfdaa2e2b94d9c30892b7354b211c8cc1ab12d`
  (`fix(rich-editor): preserve vertical scrolling over overflow blocks`).
- Resolve the independent V2A commit with:

  ```bash
  git log -1 --format=%H \
    --grep='^style(theme): increase default typography and icon scale$'
  ```

## Result

The shared default typography now uses the exact V2A Chrome, Source, Markdown,
H1–H6, Code, Table, and Quote values recorded in `docs/VISUAL_SCALE.md`.
Umark Light and Catppuccin Macchiato retain identical metrics. Existing
spacing, indentation, and block padding values are unchanged.

Source text is 14/22 and line numbers are 12/22. Painted lines, visible-line
planning, caret/selection, and IME candidate geometry therefore share the same
22-point line. Focused Syntax Reveal keeps the owning Rich block's unfocused
metrics; syntax markers are not shrunk to avoid reflow.

Product icon sizes are centralized in `UmarkIconMetrics`. Current title-bar and
mode controls move from 16 × 16 to 18 × 18. The 42-point title bar, native
traffic lights, button hit targets, shell layout, sidebar widths, and motion
remain unchanged. Sidebar and Outline rows now consume the semantic 14/24
style directly and fit their existing row geometry.

## Automated verification

- `umark-theme`: 34 passed plus one doc-test.
- `umark-source-editor`: 161 passed, 2 ignored.
- `umark-rich-editor`: 286 passed.
- `umark-preview`: 39 passed.
- `umark-ui`: 239 passed, 11 ignored.
- Workspace: 1,275 passed, 23 ignored, 0 failed.
- Modified non-UI packages are warning-clean under strict Clippy.
- FFI: `F1`.
- Quick Look payload: `QLPayloadF1`.
- Quick Look core: `QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4
  bridgeCalls=101`.

Coverage includes exact token values, theme metric equality, heading
monotonicity, Source candidate geometry, Focused Syntax metric stability, all
registered product icon metrics, absence of the old title-bar constant,
title-bar/sidebar fit, narrow layout, mounted budgets, giant blocks, and 10 MiB
paths.

The warning-denied Workspace Clippy command is expected to stop only at the
pre-existing `title_bar.rs` ten-parameter warning. V2A neither hides nor
disables that lint; all new non-UI code is verified warning-clean.

The performance gate was run twice by its own confirmation path and reports
**FAIL** only for `markdown/markdown_source_map_queries`: paired baseline
239,262.948 ns versus repeated candidate 289,797.236 ns, +21.12%, with separated
confidence intervals. V2A does not change `umark-markdown`, its benchmark,
`umark-document`, `umark-render-model`, or `Cargo.lock`; the package is also
independent of `umark-theme` and `umark-ui`. This is therefore recorded as an
existing paired-baseline/performance investigation, not relabeled as a pass and
not hidden by replacing the baseline. The exact gate record is:

```text
target/performance-gate/20260828T135909Z-f3dfdaa2e2b9/summary.md
```

## Local candidate

Use only:

```text
target/manual-candidate/editor-scale-scroll/Umark.app
```

The final report records exact commit, Build, executable SHA-256, and Mach-O
UUID. No distribution App or older manual candidate is overwritten.

## Manual status

All 18 V2A checks remain **Pending user manual verification**. Automated tests
do not promote visual or interaction status.

## Stop boundary

No Hosted RC3, Step 16D, Tag, Release, Quick Look-specific CSS redesign,
dependency update, title-bar redesign, or animation change is included.
