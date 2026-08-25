# Step 11D Handoff: Final Edit, Preview, and Split Integration

## Status and commit lookup

The immutable Step 11D baseline is:

```text
4853e87977bfdf750e7b9c1509640b5a1288f063
feat(rich-editor): add block markdown editing and fallbacks
```

The completion commit is intentionally not hard-coded into the document it
contains. Resolve it after checkout with:

```bash
git log -1 --format=%H -- docs/STEP_11D_HANDOFF.md
```

Required subject:

```text
feat(editor): complete edit preview and split modes
```

The implementation and locked automated gate are complete. Native interaction
and visual QA remain **pending user manual verification**.

## Delivered product modes

The formal Ready-document presentation is now:

```text
Edit    = RichEditor
Preview = NativePreview
Split   = SourceEditor + NativePreview
```

All controls are real for a Ready session. Edit defaults for new/opened
documents unless validated restored state selects another mode. Source-only is
not an ordinary product mode; it remains a clearly marked Developer surface.

## Entity and document identity

Each Ready session creates and retains:

- one `Entity<DocumentBuffer>` as the sole mutable Markdown truth;
- one `Entity<RichEditor>` bound to that document;
- one `Entity<SourceEditor>` bound to that document;
- one persistent `Entity<NativePreview>`; and
- one renderer-neutral `DocumentAnalysisSession`.

Mode and theme switching, tab activation, Save/Save As, Rename/Move, and
same-entity watcher reload do not recreate those entities. There is no second
complete Markdown text, Rope, Rich AST, Undo stack, dirty flag, save point, or
Recovery implementation.

## Parse and Outline integration

One accepted `Arc<ParsedDocument>` fans out to the existing Rich Editor, its
shared Render Document to Preview, and the same analysis owner's Outline.
Stale, foreign, duplicate, closed, or wrong-revision results update no view.
Composition marked text is excluded; commit/cancel schedules the committed
revision. Parse failure retains last-good Rich/Preview/Outline state and safe
fallbacks.

Outline behavior is mode-specific:

- Edit reveals the accepted Source span in Rich and focuses Rich;
- Preview reveals the accepted render node; and
- Split coordinates accepted Source/Preview reveals and focuses Source for an
  explicit Rich fallback.

Current heading follows Rich selection, Preview visible heading, or the active
Split pane as appropriate.

## Editing and file lifecycle

Rich commits enter the same Shell document-change path already used by Source.
Document dirty/save point, manual Save, Autosave, Recovery, watcher conflict,
safe termination, Rename, Move, Trash, and Save As therefore operate on the
same document and persistence session. Rich undo back to the exact save point
can make the session clean; canceled IME and no-text pending formatting do not
make it dirty.

Both formal editors receive the same fail-closed editing mode. Clean external
reload updates the existing document and synchronizes Source/Rich presentation
in place. A path identity change invalidates Rich image resource state so
relative images are requested against the new location.

## Selection, scroll, focus, and Version 4 state

Source and Rich retain independent directional selections. Version 4 adds an
optional source-anchor Rich scroll position while retaining Source x/y scroll,
Preview semantic scroll, Split ratio/focus, and Outline Source position.

Migration is exact:

```text
V3 Source  -> V4 Edit
V3 Preview -> V4 Preview
V3 Split   -> V4 Split
missing V4 mode -> Edit
```

V1/V2 state receives no document-view record and restores the Edit default.
State remains content-free: it contains no Markdown, Rich projection/AST,
parse/render product, Undo, image, or entity identity.

## Menu, link, and image integration

The Shell routes native edit actions to Rich in Edit or focused Source in
Split; Preview has no mutation target. Find remains Source-owned and reveals
Source in Split. Rich link editing uses one overlay bound to the requesting
session/selection, and ordinary edit routing is disabled while that overlay is
active.

