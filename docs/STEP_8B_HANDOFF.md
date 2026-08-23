# Step 8B Handoff: Workspace UI, Read-only Tabs, and Restore

## Status and commit

Step 8B implementation and its independent automated quality gate are
complete. Native visual/system interaction remains explicitly pending user
manual verification.

- Step 8B baseline is the independent Step 8A commit:
  `e06bee5aaff2ae2868daa97fda47440e8ffb535b`.
- Step 8A subject: `feat(workspace): add workspace tree and session core`.
- Planned Step 8B subject:
  `feat(ui): integrate workspace file tree and document tabs`.
- Resolve the completion SHA without inventing one:

  ```bash
  git log -1 --format=%H --grep='^feat(ui): integrate workspace file tree and document tabs$'
  ```

## Implemented scope

- Public GPUI Open File and Open Folder panels; Open File is multi-select and
  accepts the established Markdown extensions.
- Public GPUI `ExternalPaths` drop handling for folders and Markdown files,
  with honest diagnostics for images and unsupported entries.
- Background canonical root construction, Step 8A scan jobs, explicit Refresh,
  and generation acceptance.
- Real ignore-aware file tree over `WorkspaceUiModel`; no fake files.
- GPUI `uniform_list` construction from visible row IDs, not one permanent
  View per indexed node.
- Directory disclosure/double-click expansion and Markdown double-click/Enter
  open behavior.
- Pure `TabModel` ordering/deduplication paired with renderer-owned document
  sessions.
- Loading, Ready/read-only, and typed Error tab/surface states.
- Close, Close Others, Close Right, Next, Previous, middle-click close where
  the public input API exposes it, and final-tab empty-surface behavior.
- Loose Markdown files inside or outside a Workspace; root replacement retains
  existing tabs and clears only the old tree.
- Background `load_utf8_file_blocking` with `FileRevision`, strict UTF-8, and
  the existing 64 MiB limit.
- Load generation/coalescing and rejection of stale, foreign, duplicate, or
  closed-session completions.
- Per-canonical-path user intent ordering before tab creation, so an older
  Open File/Finder-drop preparation cannot reopen a path after a newer Close.
- Independent root-request and displayed-scan Loading/Error ownership; their
  completions cannot clear or finish one another.
- Exactly one `Entity<DocumentBuffer>` per Ready tab, shared with the formal
  Source Editor and retained across tab/theme/sidebar/tree changes.
- Source Editor read-only mode for real files. Copy, Find, selection, and
  scroll remain usable; input, IME mutation, deletion, Cut, Paste, Replace,
  Undo, and Redo cannot mutate.
- Versioned application state for theme, sidebar geometry, Workspace root,
  expansions, tab order, and active tab.
- Startup merge semantics in which user-touched tab state is authoritative,
  path-preparation generations cannot reopen explicitly closed tabs, and late
  loads cannot steal focus from Welcome, Settings, or Developer surfaces.
- macOS Application Support path resolution through `umark-macos` and
  exact-pinned `dirs` 6.0.0.
- Bounded/background/generation-ordered atomic state persistence, 400 ms
  structural debounce, corrupt-state backup, async restoration, and finite
  final-close flush.

## State and restore contract

The state file is:

```text
~/Library/Application Support/Umark/state.json
```

It contains `ShellUiPreferences` plus path-only
`WorkspaceRestoreStateV1`. It contains no document contents, Undo/Redo,
Recovery payload, clipboard, syntax tree, search result, parsed Markdown, or
raw `FileRevision`. Disk reads are bounded at 4 MiB and application restore is
bounded to 100 tabs.

Writes use a same-directory create-new temporary file, flush, file sync,
generation check, atomic rename, and parent-directory sync. Late old writes
cannot overwrite the newest generation. Malformed or unsupported state is
preserved as `state.corrupt-<timestamp>-<pid>-<counter>.json`, defaults are
used, and a non-blocking diagnostic is retained.

The window opens before path probing, scans, and tab loads complete. Theme and
sidebar preferences apply before the Workspace scan finishes. Missing roots
or files and a bad individual document cannot block unrelated restored tabs.
Loose file tabs are restored through the same canonical-path path. Before path
validation, the Shell emits a complete saved/current merged fallback; changes
during Applying refresh it in memory without writing an intermediate partial
state. Only RestoreFinished schedules a durable write, while RestoreFailed
preserves the existing file.

The locked GPUI quit hook applies an approximately 200 ms hard ceiling to
async shutdown handlers. The final flush uses that public bounded path and
reports failure; the latest successful debounced write remains the fallback.

## Files in the Step 8B change

Application and system boundary:

- `apps/umark-app/src/`
- `crates/umark-macos/Cargo.toml`
- `crates/umark-macos/src/application.rs`

Formal UI/session integration:

- `crates/umark-ui/Cargo.toml`
- `crates/umark-ui/src/`
- `crates/umark-source-editor/src/editor.rs`
- `crates/umark-source-editor/src/editor_state.rs`
- `crates/umark-source-editor/src/tests.rs`

Manifest and documentation:

- `Cargo.toml`
- `Cargo.lock`
- `docs/WORKSPACE_UI.md`
- `docs/APPLICATION_STATE.md`
- `docs/adr/019-workspace-ui-and-restore.md`
- `docs/STEP_8B_HANDOFF.md`
- `docs/APP_SHELL.md`
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/DEPENDENCIES.md`
- `THIRD_PARTY_NOTICES.md`

Before staging, inspect the exact changed-file list and add only Step 8B files.
The protected user plan must not be included.

## Dependency record

Step 8B adds one exact direct external dependency:

```text
umark-macos
└── dirs = 6.0.0
    └── dirs-sys = 0.5.0
        ├── libc
        └── option-ext
