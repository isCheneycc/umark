# Markdown Block Geometry

## Status

Step 16C-V2B-1 establishes one renderer-neutral fenced-code geometry contract
for Rich Editor and Native Preview. Finder Quick Look keeps its independent
static HTML/CSS contract and is not changed by this step.

## Shared metrics

`umark-theme` owns `CodeBlockMetrics`:

| Metric | Default |
|---|---:|
| Outer margin, each side | 20 px |
| Inner horizontal padding | 16 px |
| Body top padding | 14 px |
| Body bottom padding | 16 px |
| Language badge top | 10 px |
| Language badge right | 12 px |
| Corner radius | 7 px |

Every field must be finite and non-negative. Umark Light and Catppuccin
Macchiato use identical geometry; their semantic colors remain independent.
The legacy `MarkdownTypography::code_padding` remains only for the frozen
Finder Quick Look CSS adapter.

## Rich Editor

For one semantic parent content rectangle, Rich resolves:

```text
code left  = parent left + semantic parent indent + 20
code right = parent right - 20
text left  = code left + 16
text width = code width - 32
```

The mounted line records the same text inset, inner clip, complete code-box
interaction bounds, and semantic scroll owner. Paint, caret, selection, point
mapping, and IME candidate geometry consume those final shaped values. A
padding click maps to the nearest line edge; an outer-margin click is not a
code-content hit.

Vertical layout reserves real space before painting. A language-bearing block
contains badge top spacing, badge height, body top padding, shaped lines, and
bottom padding. A block without a language still receives both body paddings.
The code background and badge never move with horizontal text scrolling.

Horizontal overflow is computed from the widest exact code line minus the
inner text width. The stored request is clamped again after resize, and the
same-frame line origin is corrected before caret, selection, hit testing, and
paint use it. Vertical-dominant gestures retain the V1F document-scroll route.

Semantic list depth contributes the existing theme `list_indent` before code
outer margin. This prevents a supported nested code presentation from
expanding back across its parent. The current Markdown source map does not
prove an editable content span for fenced code nested in a list or blockquote;
those actual Rich inputs therefore keep the existing read-only/Split safety
classification. This step does not alter Markdown parsing semantics to force
them into the editable lane.

## Native Preview

Preview keeps its 48 px Markdown content column. A code item reduces its outer
item padding by 20 px, then the code renderer applies the shared 20 px outer
margin. The resulting code box aligns with paragraph content while its body
uses the same 16/14/16 padding and 7 px radius as Rich.

The Preview header and Copy control remain Preview-owned. Large-code fallback
stays bounded and visible, uses the same inner padding, and never clones the
complete giant literal. Nested Preview blocks continue through the existing
renderer-model recursion and are not affected by Rich editability proof.

## Non-goals

- no Finder Quick Look CSS change;
- no Markdown parser or render-model semantic change;
- no second `DocumentBuffer`;
- no Rich dependency on Source Editor;
- no performance threshold or baseline change.

