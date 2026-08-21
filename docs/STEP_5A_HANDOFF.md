# Step 5A Handoff: Renderer-neutral Render Model

## Status

Step 5A is accepted. The complete locked quality gate passed on 2026-08-21.

- Baseline SHA: `c2013872c38ce40d30b1977295ebc6fb59e8be25`.
- Baseline subject: `feat(document): add safe file IO and recovery primitives`.
- Planned completion subject:
  `feat(render-model): define renderer-neutral document model`.
- Resolve the completion SHA from a checkout containing this document with:

  ```bash
  git log -1 --format=%H -- docs/STEP_5A_HANDOFF.md
  ```

The path lookup is used because a commit cannot embed its own final SHA.

## Dependency and boundary result

`umark-render-model` still has zero normal, build, dev, third-party, and
internal Umark dependencies. It declares `#![forbid(unsafe_code)]` and contains
no Comrak, Ropey, GPUI, AppKit, Swift, filesystem, document revision, editor
state, or source-position type. `Cargo.lock` is unchanged by Step 5A.

All semantic values are owned. `RenderDocument`, `RenderBlock`, and
`RenderInline` are compile-time verified as `Send + Sync + 'static`.

## Public model

The crate publicly exposes:

- `RenderNodeId`, `RenderDocument`, `RenderDocumentMetadata`, and
  `RenderModelError`;
- `RenderBlock`, `RenderBlockKind`, paragraph, H1–H6 heading, block quote,
  bullet/ordered/task list, raw block, and supporting enum/struct types;
- `CodeBlock` with literal, full info string, derived language, fenced, and
  closed state;
- `TableBlock`, rows, cells, alignments, and `TableValidationError`;
- `RenderInline`, `RenderInlineKind`, links, images, emphasis, strong,
  strikethrough, inline code, breaks, and raw inline types; and
- explicit `PlainTextOptions`, `BreakText`, and `RawTextPolicy`.

The semantic tree covers paragraphs, headings, block quotes, nested lists,
tasks, code, tables, thematic breaks, raw/front-matter fallbacks, text,
formatting, links, images, and breaks. Unicode, combining sequences, Emoji,
NUL, literal code, and raw source remain owned and exact.

## Identity, validation, and text extraction

`RenderNodeId::try_new` rejects zero. IDs are snapshot-local and use one
document-wide namespace across blocks, inlines, list items, table rows, and
table cells. `RenderDocument::validate` rejects duplicate IDs, duplicate
heading anchors, non-rectangular or empty tables, ordered starts above the
CommonMark nine-digit maximum, and inconsistent code info/language state.
CommonMark-valid ordered start zero is retained.

`RenderInline::append_plain_text`, `RenderBlock::plain_text`,
`HeadingBlock::plain_text`, and `RenderDocument::first_heading_text` never
trim, normalize, append a URL, or execute raw source. Callers must explicitly
select space/newline break handling and include/omit raw handling.

Render Model has no source spans. Step 5B's `SourceMap` will join the same
snapshot-local IDs to typed `umark_document::SourceSpan` values without
introducing a reverse dependency.

## Verification record

- `STEP_5A_RENDER_MODEL_TEST_RESULT: PASSED (13 passed, 0 failed)`
- `STEP_5A_RENDER_MODEL_TEST_COUNT: 13`
- `STEP_5A_WORKSPACE_TEST_RESULT: PASSED (169 passed, 0 failed: 96 document + 17 FFI + 43 source-editor + 13 render-model)`
- `STEP_5A_RUSTDOC_RESULT: PASSED (-D warnings)`
- `STEP_5A_FFI_RESULT: F1`
- `cargo tree -p umark-render-model --locked`: crate itself only.
- GPUI and gpui-component revisions: unchanged.
- Exact 15-package internal dependency graph: passed.
- Every command in the validation list returned exit code `0`.
- Static library architecture: `arm64`.
- Swift Probe architecture/platform/minos: `arm64`, `macOS`, `14.0`.

The test suite covers empty and owned temporary-source documents, paragraphs,
H1–H6, nested inline formatting, inline code, links, images, explicit break
handling, bullet/ordered/task/nested lists, block quotes, fenced/indented and
unclosed code, tables, raw HTML/front matter/unsupported fallbacks, CJK,
Emoji, combining text, NUL, invalid IDs/anchors/list starts/code state/table
widths, nested duplicate identities, plain-text extraction, and Send/Sync.

## Verification commands

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"

rustup run 1.97.1 rustc --version --verbose
rustup run 1.97.1 cargo --version
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh
rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-render-model --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-render-model --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-render-model --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```

## Known limitations and next step

Step 5A deliberately does not parse Markdown, retain source spans or raw
markers, generate heading anchors, reconcile nodes across revisions, sanitize
or execute raw content, open URLs, load images, style output, or schedule
work. It implements no parser, source map, marker map, outline, diagnostics,
incremental parsing, editor, Preview, Quick Look, or export renderer.

After the independent Step 5A commit, proceed to **Step 5B: Markdown Core,
SourceMap, MarkerMap, and Outline**. Step 5B must allocate all semantic IDs
from one namespace, return only owned Umark types, keep Comrak private, and
preserve this crate's zero-dependency boundary.
