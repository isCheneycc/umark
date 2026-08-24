# Step 9A Handoff: Native Markdown Preview Renderer

## Status and commit

Step 9A starts from the accepted Step 8B baseline:

```text
c8c2b5174938734394221b5a8ec2508eed3de173
feat(ui): integrate workspace file tree and document tabs
```

The planned independent commit subject is:

```text
feat(preview): add native markdown renderer
```

Do not write a provisional completion SHA into this handoff. Immediately after
the independent Step 9A commit, resolve and record the actual completion with:

```bash
git rev-parse HEAD
```

The independent Step 9A implementation and locked automated quality gate are
complete. Native visual and accessibility behavior remains a manual check and
is not claimed by this handoff.

## Scope delivered by Step 9A

The implementation scope is limited to `umark-preview` plus this step's
documentation and required status record. It provides:

- native GPUI rendering over `Arc<RenderDocument>`;
- a reusable Preview entity/state rather than one entity per revision;
- locked GPUI `ListState` as the single runtime variable-height scroll truth;
- visible top-level items plus 480 px native overdraw, without permanent block Views;
- exact post-layout heading geometry for nested reveal/current-heading events;
- an independent pure Fenwick planner and bounded cache for deterministic tests;
- paragraph, heading, list/task, quote, code, table, thematic-break, raw,
  link, image-placeholder, and complete inline semantic presentations;
- deterministic fallback behavior for a single pathological block;
- semantic theme consumption through the Preview GPUI boundary;
- typed visible-heading, link, code-copy, and image-resource events; and
- baseline keyboard/accessibility semantics without a complete VoiceOver
  claim.

Step 9A does not wire Preview into a real Workspace session, schedule parsing,
or implement Outline. Those are Step 9B and Step 9C responsibilities.

## Boundary audit

The Preview source of truth is exactly:

```text
Arc<umark_render_model::RenderDocument>
```

The crate must not hold or depend on:

- `DocumentBuffer` or `DocumentSnapshot`;
- `ParsedDocument`, Comrak, Tree-sitter, or a parser AST;
- Source Map, Workspace, document revision, or file path;
- a complete Markdown source string;
- filesystem or network APIs;
- WebView, WKWebView, or an HTML renderer; or
- Tokio or another async runtime.

`RenderNodeId` remains local to one accepted Render Document. Stale revision
ordering belongs to the future analysis/session coordinator, not Preview.

## Modules and public concepts

Step 9A uses the existing `umark-preview` module layout:

```text
crates/umark-preview/src/
├── lib.rs
├── preview.rs
├── virtualization.rs
├── heading_geometry.rs (private safe GPUI layout wrapper)
├── block_renderer.rs
├── inline_renderer.rs
├── code_renderer.rs
├── table_renderer.rs
├── image_renderer.rs
└── link_handler.rs
```

The public conceptual surface includes:

- `NativePreview`, `PreviewDocumentState`, and `PreviewEvent`;
- `PreviewViewport`, `PreviewVisibleRange`, and
  `PreviewLayoutPlanner`;
- `PreviewBlockEstimate`, `PreviewBlockMeasurement`,
  `PreviewLayoutCache`, and `PreviewScrollAnchor`;
- block/inline/code/table/image presentation values; and
- `PreviewLink` plus `PreviewLinkKind`.

The main integrator must reconcile this list with final Rustdoc after the
implementation stabilizes; it must not expose a parser, document-storage, or
filesystem type to make the API convenient.

## Virtualization and resource bounds

Top-level blocks use locked GPUI's real variable-height `ListState`. It
measures intrinsic heights, invalidates cached heights on width changes,
remeasures on typography changes, and retains a logical item/offset anchor.
Only visible items plus 480 px overdraw become GPUI elements. No estimate is
applied as a minimum height, and no `ScrollHandle`/spacer coordinate competes
with the native list.

Nested blocks recurse only inside their visible top-level owner. A safe custom
Element records exact heading bounds and schedules one post-layout refresh
after scroll, resize, theme, or reveal changes. Oversized compound fallbacks
are not recursively indexed; a reveal of their hidden nested heading returns
false so the upper layer can switch to Source.

The exported pure planner remains independently tested: its 2,048-entry
measurement cache, Fenwick prefix/lower-bound operations, width/theme
invalidation, and anchor correction do not drive native runtime scrolling.

Large-block behavior is fixed at:

| Content | Trigger | Presentation |
|---|---:|---|
| Paragraph | more than 1 MiB equivalent text | bounded excerpt plus `Large paragraph — view in Source` |
| Heading / quote / list | more than 1 MiB presentation data or 20,000 descendants | bounded excerpt plus `View in Source` |
| Code | more than 2 MiB or more than 20,000 lines | bounded window/excerpt plus `View in Source` |
| Table | more than 20,000 body rows or shared text/node budget exceeded | at most 32 columns, bounded cells, header plus 100 rows |

These are rendering-work bounds; they do not truncate `RenderDocument`.

## Semantic rendering summary

- All H1–H6 headings use shared Markdown typography and keep a revealable
  node identity without displaying Markdown markers.
