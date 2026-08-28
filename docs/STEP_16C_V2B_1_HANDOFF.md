# Step 16C-V2B-1 Handoff

## Identity

- Baseline: `d99534a7bed10252da5dc27f9a0e29e7ab129963`
- Commit: resolve with:

  ```bash
  git log -1 --format='%H %s' \
    --grep='^style(markdown): align code-block spacing and padding$'
  ```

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

The paired source-map A/B result belongs in
`docs/PERFORMANCE_REGRESSION_V2A.md`. The exact local bundle identity belongs
in this document after it is built at:

```text
target/manual-candidate/editor-interaction-code-style/Umark.app
```

All 16 combined checks in `docs/STEP_16_MANUAL_QA.md` remain Pending user
manual verification.

## Stop boundary

No Hosted RC3, Step 16D, Tag, GitHub Release, performance rebaseline, Finder
Quick Look CSS redesign, or Markdown semantic change is included.