File-backed Rich image requests reuse the existing bounded local-image loader
off the GPUI thread. The completion must still match the session, Rich entity,
and ticket. Rich performs no filesystem/network I/O and remote images remain
unsupported.

## Large-document and fallback result

The formal integration retains the Step 11C visible-block mounting and bounded
giant paragraph/code/table/Raw fallbacks. Rich input/layout/paint does not call
`materialize_text()`, and modes do not retain one full Markdown copy apiece.
Machine-specific performance thresholds remain Step 14 work.

## Automatic verification status

Completed locally with official rustup Rust 1.97.1 and the macOS 14 target:

- GPUI single-source and internal crate-graph guards: passed;
- locked Cargo metadata and `cargo tree -p umark-rich-editor`: passed;
- Workspace check: passed;
- Rustfmt: passed;
- Workspace all-target Clippy with `-D warnings`: passed after replacing the
  eight-argument Untitled constructor with one cohesive internal binding;
- `cargo test -p umark-markdown --locked`: **57 passed, 0 failed**;
- `cargo test -p umark-rich-editor --locked`: **248 passed, 0 failed**;
- `cargo test -p umark-ui --locked`: **206 passed, 0 failed**;
- `cargo test --workspace --locked`: **1,110 unit/integration tests plus one
  doctest passed, 0 failed**; the native termination panic-barrier harness also
  completed successfully;
- warning-denied Rustdoc for Rich Editor and UI: passed;
- FFI spike: exactly **F1**; the staticlib and Swift Probe are arm64 and the
  Probe is macOS minos 14.0;
- `git diff --check`: passed.

The application command built and launched the native window, installed the
termination bridge, validated Recovery storage, and opened the real-file
editing gate. The raw Cargo executable is not addressable by the available
bundle-ID-based UI controller, so it was interrupted only to clean up the smoke
run; a normal window-close exit is not claimed and remains in manual QA.

## Native/manual QA

Status: **Needs user manual verification**.

No pass is claimed for the full native checklist: default Edit, `## ` to H2
and one-Undo restoration, Chinese Heading/IME/candidate window, Heading Enter
and Backspace, inline formats/link, List/Task/Quote/Code, Table/Raw/Mermaid
fallback, three modes, Outline in each mode, Save/Autosave/Recovery/conflict,
Rename/Move/Trash then Save As, Light/Macchiato, 10 MiB interaction, and normal
window exit.

## Known limits

- Split remains Source + Preview; no Rich + Preview mode exists.
- Product Find enters/focuses Source in Split rather than adding a second Rich
  search engine.
- Table, Raw HTML, Mermaid, PlantUML, images, thematic breaks, giant blocks,
  and ambiguous structures remain atomic/inert or route to Split.
- Raw HTML and diagram source are never executed; remote images are never
  fetched.
- Image insertion/copying, attachment management, Rich Table editing, and
  broad structural rewrites remain future work.
- Full native IME, focus, menu, theme, accessibility, and visual acceptance is
  pending user verification.

## Documentation

- Product integration: `docs/RICH_EDITOR_INTEGRATION.md`.
- Mode contract: `docs/EDIT_PREVIEW_SPLIT_MODES.md`.
- Architecture decision: `docs/adr/032-final-editor-mode-integration.md`.
- This handoff: `docs/STEP_11D_HANDOFF.md`.
- Updated Shell, Workspace UI, application-state, Preview, and implementation
  status documents are part of the same Step 11D change.

## Final verification commands

```bash
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh
rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-rich-editor --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all -- --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-markdown --locked
rustup run 1.97.1 cargo test -p umark-rich-editor --locked
rustup run 1.97.1 cargo test -p umark-ui --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-rich-editor -p umark-ui --no-deps --locked
./scripts/test-ffi-spike.sh
cargo run -p umark-app --locked
git diff --check
```

Step 11D stops after its independent local commit. Step 12 attachment work and
Step 13 Quick Look are not executed by this step.
