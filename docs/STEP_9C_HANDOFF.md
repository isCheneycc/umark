# Step 9C Handoff: Native Preview, Source Mode, and Outline

## Status and commit lookup

Step 9C implementation and its independent automated quality gate are complete.
The accepted baseline is the Step 9B commit:

```text
06ce04410b0dc613e81c872fdffa28a7cac846e7
feat(workspace): add document analysis and outline coordination
```

Resolve the immutable Step 9C completion commit after checkout with:

```bash
git log -1 --format=%H -- docs/STEP_9C_HANDOFF.md
```

The commit subject is:

```text
feat(ui): integrate native preview and outline sidebar
```

## Delivered architecture

Every Ready `UiDocumentSession` retains the one Step 8B
`Entity<DocumentBuffer>`, one formal Source Editor, one
`DocumentAnalysisSession`, and one persistent `NativePreview` entity:

```text
sole Entity<DocumentBuffer>
    -> committed snapshot
    -> DocumentAnalysisSession
    -> ParseJob on GPUI background executor
    -> accepted Arc<ParsedDocument>
       +-- shared Arc<RenderDocument> -> existing NativePreview
       `-- same Outline              -> virtualized right sidebar
```

Preview never reparses Markdown and has no filesystem, network, Workspace,
Comrak, or `DocumentBuffer` dependency. `cargo tree -p umark-preview --locked`
shows exactly three direct production dependencies: locked GPUI,
`umark-render-model`, and `umark-theme`. There is no WebView.

The integration keeps render-node identity, Outline identity, source spans,
and diagnostics on one accepted parse. No session stores a synchronized full
Markdown `String`, second Rope, second document entity, or second Undo stack.

## Source, Preview, and entity stability

`DocumentViewMode` has exactly `Source` and `Preview`. Source is the temporary
product-facing source mode, not WYSIWYG Edit. Preview is enabled after usable
analysis. Split remains a real disabled control with its Step 10 tooltip;
working Edit is absent.

Mode is tab-local and intentionally not persisted. Restored tabs default to
Source. A real GPUI entity test proves Source/Preview switches preserve:

- document, Source Editor, and Native Preview entity IDs;
- document revision and file revision;
- Source selection;
- document-load generation; and
- the tab's analysis revision.

Native Preview owns the single runtime scroll state, so hiding and showing the
same entity preserves Preview scroll. Theme and active-tab updates mutate the
existing Preview rather than replacing it. A failed accepted projection is
reported with session, preview generation, and revision instead of presenting
false Ready state.

## Parse scheduling and stale-result policy

Real read-only files schedule one committed snapshot after their existing
background UTF-8 load becomes Ready. The parser job runs on GPUI's background
executor and returns to the main context. The tab, session, revision,
coordinator, and generation must all still match before publication.

The editable development demo listens to formal Source Editor document-change
events and uses a 60 ms GPUI timer. Timer expiry rechecks intent sequence,
revision, document identity, and composition state before creating a committed
snapshot or job. Composition begin invalidates pending/in-flight work;
transient marked text creates neither snapshot nor parse job. Commit and cancel
schedule fresh committed work, including cancel back to the same revision.

Stale revision, stale generation, foreign coordinator, duplicate completion,
closed session, replaced tab, and old Preview events are classified and cannot
publish UI state. An accepted error remains observable while retaining the
last-good Preview and Outline. Retry creates a fresh generation even for the
same failed revision; this branch has a Shell-level regression test.

The 10 MiB tests prove accepted background parsing, rejection of an obsolete
10 MiB completion, bounded Source Editor viewport behavior, and bounded
Preview planning. They intentionally use no machine-dependent timing limit.

## Preview renderer result

The Step 9A native renderer remains intact:

- locked GPUI variable-height `ListState` renders visible top-level blocks plus
  480 px overdraw instead of permanent per-block Views;
- 1 MiB paragraph/compound, 2 MiB or 20,000-line code, and 20,000-row table
  budgets select explicit Unicode-safe fallbacks;
- paragraph, H1-H6, bullet/ordered/task list, block quote, code, table,
  thematic break, and raw semantic presentations remain native;
- raw HTML is escaped/inert, front matter is hidden, and Mermaid/PlantUML are
  inert unsupported code fallbacks; and
- code copy uses GPUI clipboard, preserves Unicode/NUL, logs no literal, and
  cannot advance `DocumentRevision`.

## Outline result

The right sidebar consumes the active session's accepted or last-good Outline
and never parses independently. Locked GPUI `uniform_list` creates only visible
rows. H1-H6 hierarchy, level jumps, long-title ellipsis/tooltip, Chinese,
Emoji, combining content, and duplicate heading identities are retained.

The panel distinguishes no document, parsing, no headings, ready, parse error,
pending-with-last-good, and error-with-last-good. Changing tabs changes the
owner immediately. Every row callback captures its session/generation owner
and rechecks it at activation, so an old row cannot navigate a new tab or
snapshot.

- Source mode collapses selection at the current item's exact `SourceSpan`
  start, reveals even a distant logical line, and focuses the existing Source
  Editor.
- Preview mode reveals the same item's `RenderNodeId` in the existing Preview.
  Last-good navigation remains valid only for its installed generation.
- Source current heading uses the selection head and source-offset query.
- Preview current heading uses a generation-qualified
  `VisibleHeadingChanged` event.

No Outline action changes mode or document revision.

## Links and local images

Link activation is classified before any side effect:

| Class | Step 9C behavior |
|---|---|
| Current-document `#fragment` | resolves the current accepted heading and reveals it |
| HTTP / HTTPS / mailto | validated again by `umark-macos`, then submitted to the public system opener |
| javascript / data / file / custom / malformed | rejected with a non-blocking diagnostic |
| Relative Markdown | safely classified; opening is reported as not yet implemented |
| Other relative resource | never passed to the external opener |

