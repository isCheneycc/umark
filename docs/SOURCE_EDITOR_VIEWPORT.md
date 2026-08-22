# Umark Source Editor Viewport

## Status

Formalized by Step 6D. Completion record:
`docs/STEP_6D_HANDOFF.md`.

## Source Mode v0.1 geometry

No-wrap physical lines; vertical and horizontal scrolling. Rationale: the
Split Source Editor exists for precise Markdown editing; readable reflow
belongs to the WYSIWYG Edit mode. A future `WrapMode` may exist in APIs, but
wrapped visual-line source mapping is explicitly **not** implemented.

```text
SourceEditorViewport { height, width, line_height,
                       vertical: VerticalScrollState,
                       horizontal: HorizontalScrollState,
                       layout_revision: LayoutRevision?,
                       cache: ViewportCache,
                       overscan_lines, visible }
```

- **Planning** — `plan_visible_lines` (Step 6B) stays the single windowing
  function: visible lines plus `DEFAULT_OVERSCAN_LINES` (6) on each edge.
- **`LayoutRevision`** — `{ revision, font_size_points, theme_id_hash,
  viewport_height_px }`; converts to per-line `LayoutKey`s.
- **`LayoutInvalidation`** — `Revision(rev)` evicts other-revision cache
  entries; `Theme`/`Font` clear the whole cache; `Resize` drops the identity
  and reclamps.
- **`ViewportCache`** — capacity-bounded (default 256) shaped-line store with
  hit/miss counters; over-capacity inserts evict stale-revision entries first.
- **Scroll states** clamp to content (`clamp_vertical`, `clamp_horizontal`);
  horizontal scrolling shifts painting only — UTF-8 offsets are untouched.

## Long lines

Shaping caps at [`MAX_SHAPE_BYTES_PER_LINE`] = 20 000 bytes per physical
line, cut back to a character boundary (`LineText.degraded`). The degraded
count is tracked in `SourceEditorState::degraded_lines`. This is a documented
degradation that bounds shape cost and memory; it can never hang or OOM on a
giant single line.

## Gutter

Line numbers render right-aligned inside a gutter column sized from the total
line-count digit count; gutter background, hairline divider, active-line
number color all come from `umark-theme` editor tokens. The gutter never
steals text selection: clicking it selects the clicked line's content span
(tested).

## Page scrolling & reveal

`pageup` / `pagedown` scroll whole pages (clamped). `reveal_offset` /
`reveal_selection` scroll a target line into view; clicking a search result
selects the match and reveals it.
