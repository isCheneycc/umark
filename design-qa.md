# UI/UX Design QA

## Scope

Validated the new native Umark window wireframe and custom sidebar icon sketch
against the rebuilt macOS application. The wireframe is treated as the product
layout and interaction contract; the implementation keeps Umark's existing
native theme, typography, and document surfaces.

## Evidence

- Window wireframe: `target/ui-qa/new-wireframe-reference.png`
- Sidebar icon sketch: `target/ui-qa/sidebar-icon-reference.png`
- Sidebar toolbar icon reference:
  `target/ui-qa/sidebar-icon-toolbar-reference.png`
- Latest annotated alignment reference:
  `target/ui-qa/titlebar-reference-normalized.png`
- Latest right-tools reference:
  `target/ui-qa/right-tools-reference-normalized.png`
- Final implementation:
  `target/ui-qa/sidebar-icon-redesign-full-toolbar-active.jpeg`
- Window comparison: `target/ui-qa/new-wireframe-vs-implementation-refined.png`
- Focused icon comparison: `target/ui-qa/sidebar-icon-vs-implementation-refined.png`
- Full alignment comparison:
  `target/ui-qa/titlebar-reference-vs-aligned-active.png`
- Focused title-bar comparison:
  `target/ui-qa/titlebar-focused-reference-vs-aligned-active.png`
- Full right-tools comparison:
  `target/ui-qa/right-tools-reference-vs-implementation.png`
- Focused right-tools comparison:
  `target/ui-qa/right-tools-focused-reference-vs-implementation.png`
- Focused sidebar reference comparison:
  `target/ui-qa/sidebar-icon-reference-vs-redesign.png`
- Focused final tools cluster:
  `target/ui-qa/sidebar-icon-redesign-tools-focus.png`
- Latest outline-layout reference:
  `target/ui-qa/outline-layout-reference.png`
- Default-collapsed implementation:
  `target/ui-qa/outline-default-collapsed.png`
- Expanded implementation:
  `target/ui-qa/outline-expanded.png`
- Side-by-side layout comparison:
  `target/ui-qa/outline-reference-vs-default-collapsed.png`
- Divider-timing final collapsed state:
  `target/ui-qa/outline-divider-final-collapsed.jpeg`
- Divider-timing final expanded state:
  `target/ui-qa/outline-divider-final-expanded.jpeg`
- Final source/implementation full comparison:
  `target/ui-qa/outline-reference-vs-divider-final.png`
- Final focused top-right comparison:
  `target/ui-qa/outline-reference-vs-divider-final-focus.png`
- User-marked title-bar divider reference:
  `/var/folders/w5/z61k9dxj333dgyyqs38hlsdm0000gn/T/codex-clipboard-1c99443f-b7e2-4e83-b0e7-dc52b5a8d198.png`
- Final title bar without divider:
  `target/ui-qa/titlebar-no-divider-final.jpeg`
- Title-bar divider before/after comparison:
  `target/ui-qa/titlebar-divider-before-vs-after.png`
- Focused title-bar divider comparison:
  `target/ui-qa/titlebar-divider-before-vs-after-focus.png`
- Column-color reference:
  `/var/folders/w5/z61k9dxj333dgyyqs38hlsdm0000gn/T/codex-clipboard-0ccd754a-c3e1-45b6-872e-a658380fe76d.png`
- Final collapsed column-color state:
  `target/ui-qa/titlebar-column-colors-collapsed-final.png`
- Final expanded column-color state:
  `target/ui-qa/titlebar-column-colors-expanded-final.png`
- Column-color conceptual comparison:
  `target/ui-qa/titlebar-color-reference-vs-implementation.png`
- Column-color focused comparison:
  `target/ui-qa/titlebar-color-reference-vs-implementation-focus.png`
- User-marked preview-strip and divider reference:
  `/var/folders/w5/z61k9dxj333dgyyqs38hlsdm0000gn/T/codex-clipboard-6d20cc54-9f63-4426-877f-63e9d47b9a3e.png`
- Final implementation with Outline collapsed:
  `target/ui-qa/preview-strip-removed-sidebar-dividers-collapsed-final.png`
- Final implementation with Outline expanded:
  `target/ui-qa/preview-strip-removed-sidebar-dividers-expanded-final.png`
- Preview-strip/divider full comparison:
  `target/ui-qa/preview-strip-divider-source-vs-final.png`
- Preview-strip/divider focused comparison:
  `target/ui-qa/preview-strip-divider-source-vs-final-focus.png`
- Latest title-bar interaction target:
  `/var/folders/w5/z61k9dxj333dgyyqs38hlsdm0000gn/T/codex-clipboard-f7a09c34-f44d-4d7d-b2a4-f53ef5c45cc4.png`
- Latest signed implementation screenshot: unavailable. The user explicitly
  excluded KCU, and the permitted macOS command-line screen capture returned a
  black frame for the rebuilt application window.