```

`dirs` is licensed `MIT OR Apache-2.0` and is used only to resolve the native
per-user Application Support directory. Step 8B also reuses the already
pinned `serde` 1.0.229 and `serde_json` 1.0.151 for the combined application
DTO; they are not new package identities. No Tokio, async-std, `notify`,
private AppKit bridge, or alternate file-dialog dependency is added.

## Automated validation record

All release-sensitive commands used official rustup Rust 1.97.1
(`8bab26f4f68e0e26f0bb7960be334d5b520ea452`) on
`aarch64-apple-darwin`, with `MACOSX_DEPLOYMENT_TARGET=14.0` and the active
macOS SDK.

- GPUI revision check: exit 0; gpui-component/base remain
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`, Zed GPUI remains
  `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`, and single-source checks pass.
- Internal crate dependency graph: exit 0 for all 15 Workspace packages.
- Locked Cargo metadata: exit 0 with non-empty version-1 output.
- Locked `cargo tree` for `umark-workspace` and `umark-ui`: exit 0.
- Workspace check, Rustfmt check, and all-target warning-denied Clippy: exit 0.
- `cargo test -p umark-workspace --locked`: exit 0; 32 passed.
- `cargo test -p umark-ui --locked`: exit 0; 60 passed.
- `cargo test --workspace --locked`: exit 0; 458 unit tests plus one
  `umark-theme` doctest passed. This includes 147 Source Editor tests, its
  bounded 10 MiB viewport/grapheme/search cases, 96 document tests with 10 MiB
  file/snapshot coverage, and 8 application-state tests.
- Warning-denied Rustdoc for `umark-workspace` and `umark-ui`: exit 0.
- FFI Spike: exit 0 and exactly `F1`. Static library
  `target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a` is
  arm64; `/tmp/umark-ffi-spike` is arm64, platform macOS, minos 14.0. The
  expected Apple `nm` LLVM metadata-reader diagnostics remain explicitly
  classified; exact exports and the final linked Probe pass.
- `git diff --check`: exit 0; repeated after the final documentation update
  and immediately before staging.

The unbundled Cargo executable built and launched its native window. Computer
control could not address that raw executable by app identity, so the attempted
smoke process was explicitly terminated and is not counted as a normal-close
pass. Native panel/menu interaction and normal close with exit 0 remain
`Needs user manual verification`; no claim is made that Ctrl-C validates the
quit path.

## Behavioral acceptance summary

| Area | Step 8B result |
|---|---|
| `.gitignore` / `.ignore` / Git exclude | Consumed from accepted Step 8A scan |
| Dotfiles and `.git` | Hidden by default |
| Directory symlinks | Shown/classified, never followed |
| Scan limits | 100,000 nodes / depth 128, partial diagnostics |
| Tree allocation | `uniform_list`; visible rows only |
| Open File | Public native GPUI panel, multiple Markdown files |
| Open Folder | Public native GPUI panel, one directory |
| Finder drop | Public `ExternalPaths`; folder/Markdown supported |
| Loose files | Supported and restored without fake tree nodes |
| Duplicate path | Existing canonical-path tab focused |
| Real document mode | Source, read-only, one document entity |
| Late load after close/retry | Rejected by generation/session coordinator |
| Workspace/Tab/Theme/Sidebar restore | Versioned, async, bounded |
| Corrupt state | Backed up; default startup continues |
| Watcher / autosave | Not implemented |
| Preview / Outline | Not implemented; honest placeholder remains |
| Fake dirty state | None |

Finder Reveal is available only for a valid UTF-8 display path. This is an
explicit limitation of the locked public GPUI macOS reveal implementation;
non-UTF-8 path identity, opening, deduplication, and in-process tree behavior
remain lossless.

## Manual validation

Step 7 visual acceptance: **pending user manual verification**.

Step 8 visual/system acceptance: **pending user manual verification**.

The user should verify with real files and a normal application close:

1. Light and Macchiato stay restrained and readable.
2. Native traffic lights remain unobstructed and the title bar drags.
3. Open a real Markdown folder; `.git`, dotfiles, and ignored paths stay
   hidden.
4. Directory expansion remains responsive and narrow-window panels do not
   overlap.
5. Open 5–10 real tabs; duplicate open focuses, then Close/Others/Right and
   Next/Previous behave predictably.
6. Real files clearly show Source/read-only state; typing, IME, Cut, Paste,
   Replace, Undo, and Redo do not modify text, while Copy and Find work.
7. Drop a folder and several Markdown files from Finder.
8. Restart and verify Workspace, expanded directories, tabs, active tab,
   theme, and sidebar state.
9. Remove a restored file and corrupt a test state payload; the app still
   launches with usable diagnostics.
10. Close the final window normally and confirm process exit code 0.

## Known limitations and stop point

- Real documents are intentionally read-only.
- There is no save, dirty state, autosave, Recovery UI, file watcher, external
  modification conflict handling, rename/move/delete, or attachment writing.
- Tree freshness requires explicit Refresh Workspace.
- Preview, Outline data, Rich Editor, and Edit/Preview/Split product modes are
  not implemented.
- Finder Reveal is UTF-8-display-path-only under the locked public GPUI API.
- V1 JSON cannot persist arbitrary non-UTF-8 Unix paths; serialization fails
  rather than becoming lossy.
- The final shutdown flush is constrained by GPUI's approximately 200 ms quit
  future limit.
- Step 7 and Step 8 visual/system checks require user manual verification.

Step 8B ends here. Step 9 Preview/Outline and Step 10 File Lifecycle were not
executed.

`Umark v0.1 剩余开发总执行计划.md` remains user-owned and must not be
staged, committed, modified, moved, or deleted.