- Paragraph inlines support text, nested emphasis/strong/strikethrough,
  inline code, link labels, image placeholders, explicit soft/hard breaks,
  and escaped raw inline values.
- Lists retain bullet/ordered start, nesting, tight/loose spacing, multi-block
  items, and noninteractive checked/unchecked task state.
- Quotes use semantic quote text/bar tokens and restrained structure.
- Code retains info/language label, whitespace, newlines, Unicode, and NUL;
  it is not executed and does not claim language grammar highlighting.
- Giant-code fallback does not clone the full literal during render and makes
  copy available only from Source; ordinary code retains native Copy.
- Tables retain headers, column alignment, empty cells, padding, restrained
  borders, and bounded horizontal overflow.
- Raw HTML is inert and escaped; front matter with `HiddenMetadata` is not
  shown; Mermaid/PlantUML and other unsupported extensions show a bounded,
  honest fallback instead of executing.
- Thematic breaks use a semantic light divider.

## Link, image, and event safety

Links are classified as HTTP(S), mail, in-document anchor, relative document,
relative resource, or unsupported. Preview emits `LinkActivated` and never
opens a browser. `javascript:`, `data:`, `file:`, custom, and unknown schemes
cannot be treated as safe external activation.

Images show alt text and a loading/failed semantic placeholder with bounded
width. Preview emits an image resource request and performs no file or network
I/O. The upper layer must resolve the destination relative to a real document
path in Step 9C or defer decoding to a later image lifecycle step.

Code copy and visible-heading changes are also explicit events. No event
carries a document buffer, Workspace, file content, parser AST, or GPUI View.

## Theme and accessibility

Preview styling consumes `UmarkTheme::markdown` and Markdown typography
tokens, converting them only at the GPUI renderer boundary. Umark Light and
Catppuccin Macchiato share the same semantic renderer; scattered product hex
colors are not part of the design.

The Step 9A accessibility scope is heading semantics, focusable links, a
readable Copy Code label, basic table semantics, raw fallback labels, image
alternative text, keyboard scrolling, and focus-preserving reveal. Complete
VoiceOver behavior remains unclaimed and requires manual validation.

## Verification record

| Check | Result |
|---|---|
| Official rustup Rust 1.97.1 / arm64 host | Passed; `rustc 1.97.1`, host `aarch64-apple-darwin` |
| GPUI locked revision / single source | Passed; GPUI `e0931d5a…`, component/base `5e5a1a30…` |
| Internal crate dependency graph | Passed |
| Locked Cargo metadata | Passed |
| `cargo tree -p umark-preview --locked` | Passed; direct dependencies are locked GPUI, `umark-render-model`, and `umark-theme` |
| `cargo check --workspace --locked` | Passed |
| `cargo fmt --all --check` | Passed after final Step 9A source and documentation changes |
| Workspace Clippy, all targets, `-D warnings` | Passed |
| `cargo test -p umark-preview --locked` | Passed: 28 tests, including a real GPUI Entity subscription for all four event families |
| `cargo test --workspace --locked` | Passed: 486 unit tests plus one doctest |
| Warning-denied `cargo doc -p umark-preview --no-deps --locked` | Passed |
| FFI Spike exact result | `F1`; staticlib arm64, Swift Probe arm64 / macOS / minos 14.0 |
| `git diff --check` after final documentation | Passed |

Use the required commands:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"

./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh

rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-preview --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-preview --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-preview --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```

The Preview-specific suite covers empty/Unicode/NUL semantics, every block and
inline class, link classification, image placeholders, real `cx.emit`
delivery of all four event families, first/middle/last visible ranges, pixel
overscan, variable measured heights, cache bounds, width/theme invalidation,
anchor preservation, reveal and missing reveal, 10 MiB many-block planning,
and all three giant-block fallbacks. GPUI's locked `test-support` feature is
enabled only as a development dependency for the Entity subscription test; it
does not change the production dependency boundary.

FFI acceptance remains exactly `F1`: the staticlib is arm64 and the Swift
Probe is arm64 with platform macOS and minos 14.0. Apple's `nm` still reports
the previously classified LLVM 22 metadata-reader incompatibility and
symbol-free standard-library members; the strict script classifies the known
diagnostics and verifies the exported ABI and final linked Probe.

## Known limits and next step

- Preview is read-only and is not connected to a real Workspace tab in Step
  9A.
- Step 9A does not own parse scheduling, revision acceptance, Source Map, or
  Outline.
- Links are classified/events only; application navigation is not performed.
- Images are placeholders/resource events only; Preview performs no I/O.
- Huge blocks use a bounded fallback instead of full layout.
- Native runtime height and scroll geometry come from one measured GPUI
  `ListState`; the pure estimated planner is intentionally separate.
- Code has no injected language grammar and raw HTML/diagrams are inert.
- Accessibility is a semantic/keyboard baseline, not complete VoiceOver
  acceptance.

After the independent Step 9A gate and commit, continue automatically to Step
9B: Document Analysis Session and Outline coordination. Do not skip directly
to Shell integration, and do not start Step 10 file editing, saving, watching,
or autosave work.

The protected user plan Markdown remains user-owned and must not be staged,
committed, modified, moved, or deleted.