The implementation viewport is 1120 × 760. The main wireframe was normalized
from 2130 × 1466 to the same 1120 × 760 comparison canvas using contain-fit on
a white background. The annotated screenshots were normalized from
2240 × 1520 at 2× density to 1120 × 760 at 1× before comparison with the
1120 × 760 implementation captures. The stacked full comparisons are
2240 × 3040 with 2× backing; each focused title-bar comparison is an exact
1120 × 128 pixel crop containing the reference and implementation in the same
image.

The final divider pass compares the 1606 × 1204 wireframe with a 1120 × 760
signed-app capture. Each image was contain-fitted without cropping into a
1120 × 760 slot; the resulting full comparison is 2260 × 798. The top-right
focused comparison is 1300 × 428 and keeps each crop's aspect ratio because the
wireframe is an illustrative layout target rather than a pixel-density-matched
application screenshot.

The latest preview-strip/divider pass uses the user's 2240 × 1520 at 2× marked
reference and an exact 2240 × 1520 at 2× signed-app window capture. No density
or crop normalization was required. The full comparison is 4500 × 1520 with a
20 px separator; the focused comparison is an exact 320 px top crop from both
images and is 4500 × 320.

## State under test

- Appearance: light and dark; latest optical-size capture is dark
- Surface: title bar; the latest capture uses Source Editor Core Demo only to
  expose the full control cluster, and document content is outside this pass
- Left workspace sidebar: expanded
- Right outline sidebar: collapsed by default; expanded only for the explicit
  interaction-state capture
- Document tab/current-file strip: absent

## Results

- P0: none
- P1: none
- P2: none

The title bar matches the requested control order: native traffic lights,
custom left-sidebar toggle, Edit/Preview/Split segmented control, and custom
right-sidebar toggle. The former current-file/tab strip is removed, so the
document surface begins directly below the title bar. Settings is no longer a
title-bar control and remains available through the Umark menu.

All four title-bar control regions now share one visual horizontal centerline.
The native macOS traffic lights move down by the exact 4 px delta between the
locked component's 34 px title bar and Umark's 42 px title bar. The left and
right sidebar toggles use the same 24 px control height as the center segmented
switcher, removing the earlier 32 px versus 24 px frame mismatch.

The Edit/Preview/Split group is intentionally right-aligned as the first member
of a compact tools cluster. It precedes the Outline toggle by 8 px, and the
Outline toggle ends 12 px before the right window edge. All five Umark controls
retain a 24 × 24 px hit region with an explicitly shared 16 × 16 px glyph
canvas.

Both custom icons are embedded SVG assets using semantic `currentColor`, with a
rounded wide panel outline, divider, and three short lines. The right icon is a
true mirror of the left icon. Their 2 px strokes now match the visual weight of
the component icons. Their visible body occupies 20 × 18 units of the 24 × 24
SVG coordinate system, producing the same 12 px visible height as the File and
Split glyph bodies when rendered at 16 × 16 px. No runtime network resource is
involved.

## Iteration history

1. The first custom icon pass was functional but visually too square compared
   with the supplied sketch (P2).
2. The asset geometry was widened and shortened, the divider and line lengths
   were rebalanced, and the mirrored right variant was updated.
3. The refined focused comparison resolved the silhouette mismatch.
4. Manual QA exposed a Preview wheel-scroll panic caused by re-entering GPUI's
   mutably borrowed list state. Scroll-derived viewport and persistence reads
   now occur at the following render boundary; real Preview up/down scrolling
   and the dedicated `ScrollWheelEvent` regression test both pass.
5. The annotated screenshot clarified that "centered" meant a shared vertical
   centerline across the native traffic lights and all Umark title-bar controls,
   not only horizontal placement within the window (P2). Umark now derives the
   native control offset from the title-bar height delta and standardizes every
   application control to 24 px. The focused active-window comparison resolves
   the visible baseline mismatch.
6. The next review moved Edit/Preview/Split from the window center into the
   right tools cluster and identified the Outline toggle as too close to the
   window edge (P2). The mode group now precedes the Outline toggle with an 8 px
   gap, while a 12 px trailing inset gives the cluster deliberate breathing
   room. The focused active-window comparison resolves both issues.
7. The 14 px glyphs were judged too small, and the custom collapse icons did
   not match the other three icons' apparent size and weight (P2). A single
   title-bar icon-size source now forces all five glyphs to 16 × 16 px, while
   the custom SVG strokes use the same 2 px weight. The signed application
   capture and real interaction pass confirm the aligned result.
8. The shared 16 px canvas exposed a remaining optical-size mismatch: the
   collapse glyphs used only 13.5/24 of their canvas height and therefore still
   looked shorter than File and Split (P2). The reference-toolbar proportion
   was applied by increasing the custom body from 20.5 × 13.5 to 20 × 18 SVG
   units, tightening the corner radius, and redistributing the three internal
   lines vertically. The mirrored right variant uses the same geometry. The
   focused final tools-cluster capture shows equal visible height with File and
   Split, resolving the mismatch.
9. The new wireframe made the Outline a disclosed-on-demand inspector rather
   than a permanently visible third column. The renderer now keeps the sidebar
   entity mounted only while its reveal value is non-zero, clips it inside an
   explicit zero-minimum flex container, and gives that container an animated
   flex basis. This removes the original instant mount/unmount and the first
   attempted animation's content-driven minimum-width failure. The resulting
   260 ms ease-out transition enters from and exits toward the right edge,
   reverses from its current sampled width, and resolves immediately under
