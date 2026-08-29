# Umark Application Shell

Step 7 established Umark's formal GPUI desktop shell. Steps 8 through 10 added
real Workspace sessions, native Preview and Outline, safe editable-file
lifecycle, Split, and controlled file operations. Step 11D completes the
formal document chrome by making the source-driven Rich Editor the product
Edit surface while retaining Preview and Source/Preview Split.

## Structure

Ownership remains split across stable boundaries:

```text
apps/umark-app
  application bootstrap, native menus, window lifecycle,
  persistence scheduling and atomic state storage,
  application-scoped manual update coordination

umark-macos
  macOS Application Support/Caches path resolution,
  public NSURLSession and NSWorkspace update boundaries

umark-ui
  AppShellState, responsive chrome, WorkspaceUiModel,
  tabs and persistent GPUI document sessions, Rich/Preview/Outline integration,
  settings, theme adapter, and update-dialog presentation

umark-workspace
  renderer/executor-neutral root, tree, scan, tab, restore,
  and DocumentAnalysisSession models

umark-preview
  native GPUI rendering over Arc<RenderDocument>,
  no parsing, filesystem, network, or system side effects

umark-theme
  renderer-neutral semantic colors and typography

umark-source-editor
  formal document-backed exact Source editor and development input surfaces

umark-rich-editor
  source-driven product Edit presentation and exact transaction planning
```

`umark-workspace` does not depend on GPUI, AppKit, or `umark-ui`, and it never
creates a document entity. `umark-ui` does not parse raw file bytes, write
Workspace documents, or choose an Application Support path. The Shell invokes
the established Workspace/document/parse jobs on GPUI's background executor
and creates or updates entities only on the main context after generation
acceptance.

The truthful final modes are Edit (Rich), Preview (Native Preview), and Split
(Source + Preview). Source-only remains explicitly development-only.

## State ownership

`AppShellState` owns renderer-neutral theme resolution, manual left/right
sidebar state, development-surface routing, and Settings-open state.
`SidebarState` keeps the user's visible choice, current expanded width, and
the previous valid width restored after a collapse.

Step 8B makes `ShellUiPreferences` an actual serialized sub-DTO. It contains
only theme preference plus manual sidebar visibility and width. Focus,
Settings-open state, developer pages, responsive auto-collapse, scroll,
selection, and the demo document remain transient.

`UmarkRoot` owns renderer-side integration state:

- one editable development `Entity<DocumentBuffer>` created at startup;
- one `WorkspaceUiModel` over the current accepted tree;
- the pure `TabModel` from Workspace Core;
- `UiDocumentSession` values for real tabs;
- one Ready `Entity<DocumentBuffer>`, one persistent Rich Editor, and one
  persistent Source Editor over that same entity for each document;
- one renderer-neutral analysis session and one persistent Native Preview for
  each Ready document session;
- a tab-local Edit/Preview/Split mode, accepted Preview generation, independent
  Source/Rich selection and scroll, Preview semantic scroll, and current
  heading presentation state;
- scan and load coordinators that reject stale, foreign, duplicate, or closed
  completions; and
- checked parse intent plus analysis acceptance so old timers, parses, or
  Preview events cannot replace current UI state.

The app boundary listens only for structural and bounded presentation
persistence events. It snapshots theme/sidebar/root/expansion/tab/active-path,
mode, Split geometry/focus, independent Source/Rich selections and scroll,
Preview semantic scroll, and Outline Source position. It does not serialize
document text, Undo, Recovery contents, clipboard, parse/render trees, Rich
projection, image data, or search results.

## Window and panel geometry

The initial window remains 1120 × 760 logical pixels with a declared 840 ×
560 minimum. Layout constants remain:

| Region | Size or range |
|---|---:|
| Window title chrome | 42 px |
| Tab bar | 36 px |
| Left file sidebar | 236 px default |
| Right outline sidebar | 220 px default |
| Either sidebar | 180–420 px |
| Central document area | 480 px preferred minimum |
| Native traffic-light reserve | 80 px |

Step 16C-V2A keeps this geometry while raising the shared Chrome primary scale
to 14 points and the five current title-bar glyphs from 16 to 18 points. The
42-point title bar still provides at least eight points of vertical breathing
room per side, native traffic lights do not move, and button hit targets do not
shrink. File and Outline rows consume the semantic 14/24 sidebar style and fit
their existing 30-point rows. Icon canvases are centralized in
`UmarkIconMetrics`; views do not carry a second title-bar size.

