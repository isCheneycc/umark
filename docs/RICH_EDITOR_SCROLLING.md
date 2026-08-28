# Rich Editor Scrolling

## One vertical owner

The complete Rich Editor owns vertical document scrolling. Fenced Code and
Table may own a per-block horizontal offset, but they never create a nested
vertical scroll view. A pointer remaining over either block must therefore be
able to move the document continuously.

## Axis arbitration

`classify_scroll_intent` is pure and uses one centralized dominance ratio:

```text
RICH_SCROLL_AXIS_DOMINANCE_RATIO = 1.25
```

Shift + wheel explicitly proposes horizontal movement using the wheel's
vertical delta. Without Shift, horizontal wins only when the hovered Code/Table
has real horizontal overflow and:

```text
abs(delta_x) >= abs(delta_y) * 1.25
```

Equal axes are deterministically vertical. A small trackpad x component cannot
claim a y-dominant gesture. Outside Code/Table, a pure x event is a no-op and a
mixed event remains vertical.

## Consumption rule

`plan_scroll_event` validates finite geometry and produces exactly one axis.
A horizontal proposal is consumed only when its clamped requested offset differs
from the current offset. No overflow, an already-reached boundary, or an
unchanged offset cannot swallow the event. If the original event also has a y
component, routing falls through to the normal document vertical plan. A pure
horizontal event at a horizontal boundary is a no-op and does not fabricate
vertical motion.

Table maximum uses the same intrinsic extent minus full viewport width as its
paint geometry. Fenced Code maximum uses its widest shaped line minus both text
insets. Resize/presentation paint continues to clamp retained offsets.

## Observability

Each editor retains only its latest `RichScrollDiagnostic`:

```text
delta x/y, Shift, target kind,
horizontal maximum/current/requested,
chosen axis, vertical before/after
```

The diagnostic contains no Markdown, clipboard, or IME text. Invalid/non-finite
geometry records an explicit Rich Editor error rather than entering scroll
state.

## Automated evidence

The GPUI integration fixture recorded a real dispatched Code event:

```text
dx=0.1 dy=-2 shift=false block=FencedCode
horizontal maximum=2020.0168 current=0 requested=0
chosen axis=Vertical
vertical before=246 after=248
```

One hundred consecutive events over that Code block each advanced vertical
scroll by 2 px with zero horizontal drift. A subsequent event at the same
position recorded `dx=-20, dy=0`, chose Horizontal, changed the block offset
from 0 to 20, and left vertical position unchanged. A six-column native Table
fixture independently proves vertical noise rejection and real horizontal
consumption.

Pure tests cover overflow/no-overflow, both boundaries, Shift, dominance,
equal-axis policy, non-Code targets, one-axis-only application, dead-zone
absence, and accumulated drift. The complete Rich Editor suite retains Focused
Syntax, viewport, IME, 10 MiB, giant-block, and structured presentation
regressions.