Reduce Motion. The side-by-side comparison confirms that the default layout
matches the reference's two-column state while preserving the existing
document and workspace surfaces.
10. The expanded Outline still carried its own 36 px `Outline` title strip,
    creating a second horizontal rule that was absent from the latest
    wireframe's continuous inspector region (P2). The strip and duplicate title
    were removed, so outline rows now start directly below the shared title bar.
    The sidebar divider also previously relied only on clipping, which allowed
    its one-pixel edge and resize hit region to outlive the intended reveal
    phase (P2). Divider opacity is now direction-aware: it fades in only over
    the final 12% of opening, becomes non-interactive until fully visible, and
    disappears immediately when closing starts. The final full and focused
    comparisons show the corrected continuous right edge with no extra header
    separator.
11. The user's marked screenshot clarified that the remaining unwanted line
    was the shared title bar's full-width bottom edge, not only the Outline's
    removed internal header (P2). The locked public `TitleBar` component draws
    that edge before applying consumer style refinements, so merely deleting
    Umark's own bottom-border declaration would still leave the component
    default visible. Umark now explicitly refines the title bar to zero border
    width. The focused 1120 px before/after comparison shows no horizontal rule
    between the title bar and application body while preserving the existing
    title-bar height, icon alignment, colors, typography, and content.
12. The next reference clarified that title-bar color continuity is column
    based rather than a single global title-bar color (P2). The title bar now
    uses the document background as its base, paints animated sidebar-color
    bands at the exact left and right column widths, and keeps the interactive
    controls above those bands. The first implementation inherited the locked
    component's 80 px traffic-light content inset, which shifted the left band
    to the right (P2); compensating with the component's public safe-area value
    aligned the band with the real sidebar edge. Collapsed and expanded
    captures confirm that each visible column is one continuous color.
13. The user then removed the persistent native-preview status strip and
    required both sidebar boundaries to reach the top of the window (P2). The
    normal preview now starts at the first content row with no reserved status
    height. A parse failure with a last-known-good preview remains observable
    through a floating diagnostic and Retry action instead of a permanent
    toolbar. Matching one-pixel dividers were added inside the title bar at the
    exact animated sidebar boundaries and share the body's direction-aware
    opacity, so the lines reach the top when visible and leave no remnant while
    closing. The same-size full and focused before/after comparisons resolve
    both mismatches.
14. The latest interaction review identified two title-bar control issues:
    control double-clicks bubbled into the public TitleBar's parent zoom
    handler, and the five icons retained persistent selected styling (P1).
    Umark now isolates the left-sidebar button, mode-button group, and
    right-sidebar button from parent mouse-down and double-click propagation;
    only the surrounding empty title-bar surface reaches the native zoom
    handler. The sidebar toggles and Edit/Preview/Split group now use ordinary
    ghost buttons with no checked or selected styling. Targeted source and
    behavior-contract tests pass, and the signed release app builds. Visual
    comparison remains blocked because KCU is prohibited for this pass and the
    available command-line capture produced only a black frame.

## Interaction checks

- Left sidebar collapse/restore: passed
- Outline sidebar collapse/restore: passed
- Edit mode rich editor mount: passed
- Split mode source + preview mount: passed
- Preview mode restore: passed
- Duplicate current-file strip absent: passed
- Custom icon assets visible in the signed app: passed
- Edit/Preview/Split positioned in the right tools cluster: passed
- Outline toggle 12 px from the right edge: passed
- All five title-bar glyphs use a 16 × 16 px canvas: passed
- Collapse glyph optical height matches File and Split: passed
- Native traffic lights and all Umark controls on one visual centerline: passed
- Preview wheel/trackpad scrolling without panic: passed
- Outline defaults to collapsed for new shell state: passed
- Right toolbar control expands and collapses Outline: passed
- Outline width transition completes in both directions: passed
- Rapid reverse toggle returns to the expected final state: passed
- Outline animation respects Reduce Motion through the locked transition primitive: passed
- Outline duplicate title/header separator absent: passed
- Sidebar divider enters only near completed reveal: passed
- Sidebar divider disappears at close initiation: passed
- Resize hit region disabled during reveal/close transition: passed
- Preview wheel scrolling after the divider change: passed
- Signed app remained running and produced no new crash report: passed
- Shared title-bar bottom divider absent: passed
- Locked component default border explicitly overridden: passed
- Title-bar colors remain continuous with each visible column: passed
- Persistent native-preview status strip absent: passed
- Preview content begins directly below the title bar: passed
- Left sidebar divider reaches the window top: passed
- Expanded Outline divider reaches the window top: passed
- Title-bar divider timing follows the body divider reveal/close state: passed
- Title-bar control guards stop mouse-down and double-click propagation: passed
- All five title-bar controls have no persistent checked/selected styling: passed
- Signed release build after the interaction change: passed
- Rendered implementation capture for the latest interaction state: blocked

## Final result

final result: blocked
