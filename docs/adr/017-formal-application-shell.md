# ADR 017: Formal Application Shell

## Status

Accepted by Step 7. The implementation and verification record is
`docs/STEP_7_HANDOFF.md`; resolve the independent completion commit with:

```bash
git log -1 --format=%H -- docs/STEP_7_HANDOFF.md
```

Human visual acceptance remains explicitly pending after the Step 7 commit.

## Context

Step 6D completed the formal Source Editor but the application still exposed
a development-page switcher rather than a coherent macOS desktop shell. Umark
needed native window chrome, semantic Light/Macchiato presentation, responsive
sidebars, truthful empty states, menu/action routing, and an inspectable
Source Editor integration surface before Workspace data exists.

Step 7 must not blur that sequence. There is no real folder, file tree,
document tab session, outline, preview, or persisted UI state yet. A visually
complete shell built on fake files or direct UI-layer I/O would establish the
wrong ownership model before Step 8.

## Decision

Build the formal shell in `umark-ui`, with bootstrap/window/menu ownership in
`apps/umark-app` and renderer-neutral colors in `umark-theme`. The shell has
two real surfaces only: Welcome and Source Editor Development. File and
outline panels show honest empty states; Edit/Preview/Split chrome stays
disabled and labeled as future functionality.

The shell owns one development `Entity<DocumentBuffer>` and injects it into
the existing formal Source Editor. Historical IME and low-level input spikes
remain reachable only through debug Developer actions.

## State ownership

`AppShellState` owns transient renderer-neutral shell state:

- `ThemePreference` and the resolved `UmarkTheme`;
- manual left and right `SidebarState`;
- the active `ShellSurface`;
- Settings open/closed state.

`ShellUiPreferences` defines the subset a future app-state layer may persist,
but Step 7 performs no serialization and no file I/O. Automatic narrow-window
collapse remains derived layout output, not persistent user state.

## Window chrome

Use the locked public `gpui-component::TitleBar` window options and content
component. macOS retains ownership of genuine traffic lights and normal window
behavior. Reserve their layout area, use the public drag behavior, and never
draw imitation controls or call private AppKit APIs. If public customization
cannot safely express a detail, native standard behavior wins.

## Panel layout

Use a three-column shell with 236 px left and 220 px right defaults, both
resizable from 180–420 px, and a center-first responsive policy. When width is
insufficient, derive temporary collapse of the right outline first and the
left file panel second. Do not mutate manual visibility during responsive
layout, and never allow negative or overlapping geometry.

## Theme adapter

Keep `umark-theme` renderer-neutral. Observe system appearance in the app/UI
boundary and map System Light to Umark Light and System Dark to Catppuccin
Macchiato. Convert semantic color and typography tokens through
`umark-ui::theme_adapter`; formal shell views do not scatter product hex
values. Apply the same resolved `UmarkTheme` to the existing Source Editor.

## Developer surface

Welcome is the product default. Source Editor Development is an explicit
integration surface over one shell-owned document entity and must survive
surface/theme switches without document reconstruction. Debug builds retain
three Developer entries: Source Editor Demo, the historical IME Spike, and
the historical Low-Level Input Spike. The gpui-component Editor is permitted
only inside the preserved historical IME diagnostic surface, never as the
formal product editor.

## No fake workspace data

The file sidebar reports that no folder is open; the outline reports that no
headings are available; the tab names the current shell surface rather than a
fictional document. No file path, dirty state, heading tree, file operation,
or document session is invented. `umark-ui` does not instantiate a Workspace
and does not directly access files.

## No UI-layer persistence

Appearance and panel changes remain in memory for Step 7. The renderer-neutral
DTO is a future seam only: no `serde` is added, no Application Support path is
written, and no persistence error is hidden. A later app-state owner must
perform persistence outside `umark-ui`.

## Consequences

- The application now has a stable native shell that Step 8 can populate
  without replacing the document, theme, or action foundations.
- System appearance, gpui-component chrome, and the Source Editor share one
  semantic resolved theme while the theme core stays GPUI-free.
- Responsive auto-collapse is reversible because it does not corrupt the
  user's manual panel preference.
- Native menu commands reach the focused formal Source Editor directly.
- Settings are intentionally ephemeral and real workspace actions remain
  unavailable until their owning layers exist.
- Visual quality, traffic-light clearance, window dragging, resizing feel,
  and focus behavior still require user verification on a real macOS window.

## Rejected alternatives

- **Fake files, tabs, headings, or active modes:** dishonest state and a
  future migration hazard.
- **Filesystem or Workspace ownership in `umark-ui`:** reverses the crate and
  lifecycle boundaries.
- **A second document buffer for the demo/editor:** creates competing text
  truth and breaks formal Source Editor ownership.
- **Persisting settings from the view layer:** couples GPUI rendering to
  storage and error policy before the app-state design exists.
- **GPUI types in `umark-theme`:** makes the theme model renderer-specific.
- **gpui-component Editor as the product editor:** bypasses the formal
  document/history/IME path; retained only inside its historic diagnostic.
- **Private AppKit title-bar manipulation or fake traffic lights:** fragile,
  non-native, and outside the accepted platform boundary.
- **Writing auto-collapse back to user preferences:** loses the user's
  explicit sidebar intent after temporary narrow-window layout.

## Follow-up

Step 8 will introduce real Workspace/session ownership and replace the file,
tab, and outline placeholders through that layer. Later work will add UI-state
persistence, real application packaging, Preview/Rich Editor modes, and a
deeper VoiceOver/accessibility pass. None of those follow-ups are part of the
Step 7 commit.
