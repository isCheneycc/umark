# Step 7 Handoff: Formal Umark Application Shell

## Status

Step 7 implementation is complete and stops before Step 8. The independent
commit subject is:

```text
feat(ui): add formal Umark application shell
```

- Baseline SHA: `12e1a1c9d83d8b9b2a1db21adc0dec1f8031676f`.
- Baseline subject:
  `feat(source-editor): add viewport search and markdown highlighting`.
- Resolve the completion SHA after the commit exists with:

  ```bash
  git log -1 --format=%H -- docs/STEP_7_HANDOFF.md
  ```

## What was built

- A formal 1120 × 760 Umark window (840 × 560 declared minimum) using the
  locked public `gpui-component::TitleBar` window options and genuine macOS
  traffic lights. No fake traffic controls, private AppKit API, Swift host, or
  unsafe bridge was added.
- Renderer-neutral `AppShellState`, `ThemePreference`, `SidebarState`,
  `ShellSurface`, and future-only `ShellUiPreferences` values.
- A three-column layout with 236 px/220 px sidebar defaults, 180–420 px drag
  clamping, collapse/restore width memory, and derived right-first/left-second
  narrow-window collapse that never rewrites the user's manual preference.
- A static surface tab, disabled future Edit/Preview/Split chrome, honest file
  and outline placeholders, and a low-noise Welcome surface. There are no fake
  folders, files, headings, dirty states, or document sessions.
- Live in-memory Appearance Settings for System, Umark Light, and Catppuccin
  Macchiato plus a minimal About section and explicit persistence boundary.
- One shell-owned demo `Entity<DocumentBuffer>` injected into the formal
  Source Editor. Surface and theme switching update the existing editor and
  do not reconstruct the document.
- One semantic `umark-theme` → GPUI/gpui-component adapter for formal chrome.
  System Light maps to Umark Light; System Dark maps to Catppuccin Macchiato.
- Native Umark/Edit/View menus and single-registration shell actions. Edit
  menu Undo/Redo/Cut/Copy/Paste/Select All/Find reuse the formal Source Editor
  action types.
- Debug-only Developer entries for Source Editor Demo, the preserved
  gpui-component IME Spike, and the preserved Low-Level Input Spike. Spikes do
  not appear in Welcome or Settings and are not the product editing path.
- Baseline keyboard focus management, Settings focus restore, semantic
  disabled states, visible labels/tooltips, and theme-token contrast. This is
  not a claim of complete VoiceOver support.

## State and persistence boundary

`apps/umark-app` owns application startup, the native window, and menus.
`umark-ui` owns transient shell state and renderer-specific chrome.
`umark-theme` remains renderer-neutral. `umark-source-editor` continues to own
formal editing behavior.

Step 7 does not open a folder or file, create a Workspace, build a real tab or
outline model, save a setting, or write any application-state file. The
`ShellUiPreferences` DTO deliberately carries no `serde` dependency and is
not persisted. Step 8 must populate the placeholders from an app/workspace
state owner rather than move filesystem access into `umark-ui`.

## Modified files

Application bootstrap/window:

- `apps/umark-app/src/bootstrap.rs`
- `apps/umark-app/src/window.rs`

Formal shell and adapters:

- `crates/umark-ui/src/actions.rs`
- `crates/umark-ui/src/lib.rs`
- `crates/umark-ui/src/shell.rs`
- `crates/umark-ui/src/shell_state.rs`
- `crates/umark-ui/src/shell_layout.rs`
- `crates/umark-ui/src/theme_adapter.rs`
- `crates/umark-ui/src/title_bar.rs`
- `crates/umark-ui/src/tab_bar.rs`
- `crates/umark-ui/src/mode_switcher.rs`
- `crates/umark-ui/src/file_sidebar.rs`
- `crates/umark-ui/src/outline_sidebar.rs`
- `crates/umark-ui/src/empty_state.rs`
- `crates/umark-ui/src/settings.rs`
- `crates/umark-ui/src/document_surface.rs`
- `crates/umark-ui/src/ime_spike_page.rs`
- `crates/umark-ui/src/source_editor_demo.rs`

Minimal Source Editor integration seam:

- `crates/umark-source-editor/src/editor.rs`
- `crates/umark-source-editor/src/editor_state.rs`
- `crates/umark-source-editor/src/tests.rs`

Documentation:

- `docs/APP_SHELL.md`
- `docs/adr/017-formal-application-shell.md`
- `docs/STEP_7_HANDOFF.md`
- `docs/IMPLEMENTATION_STATUS.md`

If the final staged file list differs, this section must be reconciled with
`git diff --cached --name-only` before the commit.

## Automated validation record

All commands used the official rustup-managed toolchain with
`MACOSX_DEPLOYMENT_TARGET=14.0` and the active macOS SDK.