Local image decode is implemented for PNG, JPEG, and static WebP through the
locked public GPUI decoder. Preview only emits typed requests; the UI performs
background path validation, ordinary-file read, preflight, and decode. Network
loading is impossible on this path.

The untrusted-resource boundary requires a relative path with no scheme,
absolute root, traversal, control characters, ambiguous whitespace, or
symlink component. Canonical containment, ordinary-file status, device/inode
identity, and read length are rechecked. Compressed input is capped at 32 MiB;
PNG/JPEG/WebP headers are validated before decode; one side is capped at
16,384 px and one image at 16,777,216 pixels. Postdecode validation requires
one frame and repeats the pixel limit.

Each `NativePreview` additionally enforces a complete document-lifecycle
budget: at most 2 concurrent image jobs, 32 cached native images, and
33,554,432 cached pixels (about 128 MiB BGRA). Saturated concurrency leaves a
request waiting and records a bounded diagnostic; completion schedules later
visible requests. Cache overflow becomes an explicit Failed placeholder; it
is never hidden by unbounded retention or silent eviction. New render documents
reset resource counters and diagnostics. Tab/generation/foreign/duplicate
completions are rejected.

GIF, SVG, AVIF, animated WebP, and network images remain explicit unsupported
placeholders. Step 12 may add them only with equivalent predecode and aggregate
resource limits. Image bytes never enter logs, Debug output, or application
state.

## Real-file and persistence boundaries

Real Source Editors remain fail-closed read-only. Typing, IME mutation, Cut,
Paste, Replace, Undo, and Redo cannot mutate. Selection, scroll, Find, Copy,
Preview browsing, Outline reveal, links, code copy, tab/theme/mode switches,
and image loading leave `DocumentRevision` unchanged. The development demo is
the only editable surface and remains explicitly development-only.

Step 9C does not persist view mode, parse/render/Outline data, Preview scroll,
visible heading, source selection, image bytes, clipboard data, or diagnostics.
Existing versioned Shell preferences and path-only Workspace/tab state are
unchanged.

## Modified files

Implementation and integration:

