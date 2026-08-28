# Step 16C-V1F Handoff — Rich Overflow Scroll Arbitration

## Commit

- Baseline: `15c3b0866aef0404c1c0a3a0fa3ca9831e41fb2a`.
- Resolve the independent V1F commit with:

  ```bash
  git log -1 --format=%H \
    --grep='^fix(rich-editor): preserve vertical scrolling over overflow blocks$'
  ```

## Root cause

The former handler treated every nonzero x delta as horizontal before comparing
it with y. When the pointer was inside Code/Table it then returned even if no
overflow existed, the offset was already at a boundary, or the requested offset
equaled the current offset. Trackpad x noise could therefore consume a vertical
gesture and produce a one-event dead zone.

## Result

`classify_scroll_intent` uses a deterministic 1.25 horizontal-axis dominance
ratio and real overflow availability. Shift + wheel remains explicit
horizontal. `plan_scroll_event` applies at most one axis and permits a return
from the horizontal handler only after an offset actually changes. A blocked
mixed gesture falls through to vertical; a blocked pure horizontal gesture is a
no-op.

Code retains widest-line horizontal scrolling. Table uses its native intrinsic
extent. Clamps, resize, theme changes, Focused Syntax, V1C reflow, and V1D
viewport policies remain unchanged. No nested vertical scroll view or animation
was introduced.

## Event evidence

```text
Code vertical:
dx=0.1 dy=-2 shift=false block=FencedCode
horizontal max=2020.0168 current=0 requested=0
axis=Vertical vertical=246→248

Code horizontal:
dx=-20 dy=0 requested=20
axis=Horizontal vertical unchanged

Table:
wide six-column fixture; vertical event=Vertical;
pure x event=Horizontal; horizontal offset changed
```

One hundred actual dispatched Code events remained vertical and continuous.
Diagnostics retain only input and geometry, never document text.

## Automated verification

```text
scroll-focused tests = 10 passed, 0 failed
umark-rich-editor = 286 passed, 0 failed
Rich/Preview/Outline product integration = 1 passed, 0 failed
umark-rich-editor Clippy -D warnings = passed
```

This includes Focused Syntax Reveal, PreserveViewport, EnsureVisible, IME
candidate geometry, structured Code/Table paint, exact 10 MiB, and giant-block
fallback coverage.

## Manual status

Code/Table vertical continuity, real horizontal trackpad/Shift-wheel behavior,
and boundary fallback remain **Pending user manual verification** in the final
V1F–V2A candidate.

## Stop boundary

No Hosted RC3, Tag, Release, Step 16D, Quick Look CSS design, dependency update,
or scroll animation belongs to V1F.