- `rustc 1.97.1 (8bab26f4f 2026-07-14)`, host
  `aarch64-apple-darwin`: exit 0.
- `cargo 1.97.1 (c980f4866 2026-06-30)`: exit 0.
- `./scripts/check-gpui-revision.sh`: exit 0; gpui-component/gpui-base remain
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`, Zed GPUI remains
  `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`, and single-source checks pass.
- `./scripts/check-crate-dependency-graph.sh`: exit 0.
- `cargo metadata --format-version 1 --locked`: exit 0 with non-empty output.
- `cargo tree -p umark-ui --locked`: exit 0; no dependency version changed.
- `cargo check --workspace --locked`: exit 0.
- `cargo fmt --all --check`: exit 0.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: exit 0.
- `cargo test -p umark-ui --locked`: exit 0; 32 UI tests passed.
- `cargo test --workspace --locked`: exit 0; 385 total tests passed (384 unit
  tests plus 1 doctest), including 32 theme and 142 Source Editor tests.
- `RUSTDOCFLAGS="-D warnings" cargo doc -p umark-ui --no-deps --locked`:
  exit 0.
- `cargo check -p umark-app --release --locked`: exit 0; debug-only Developer
  menu/state does not introduce release-only warnings.
- `./scripts/test-ffi-spike.sh`: exit 0 and `F1`; the static library and Swift
  Probe remain arm64, and the Probe remains macOS `minos 14.0`.
- `cargo run -p umark-app --locked`: build and launch succeeded; the native
  window close path ended the process normally with exit 0. The bare cargo
  executable has no bundle identifier, so computer control could not target
  it directly and the close control was operated manually. No `Ctrl-C` or
  termination signal was used as a substitute.
- `git diff --check`: exit 0 at the pre-handoff check; repeated immediately
  before staging/commit.

## Visual and interaction status

Automated semantic/layout assertions do not constitute visual acceptance.
No user visual sign-off has been received. Status:

```text
Needs user manual verification
```

- **Umark Light:** semantic token mapping implemented; visual cleanliness,
  hierarchy, and contrast judgment pending.
- **Catppuccin Macchiato:** semantic token mapping implemented; restrained
  palette/hierarchy judgment pending.
- **Traffic lights:** genuine native controls retained through the public
  title-bar API; physical clearance and full-screen/minimize/close pending.
- **Window dragging:** public title-bar drag path used; physical feel pending.
- **Left sidebar:** toggle, remembered width, clamp, divider drag, and derived
  collapse implemented; visual/drag feel pending.
- **Right outline:** toggle, remembered width, clamp, divider drag, and
  right-first auto-collapse implemented; visual/drag feel pending.
- **Narrow window:** pure policy prevents negative/overlapping panel geometry;
  actual window resizing pending.
- **Theme switching:** updates shell and formal Source Editor in place;
  flash-free visual result pending.
- **Settings:** in-memory overlay and focus route implemented; desktop-tool
  visual quality pending.
- **Source Editor:** one shell-owned document entity feeds the existing formal
  editor; IME/search/edit regression depends on the final gate and user input
  verification.
- **Edit menu:** formal actions are wired for Undo, Redo, Cut, Copy, Paste,
  Select All, and Find; actual native-menu focus routing pending smoke/manual
  verification.
- **Developer entries:** all three debug-only entries are wired; the historical
  spikes remain isolated from product surfaces.

### User visual acceptance checklist

1. Light is clean with light boundaries and restrained Apple Blue.
2. Macchiato is restrained rather than a colorful terminal.
3. Native traffic lights are visible and unobstructed.
4. The window drags normally from empty title-bar regions.
5. The three columns and their dividers align.
6. Both sidebar resize handles feel direct and natural.
7. A narrow window has no overlap or negative geometry.
8. Theme changes have no distracting flash.
9. Source Editor colors follow the selected theme.
10. Settings reads as a desktop-tool overlay rather than a web modal.
11. The shell avoids excessive cards, borders, shadows, gradients, and color.

## Known limitations

- No Workspace, folder/file opening, real file tree, document-session tabs,
  outline data, file lifecycle, or state restoration.
- No Edit/Preview/Split behavior; the chrome is explicitly disabled.
- Settings and sidebar preferences are in memory only.
- No Preview Renderer, Rich Editor, Swift/Xcode host, `.app`, or DMG.
- The Source Editor surface is development-only sample data, not a product
  document mode.
- Complete VoiceOver coverage and final visual/interaction acceptance remain
  pending.

## Protected file and next step

`Umark v0.1 剩余开发总执行计划.md` was not present in the repository root at
the recorded Step 7 start. Step 7 did not create, stage, modify, move, delete,
or commit it. The final parent-task status check repeats this boundary before
creating the commit.

**Execution stops here. Step 8 Workspace, real file tree, and tab/session data
were not entered.**