- `crates/umark-preview/src/{lib,image_renderer,inline_renderer,preview}.rs`;
- `crates/umark-workspace/src/{lib,document_session,workspace}.rs`;
- `crates/umark-source-editor/src/{editor,layout}.rs`;
- `crates/umark-ui/src/{lib,document_session,mode_switcher,outline_sidebar,preview_integration,shell,source_editor_demo,title_bar}.rs`;
- `crates/umark-ui/Cargo.toml` (test-only locked GPUI test-support projection);
- `crates/umark-macos/src/{lib,external_url}.rs`.

Documentation:

- `docs/PREVIEW_INTEGRATION.md`;
- `docs/OUTLINE_SIDEBAR.md`;
- `docs/adr/022-preview-outline-and-analysis-integration.md`;
- `docs/STEP_9C_HANDOFF.md`;
- `docs/APP_SHELL.md`;
- `docs/WORKSPACE_UI.md`;
- `docs/IMPLEMENTATION_STATUS.md`.

No dependency version, `Cargo.lock`, GPUI revision, Comrak version, Rust
version, or macOS deployment target changed.

## Automated verification

Final release-sensitive validation used a fresh isolated Cargo target and
explicit official rustup compiler paths:

```text
rustc 1.97.1 (8bab26f4f 2026-07-14)
host: aarch64-apple-darwin
LLVM: 22.1.6
MACOSX_DEPLOYMENT_TARGET=14.0
```

| Check | Result |
|---|---|
| GPUI component/base and Zed GPUI exact revisions | Passed |
| Exact internal crate graph | Passed |
| Locked Cargo metadata and three dependency trees | Passed |
| Workspace check | Passed |
| Rustfmt | Passed |
| Workspace all-target Clippy, `-D warnings` | Passed |
| `umark-preview` | 34 passed |
| `umark-workspace` | 54 passed |
| `umark-ui` | 73 passed |
| Full Workspace | 531 unit tests + 1 doctest passed |
| Preview/Workspace/UI Rustdoc, `-D warnings` | Passed |
| FFI Spike | F1 |
| Rust staticlib | arm64 |
| Swift Probe | arm64, macOS, minos 14.0 |
| `git diff --check` | Passed |

The locked transitive `block 0.1.6` future-incompatibility notice remains
visible; no lint or dependency rule was weakened.

The app built and launched from `cargo run -p umark-app --locked`. The raw
Cargo executable has no app identity addressable by the available computer
control surface, so a normal window-close exit and visual interaction were
not claimed as passed. The verification process was terminated only as
cleanup, not counted as normal-close acceptance.

## Manual acceptance

Step 7/8 carry-forward visual/system status:

```text
Needs user manual verification
```

Step 9 Source/Preview/Outline visual and interaction status:

```text
Needs user manual verification
```

The user checklist remains: real Open File/Open Folder/drop and menus;
traffic lights/window drag/state restore/narrow layout; Light and Macchiato;
full GFM Preview; Source selection and Preview scroll retention; H1-H6 Outline
reveal/current heading across tabs; local images and external links; 10 MiB
responsiveness; and normal application close exit 0.

## Known limits and stop point

- Source is temporary, not WYSIWYG Edit; Split is disabled.
- Real files remain read-only; there is no save, dirty state, autosave,
  watcher, or external-change conflict handling.
- Relative Markdown tab navigation is classified but not opened.
- Raw HTML and diagrams remain inert.
- GIF, SVG, AVIF, animated WebP, and network images are unsupported.
- Obsolete parse work is rejected on completion rather than hard-cancelled.
- Parse/render/Outline/mode/scroll state is not persisted.
- Complete VoiceOver and native visual behavior still require user testing.
- The locked `block 0.1.6` future-incompatibility warning remains upstream.

Step 9C stops here. Step 10 file editing/save/autosave/watcher/Split and Step 11
Rich Editor were not started.

The protected user plan `Umark v0.1 剩余开发总执行计划.md` was not present in
the worktree during final staging and was not added, modified, moved, or
deleted. No broad add, clean, stash, or destructive reset was used.
