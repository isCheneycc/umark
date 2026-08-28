# Step 16C-V1C Handoff — Source Bounds and Focused Reflow

## Commits

- Baseline: `a20febf4fd9500dfae24a7b9f49f2ac2bc3574b7`
  (`feat(rich-editor): reveal Markdown source for focused block`).
- Source geometry: `11dbe028909b29c8cfb54bb1dcad4011b81ba16b`
  (`fix(source-editor): constrain source viewport geometry`).
- Resolve the focused reflow commit after completion with:

  ```bash
  git log -1 --format=%H \
    --grep='^fix(rich-editor): reflow focused source blocks$'
  ```

The changes are two independent commits. Neither release history nor the
existing V1A/V1B manual candidate is rewritten.

## Source viewport result

The pre-fix Source line base was the complete editor's left edge. Gutter paint
covered that same region, horizontal clamping used the complete element width,
and the custom element had no explicit content masks.

`SourceViewportGeometry` is now the one horizontal coordinate source for text,
selection, find matches, current line, composition underline, caret, candidate
bounds, hit testing, and horizontal scrolling:

```text
gutter       = element.left .. gutter.right
divider      = gutter.right .. gutter.right + 1 px
text clip    = divider.right .. element.right
line base x  = text.left - horizontal_scroll
text start x = text.left + 12 px - horizontal_scroll
available    = text.width - 24 px
max scroll   = widest shaped line - available
```

Text primitives and gutter primitives use separate GPUI `ContentMask`s. A
no-wrap line can be viewed by horizontal trackpad/Shift-wheel input but cannot
paint into the gutter, Split divider, Preview pane, or shell. Resize and Split
ratio changes reclamp against the new text width before paint. Debug traces
contain geometry and widths only, never source text.

Source Editor verification: 160 passed, 2 ignored. This includes the new pure
partition/narrow-window tests and mask/coordinate assertions plus the existing
20,000-byte degraded-line and exact 10 MiB bounded viewport coverage.

## Focused source reflow result

The pre-fix focus and restore paths called `reset_blocks`, replacing every
measured height with 28 px. Prepaint then shaped against that old prefix,
published new heights, and merely requested another frame. The first focused
frame could therefore satisfy:

```text
focused.bottom > following.top
```

V1C invalidates only the switched block measurement and frame-local layout.
Unrelated measured heights and the scroll anchor remain intact. An accepted
parse preserves the height index when its top-level block-kind sequence is
unchanged; only block-count or top-level structural changes perform a complete
reset.

Prepaint now performs at most two shape passes. Pass 1 publishes measured
heights. When the prefix changed, pass 2 replans and reshapes in the same
frame. Final origins are aligned to the measured prefix and validated for
non-overlap before any Rich or structured primitive is built. Invalid height
or overlap diagnostics fail closed.

The automated first-frame multiline-list evidence was:

```text
Rich height before focus        = 96 px
local invalidation estimate     = 28 px
focused source shaped height    = 80 px
BlockViewport recorded height   = 80 px
following block top before pass = 28 px
following block top after pass  = 80 px
second pass measurement changed = false
overlap-free                    = true
```

The focused block paints exact top-level Markdown only. Its former Rich text
and structured primitives are not generated; other blocks remain Rich. A
multiline top-level List is supported as one block—ListItem granularity is
deliberately unchanged.

Preview and Outline still update only through the existing committed parse
debounce. IME marked input remains transient, commit is one transaction,
cancel creates no history, and candidate bounds use the final focused-source
caret geometry. Table, raw, special diagram fence, stale parse, and giant
block fallbacks remain fail closed.

Automated verification for this step completed with:

```text
umark-rich-editor = 260 passed
umark-ui          = 235 passed, 11 ignored
umark-app check   = passed
source/rich clippy with -D warnings = passed
cargo fmt --check = passed
git diff --check  = passed
```

## Local candidate

Use only:

```text
target/manual-candidate/editor-reflow-fix/Umark.app
```

After the final commit, the completion report records the exact commit, build,
executable SHA-256, and Mach-O UUID. Do not use
`target/distribution/Umark.app` or overwrite
`target/manual-candidate/editor-mode-fix/Umark.app`.

## Focused manual scope

All 15 checks are **Pending** until the user validates the exact candidate:

1. Split line numbers and source do not overlap.
2. Split long lines do not cross the divider.
3. Split long lines scroll horizontally.
4. Split source remains editable.
5. Source changes update Preview.
6. Edit initially shows Rich content.
7. Multiline List focus moves the following Heading without overlap.
8. Heading focus shows exact Markdown.
9. Switching blocks restores the previous Rich block without layout overlap.
10. Escape restores Rich presentation.
11. Adding a newline moves following blocks down in the same visible frame.
12. Removing a newline moves following blocks up in the same visible frame.
13. Fifty block switches do not accumulate overlap or crash.
14. Scroll and resize retain non-overlapping geometry.
15. Light and Catppuccin Macchiato both behave correctly.

## Stop boundary

No Hosted RC3, Step 16D, Tag, GitHub Release, notarization, DMG publication, or
public release action is part of this handoff.

## V1D successor

Manual review of the V1C candidate exposed an independent viewport behavior:
focused activation emitted the generic selection-reveal event, and the Shell
interpreted it as AlignTop. Step 16C-V1D replaces that semantic merge with
source-anchor preservation for pointer activation, minimal EnsureVisible for
caret movement/input, and explicit AlignTop for Outline navigation. V1C's
two-pass reflow and both existing candidate bundles remain unchanged.
