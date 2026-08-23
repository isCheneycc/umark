# Umark Application Shell

Step 7 establishes the first formal Umark desktop shell. It is a GPUI view
layer around honest placeholder state and the existing formal Source Editor;
it is not a workspace implementation.

## Structure

The application is split across stable ownership boundaries:

```text
apps/umark-app
  application bootstrap, window options, native macOS menus

umark-ui
  AppShellState, responsive layout, title/tab/panel chrome,
  settings overlay, theme adapter, empty state, developer routing

umark-theme
  renderer-neutral semantic colors and typography

umark-source-editor
  the formal document-backed editor and historical input spikes
```

`umark-ui` does not read the filesystem, create a Workspace, save settings,
or own file-session data. The shell presents only two product surfaces:

- `ShellSurface::Welcome`, the default honest empty state.
- `ShellSurface::SourceEditorDevelopment`, an explicitly development-only
  host for the formal Source Editor.

Edit, Preview, and Split appear only as disabled future-mode chrome. They do
not claim to be implemented modes.

## State ownership

`AppShellState` is renderer-neutral state owned by the shell. It contains the
theme preference and resolved `UmarkTheme`, manual state for each sidebar, the
active formal surface, and whether the in-memory Settings overlay is open.

`SidebarState` distinguishes three values:

- `visible`: the user's explicit choice;
- `width`: the current expanded width;
- `previous_expanded_width`: the width restored after a manual collapse.

The shell defines `ShellUiPreferences` as a future persistence DTO. It has no
serialization dependency and Step 7 never reads or writes it to disk. Focus,
the open overlay, developer pages, responsive auto-collapse, and the demo
document are deliberately absent from this DTO.

## Window and panel geometry

The initial window is 1120 × 760 logical pixels and the declared minimum is
840 × 560. The formal layout uses these structural dimensions:

| Region | Size or range |
|---|---:|
| Window title chrome | 42 px |
| Tab bar | 36 px |
| Left file sidebar | 236 px default |
| Right outline sidebar | 220 px default |
| Either sidebar | 180–420 px |
| Central document area | 480 px preferred minimum |
| Native traffic-light reserve | 80 px |

Both sidebars have direct, one-to-one resize handles. A valid dragged width is
clamped to 180–420 px and becomes the width restored after collapse.

Narrow-window behavior is derived on each layout pass. It never overwrites a
user's manual visibility preference:

1. Keep at least the preferred central document width when possible.
2. Temporarily collapse the right outline first.
3. Temporarily collapse the left file sidebar only if the center is still too
   narrow.
4. Clamp every remaining width to a non-negative value.
5. Restore automatically collapsed panels when space returns.

The file sidebar says “No folder opened”; the outline says “No headings”. No
fake file, path, heading, dirty state, or disabled pseudo-operation is used to
make the shell look populated.

## Native window chrome

The window is opened with the locked `gpui-component::TitleBar` public window
options. macOS therefore owns the real traffic lights and normal close,
minimize, and zoom/full-screen behavior. The public component title bar starts
the native window move when the user drags its unoccupied region. Umark does
not draw fake red/yellow/green controls and does not call private AppKit APIs.
The content layout retains a traffic-light safe area so shell controls cannot
cover the native controls.

If a locked public API cannot provide a future chrome refinement reliably,
the policy is to keep standard native behavior rather than introduce a
private bridge.

## Theme resolution and adaptation

`ThemePreference` has exactly three choices:

- `System`;
- `Light`;
- `CatppuccinMacchiato`.

The platform appearance is observed at the app/UI boundary. `System` maps
macOS light appearance to Umark Light and macOS dark appearance to Catppuccin
Macchiato. Explicit preferences ignore subsequent system appearance changes.
`umark-theme` remains renderer-neutral and never queries macOS.

`theme_adapter.rs` is the only formal shell adapter from `umark_theme::Color`
and semantic typography into GPUI/gpui-component values. The title bar,
sidebars, tab chrome, empty states, Settings, and document surface consume
semantic tokens through this adapter instead of embedding product RGB
values. A theme change updates the component theme and the existing formal
Source Editor, then redraws the shell tree.

## Welcome and Source Editor development surfaces

Welcome is the default. It presents the Umark identity, a short product
description, and two actions that are real in Step 7: open the Source Editor
development surface or open Settings. It contains no file-open action.

The shell creates one `Entity<DocumentBuffer>` for the development sample and
injects that same entity into `SourceEditorDemo`. It is not recreated when the
surface or theme changes. The demo uses the formal
`umark_source_editor::SourceEditor`, not `SpikeBuffer` and not the
gpui-component generic editor. Theme changes update this editor in place;
editor Cmd+F and edit/history actions continue to use its own action routes.

The sample document is development data only. It is not a product document
session and does not imply a Workspace.

## Settings boundary

The Settings overlay contains only currently meaningful information:

- Appearance: System, Umark Light, Catppuccin Macchiato;
- About: Umark 0.1.0, Apple Silicon, macOS 14+;
- an explicit notice that persistence is a later app-state integration.

Changing Appearance is immediate and in memory. Opening Settings moves focus
into the overlay; closing it restores the prior focus where possible. The
overlay blocks underlying shell controls while open. Step 7 does not add a
fake editor option and does not write `~/Library/Application Support`.

## Actions, menus, focus, and accessibility

Shell actions are registered once in `umark-ui::actions`. The shell owns:
sidebar toggles, Settings open/close, formal-surface switching, and debug-only
developer routing. It binds Cmd-, to Settings, Cmd-Shift-L to the file
sidebar, and Cmd-Shift-R to the outline. The public dialog's keyboard behavior
closes Settings on Escape, with the shell close action retained for shell-focus
routing. File lifecycle shortcuts such as Cmd-O, Cmd-S, and Cmd-N remain
unclaimed.

The native Edit menu reuses formal Source Editor actions for Undo, Redo, Cut,
Copy, Paste, Select All, and Find. It does not proxy them through
gpui-component Editor. The View menu exposes the real shell actions. Debug
builds add Source Editor Demo, IME Spike, and Low-Level Input Spike to a
Developer menu; release builds can omit that menu. The historical spikes are
kept out of ordinary Settings and the default Welcome surface.

Step 7 provides baseline keyboard focus, disabled-state semantics, readable
labels/tooltips, semantic contrast tokens, and minimum button hit targets. It
does not claim complete VoiceOver validation; that remains a manual and later
accessibility pass.

## Step 8 replacement boundary

Step 8 may replace the file-sidebar placeholder, static surface tab, and
outline empty state with real Workspace/session data. It must do so through
an app/workspace state layer. It must not turn `umark-ui` into a filesystem
owner, create a second document buffer for the same session, or make the
theme core depend on GPUI.