A divider drag is clamped to 180–420 px and updates the width restored after a
manual collapse. Narrow layout is derived without overwriting the user's
manual choice: preserve center space, temporarily collapse the right outline
first, then the left file tree, clamp all widths to non-negative values, and
restore auto-collapsed panels when space returns.

Step 8B replaced the left placeholder with a virtualized real file tree. Step
9C replaces the right placeholder with a virtualized H1–H6 Outline from the
active session's accepted parse; no heading data is fabricated or reparsed.
The central area selects Welcome, Workspace empty, document loading, Rich
Edit, native Preview, Source/Preview Split, parse/load error, or an explicit
development surface.

## Native window chrome

The window continues to use the locked `gpui-component::TitleBar` public
window options. macOS owns real traffic lights and close/minimize/zoom/
full-screen behavior; the public title-bar component starts window movement in
its unoccupied drag region. Umark draws no fake controls and uses no private
AppKit APIs. The content retains an 80 px traffic-light safe area.

If a locked public API cannot implement a future chrome refinement reliably,
the policy is to retain standard native behavior rather than add a private
bridge. Native appearance and drag behavior still require user visual/system
verification.

## Theme resolution and adaptation

`ThemePreference` remains System, Umark Light, or Catppuccin Macchiato.
System maps macOS light to Umark Light and macOS dark to Macchiato at the
app/UI boundary; `umark-theme` never queries the OS.

`theme_adapter.rs` remains the formal semantic-token adapter into GPUI and
gpui-component. Title bar, sidebars, tabs, file rows, empty/loading/error
states, Settings, and document chrome use semantic colors rather than product
hex literals. A theme change updates component theme, the editable demo, and
every Ready Rich, Source, and Preview renderer in place. It does not recreate
any `DocumentBuffer`.

Theme preference and manual sidebar geometry persist through the versioned
application state. The state is restored before the asynchronous Workspace
scan finishes so launch does not visibly switch theme after content arrives.
Theme changes update every existing Rich Editor, Source Editor, and Native
Preview in place; they do not reconstruct a document or renderer entity.

## Workspace and document surfaces

Welcome now offers only implemented operations: Open Folder, Open File, Open
Source Editor Demo, and Settings. Open File/Open Folder use locked public GPUI
system panels. Public `ExternalPaths` accepts Finder drops. The Shell presents
itself before restore/scanning/loading completes.

An open Workspace replaces the sidebar placeholder with its real accepted
tree and exposes explicit Refresh because Step 8B has no watcher. Replacing a
Workspace root clears the old tree but preserves already open tabs as loose
files. Loose files can also be opened without a Workspace and are never
fabricated as tree nodes.

Real document tabs load through `load_utf8_file_blocking` on a background
worker. Strict UTF-8, BOM/line-ending metadata, `FileRevision`, and the 64 MiB
limit come from `umark-document`. Only an accepted current load creates the
single document entity and its persistent Rich/Source/Preview renderers.
Invalid UTF-8, permission,
missing-file, and oversize failures become concise error states rather than
Rust debug dumps.

Real documents are editable only after the accepted persistence, Recovery,
watch coverage, and native safe-termination gates. One editing mode is applied
to both Rich and Source. Permission/inaccessible paths, unsafe persistence,
termination review, and conflicts fail closed while Preview, Copy, Find,
selection, and scrolling remain available. Dirty and Deleted-on-Disk chrome
reflect the actual shared persistence session; there is no renderer-local
dirty state.

After a document becomes Ready, the Shell obtains a committed snapshot,
prepares analysis, runs the parser job on GPUI's background executor, and fans
one accepted `Arc<ParsedDocument>` to Rich, its Render Document to Preview,
and its Outline through the same analysis owner. Pending and accepted-error
states preserve last-good structures while showing their status. A first parse
failure shows the exact parser error in Preview and Edit; Edit also offers
`Open in Split`, where Source remains available. When a last-good analysis
exists, Rich and Preview retain it and identify the current revision failure.
Parser failures are recorded without logging Markdown source text. No parse
runs during render, in the input callback, or on the GPUI thread.

The editable development sample uses the same pipeline with a 60 ms GPUI
debounce. Composition prevents committed snapshot/job creation; commit or
cancel schedules the resulting committed revision. The demo remains visibly
development-only and never becomes a persisted Workspace document.

