# Umark Default Visual Scale

## Status

Step 16C-V2A establishes the default desktop reading scale. Renderer-neutral
typography remains owned by `umark-theme`; GPUI adapters consume those metrics
without private per-view font defaults. Rich Edit resolves those metrics
directly as macOS logical pixels, so the 16-point Markdown body cannot be
silently rescaled by an unrelated window `rem` value. Light and Catppuccin
Macchiato use the same geometry and differ only in color.

## Typography

All sizes and line heights are macOS logical points.

| Role | Previous | V2A | Weight |
|---|---:|---:|---|
| Title bar | 13/18 | 14/20 | Semibold |
| Sidebar | 13/22 | 14/24 | Regular |
| Status bar | 11/16 | 12/18 | Regular |
| Control | 13/18 | 14/20 | Medium |
| Caption | 11/15 | 12/18 | Regular |
| Source text | 13/20 | 14/22 | Regular monospace |
| Source line number | 11/20 | 12/22 | Regular monospace |
| Markdown paragraph | 15/24 | 16/26 | Regular |
| H1 | 28/36 | 30/38 | Semibold |
| H2 | 24/32 | 26/34 | Semibold |
| H3 | 20/28 | 22/30 | Semibold |
| H4 | 17/26 | 19/28 | Semibold |
| H5 | 15/24 | 17/26 | Semibold |
| H6 | 13/22 | 16/24 | Semibold |
| Inline/Fenced Code | 13/20 | 14/22 | Regular monospace |
| Table | 13/20 | 14/22 | Regular |
| Quote | 14/22 | 16/26 | Regular |

Tab width remains four. Paragraph/heading spacing, indentation, quote/code
padding, and table cell padding are unchanged because the new metrics fit the
existing measured layouts without clipping.

Focused Syntax Reveal uses the owning Rich block's normal metrics. Revealing a
marker can cause honest wrapping, but it never substitutes Source or Paragraph
typography for a Heading, Quote, Code block, or other Rich block.

## Product icons

`UmarkIconMetrics` is the single product icon scale:

| Semantic role | V2A canvas |
|---|---:|
| Title bar | 16 × 16 |
| Primary toolbar | 18 × 18 |
| Sidebar | 18 × 18 |
| Inline status | 16 × 16 |

The five current title-bar product controls all use the 16-point title-bar
metric inside unchanged 24-point button bounds. Native macOS traffic lights,
system-owned native icon geometry, the App icon, Finder Quick Look icon, and
decorative dividers are outside this scale.

## Layout contract

The title bar remains 42 points high. Its controls stay vertically centered,
the native traffic-light position remains unchanged, and existing hit targets
do not shrink. File and Outline rows explicitly consume the semantic 14/24
sidebar typography; their 30-point minimum row height and the 36-point header
remain sufficient. Responsive layout still collapses Outline before Files and
does not overlap the center lane.

Source visible-line planning, caret/selection geometry, and IME candidate
geometry all consume the same 22-point Source line height. Rich and Preview
continue to measure variable-height blocks from the shared Markdown metrics.

Quick Look may observe the shared typography values through its existing
adapter. V2A does not change Quick Look page width, CSS layout, block chrome,
or error-page design.

## Manual boundary

Automated geometry and regression tests cannot approve visual balance. The 18
V2A checks in `docs/STEP_16_MANUAL_QA.md` remain pending for the exact
`editor-scale-scroll` local candidate.
