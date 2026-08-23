# Umark Application Shell

Step 7 established Umark's formal GPUI desktop shell. Step 8B retains that
window, responsive panel, theme, Settings, action, and developer architecture
while replacing honest placeholders with real Workspace metadata and
read-only document sessions.

## Structure

Ownership remains split across stable boundaries:

```text
apps/umark-app
  application bootstrap, native menus, window lifecycle,
  persistence scheduling and atomic state storage

umark-macos
  macOS Application Support path resolution

umark-ui
  AppShellState, responsive chrome, WorkspaceUiModel,
  tabs and GPUI document sessions, settings and theme adapter

umark-workspace
  renderer/executor-neutral root, tree, scan, tab, and restore models

umark-theme
  renderer-neutral semantic colors and typography

umark-source-editor
  formal document-backed editor, read-only enforcement,
  and historical development input surfaces
```

`umark-workspace` does not depend on GPUI, AppKit, or `umark-ui`, and it never
creates a document entity. `umark-ui` does not parse raw file bytes, write
Workspace documents, or choose an Application Support path. The Shell invokes
the established Workspace/document blocking jobs on GPUI's background
executor and creates entities only on the main context after generation
acceptance.

Edit, Preview, and Split remain disabled future-mode chrome. A real Markdown
file is shown as Source and must not be mistaken for the future WYSIWYG Edit
mode.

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
- one Ready `Entity<DocumentBuffer>` and one Source Editor over that same
  entity for each real document;
- scan and load coordinators that reject stale, foreign, duplicate, or closed
  completions.

The app boundary listens only for structural persistence events. It snapshots
theme/sidebar/root/expansion/tab/active-path state; it does not serialize
document text, Undo, Recovery data, clipboard, parse trees, or search data.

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

A divider drag is clamped to 180–420 px and updates the width restored after a
manual collapse. Narrow layout is derived without overwriting the user's
manual choice: preserve center space, temporarily collapse the right outline
first, then the left file tree, clamp all widths to non-negative values, and
restore auto-collapsed panels when space returns.

Step 8B replaces the left placeholder with a virtualized real file tree. The
right Outline remains an honest document-aware placeholder; no heading data is
fabricated. The central area selects Welcome, Workspace empty, document
loading, read-only Source Editor, error, or an explicit development surface.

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
every Ready real-file Source Editor in place. It does not recreate any
`DocumentBuffer`.

Theme preference and manual sidebar geometry now persist through the
versioned application state. The state is restored before the asynchronous
Workspace scan finishes so launch does not visibly switch theme after content
arrives.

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
single document entity and its Source Editor. Invalid UTF-8, permission,
missing-file, and oversize failures become concise error states rather than
Rust debug dumps.

Every real Source Editor is read-only in Step 8B. Input/IME, history, delete,
Cut, Paste, and Replace cannot mutate; Copy, Select All, Find, selection, and
scroll remain available. Mutation actions are absent from read-only action
routing so the native Edit menu can disable them. Chrome shows a restrained
lock state; there is no dirty dot or fake save behavior.

The development sample remains an editable, explicitly development-only
surface. Its one shell-owned document entity is not a Workspace tab and is not
persisted.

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

The final-window close requests a last background flush through GPUI's public
quit hook. The locked framework imposes an approximately 200 ms maximum wait;
Umark reports failure instead of blocking indefinitely or writing on the UI
thread. See `APPLICATION_STATE.md` for the complete contract.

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

Cmd-S and Cmd-N remain unbound because real file lifecycle/new-document work
has not shipped. Edit/Preview/Split receive no misleading shortcuts.

The native Edit menu still routes to formal Source Editor actions. In a real
read-only tab Undo, Redo, Cut, and Paste are unavailable; Copy, Select All,
Find, Find Next, and Find Previous remain routed to the focused editor. The
editable demo retains its ordinary editing routes. Developer menu entries
remain debug-only and stay outside Settings.

Keyboard focus moves to a Ready document on activation. Buttons retain
labels/tooltips and disabled semantics; tree names keep lossless path identity
and use lossy text only for display. Step 8B does not claim complete VoiceOver
verification. Unit tests cover read-only mutation guards, action registration,
and focus-preservation decisions, but real GPUI key dispatch, IME delivery,
native Edit-menu enablement/routing, and focus restoration remain explicit
user manual verification items.

## Product boundary after Step 8B

The Shell now hosts real Workspace metadata and real read-only documents, but
it still does not implement save/dirty/autosave, file watching, external-
change conflicts, rename/move/delete, Preview, Outline data, Rich Editor,
`.app`, or DMG. Step 9 may consume the active document for Preview/Outline;
Step 10 owns editing and the complete file lifecycle.

See `WORKSPACE_UI.md`, `APPLICATION_STATE.md`, ADR 019, and
`STEP_8B_HANDOFF.md` for the integration and verification record.