Preview link, visible-heading, code-copy, and image-resource events are routed
by the Shell only after accepted-generation qualification. Unsafe link schemes
are rejected. Preview itself never opens a browser, reads a file, requests a
network resource, or mutates the document. The background UI boundary supports
bounded local PNG, JPEG, and static WebP; GIF, SVG, AVIF, animated WebP, and
all network image loading remain unsupported. Each Preview emits at most two
image jobs concurrently and retains at most 32 decoded images / 33,554,432
pixels; saturation and cache overflow remain visible diagnostics rather than
unbounded memory growth. Rich file-backed image requests reuse this bounded
loader through the Shell; the Rich renderer has no filesystem/network
authority and path changes clear its request/cache state before re-request.

## Settings and application-state boundary

Settings still contains only live Appearance choices and truthful About data.
The preference now persists as part of application state; Settings itself
does not write files.

`umark-macos` resolves
`~/Library/Application Support/Umark/state.json` through `dirs` 6.0.0.
`umark-app` performs 4 MiB-bounded reads and background atomic writes. Normal
structural changes debounce for 400 ms. Each write uses a same-directory
temporary file, flush, file sync, generation check, atomic rename, and parent-
directory sync. Old generations cannot replace new state. Corrupt input is
renamed to `state.corrupt-*.json`, defaults are used, and launch continues with
a diagnostic.

Cooperative application termination enters the cancellable native bridge,
resolves dirty-document policy and required Recovery durability, and completes
the final generation-checked background state flush before replying to AppKit.
The non-cancellable GPUI quit hook performs cleanup only. See
`APPLICATION_STATE.md` and `MACOS_TERMINATION_BRIDGE.md`.

## Actions, menus, focus, and accessibility

Shell actions remain registered once. Step 8B enables:

- Cmd-O: Open File;
- Cmd-Shift-O: Open Folder;
- Cmd-W: Close Current Tab;
- Ctrl-Tab / Ctrl-Shift-Tab: Next / Previous Tab;
- Cmd-,: Settings;
- Cmd-Shift-L / Cmd-Shift-R: left/right sidebar toggles;
- Refresh Workspace, Close Others, Close Right, and UTF-8-path-only Reveal in
  Finder through menus/context actions.

Cmd-S, Cmd-Shift-S, and document creation/file operations use the accepted
Step 10 lifecycle. Edit/Preview/Split switching is scoped to the current Ready
tab and never rebuilds its document or renderer entities.

Step 15E adds `Umark → Check for Updates…` as an application-scoped manual
action. Checking and Downloading disable duplicate checks. The renderer only
projects coordinator states and inert Release-note text; fixed GitHub policy,
semantic versions, exact asset validation, download integrity, cache identity,
and lifecycle remain in `umark-app`, while Objective-C networking/open/reveal
operations remain in `umark-macos`. Closing the dialog does not cancel a
download, and no update state enters normal application persistence.

The native Edit menu routes through a Shell-owned focus adapter: Rich receives
mutation actions in Edit, focused Source receives them in Split, and Preview
has no mutation target. Find remains Source-owned and reveals/focuses Source
in Split. A session-bound Rich link overlay temporarily disables generic edit
routing so a command cannot land in another tab. Developer entries remain
debug-only and stay outside Settings.

Keyboard focus moves to a Ready document on activation. Buttons retain
labels/tooltips and disabled semantics; tree names keep lossless path identity
and use lossy text only for display. Step 8B does not claim complete VoiceOver
verification, and Step 9C does not broaden that claim. Unit tests cover read-
only mutation guards, action registration, focus-preservation decisions, and
Preview/Outline semantics, but real GPUI key dispatch, IME delivery, native
Edit-menu enablement/routing, Preview accessibility, and focus restoration
remain explicit user manual verification items.

## Product boundary after Step 11D

The Shell hosts real editable Workspace documents, Rich Edit, native Preview,
Source/Preview Split, background revision-aware analysis, real Outline, and
the accepted save/Autosave/Recovery/watcher/conflict/file-operation lifecycle.
It still does not execute Raw HTML or diagrams, edit Rich Table cells, fetch
remote images, manage attachments, package an `.app`, or build a DMG.

See `RICH_EDITOR_INTEGRATION.md`, `EDIT_PREVIEW_SPLIT_MODES.md`,
`WORKSPACE_UI.md`, `PREVIEW_INTEGRATION.md`, `OUTLINE_SIDEBAR.md`,
`APPLICATION_STATE.md`, ADR 032, and `STEP_11D_HANDOFF.md`.
