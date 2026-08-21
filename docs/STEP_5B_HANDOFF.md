# Step 5B Handoff: Markdown Core, Source Maps, and Outline

## Status

Step 5B is accepted. The complete release-sensitive quality gate passed on
2026-08-21 before the independent Step 5B commit was created.

- Baseline SHA: `eb1721576dca916721727a07e4aa36da21694213`.
- Baseline subject: `feat(render-model): define renderer-neutral document model`.
- Planned completion subject:
  `feat(markdown): add CommonMark GFM parser and source maps`.
- After the independent commit exists, resolve its SHA from a checkout
  containing this document with:

  ```bash
  git log -1 --format=%H -- docs/STEP_5B_HANDOFF.md
  ```

A commit cannot embed its own final ID, so the path lookup is the normative
completion-SHA mechanism.

## Dependency and parser boundary

The Workspace pins `comrak = 0.54.0` exactly with default features disabled.
`umark-markdown` directly depends on Comrak, `thiserror = 2.0.20`,
`umark-document`, and the zero-dependency `umark-render-model`. It declares
`#![forbid(unsafe_code)]`.

The accepted dependency tree contains no Comrak CLI, Clap, Syntect,
Oniguruma, XDG integration, Emoji shortcode feature, HEEx/attributes feature,
async runtime, GPUI, or AppKit. The resolved Comrak feature set is empty; its
normal/build tree is limited to the parser's small utility dependencies and
generated entity tables. The exact 15-package Umark dependency graph remains
unchanged.

Comrak exists only inside the private synchronous parser adapter. No arena,
AST node, `NodeValue`, `RefCell`, parser source-position/options value, source
borrow, or arena lifetime appears in public Umark types. The one materialized
source `String` and Comrak arena are destroyed before `parse_snapshot` returns.

## Public result and options

The production entry point parses a committed immutable `DocumentSnapshot`
with owned `MarkdownOptions` and returns an owned `ParsedDocument` containing:

- the exact `DocumentRevision`;
- renderer-neutral `RenderDocument`;
- owned `BlockTree` / inline nodes;
- typed `SourceMap`;
- conservative `MarkerMap`;
- hierarchical `Outline`; and
- stable-code `MarkdownDiagnostic` values.

`ParsedDocument` is required to be `Send + Sync`. Parsing does not mutate the
snapshot or buffer, create a save point, use the filesystem, or retain Ropey.
It materializes the snapshot exactly once at the documented background parse
boundary.

Default options select CommonMark 0.31.2 plus GFM tables, tasks,
strikethrough, autolinks, and tag filtering. Exact `---` front matter and
escaped-character spans are enabled. Byte source positions, no smart
punctuation, no relaxed autolink/task syntax, and no task lists in tables are
explicit. Math, footnotes, WikiLinks, alerts, description lists, multiline
quotes, superscript/subscript, underline/highlight/insert/spoiler, shortcodes,
block directives, and CJK-friendly emphasis remain off.

## Identity and source conversion

One checked snapshot-local allocator begins at ID one and serves blocks,
inlines, list items, table rows, and table cells. Render, parsed, source-map,
marker-map, and outline values share that namespace. IDs are not source spans
and are not promised stable across revisions; zero and overflow fail.

Comrak is fixed to UTF-8 byte columns. Its one-based inclusive source position
is converted to Umark's zero-based half-open span using
`DocumentSnapshot::line_start_utf8`, line spans, and exact UTF-8 boundary
roundtrips:

```text
start = line_start(start_line - 1) + (start_column - 1)
end   = line_start(end_line - 1)   + end_column
```

Comrak 0.54 also uses a later-line, column-zero end sentinel for some block
containers. That exact shape maps to the already-exclusive later line start
only when the line strictly advances; all zero starts and non-advancing zero
ends fail. A dedicated test locks this observed behavior.

CRLF remains one line break while spans cover its two source bytes. Conversion
does not scan another materialized document, normalize endings, round an
endpoint inside a scalar, or panic. A safely recoverable local limitation
emits a diagnostic and downgrades editability; failure to form a complete,
consistent aggregate returns a typed error.

## SourceMap, MarkerMap, raw content, and outline

`SourceMap` stores typed `SourceSpan` values separately from the renderer
model and supports node-span, parent/children, containing/deepest-node, and
top-level-block queries without materializing text. Parent containment and
single-span-per-ID invariants are checked.

`MarkerMap` may retain exact source spans for headings, emphasis/strong/strike,
inline code, links/images, lists/tasks, block quotes, code fences, thematic
breaks, and table delimiter rows. Markers come from original validated
snapshot bytes, never decoded semantic strings. Missing or ambiguous markers
are omitted with a stable diagnostic and `ReadOnlyStructured`/`RawFallback`
downgrade; no punctuation is guessed and the map never edits the document.

HTML and exact front matter remain inert exact raw slices. Front matter is
hidden metadata and is not parsed as YAML. `mermaid`, `plantuml`, and `puml`
fences become unsupported raw blocks and preserve the complete fence. Other
disabled constructs become raw only when their complete range can be proven;
ordinary `$`, `[[`, and `:::` remain CommonMark text when uncertain.

One parse-wide anchorizer gives duplicate headings unique anchors. Outline
items reuse heading IDs, titles, anchors, levels, and typed spans and form a
tree without reparsing, including H1-to-H3 jumps and Unicode titles.

## Test and fixture coverage

The required committed fixtures cover CommonMark, GFM, CJK, Emoji, raw HTML,
front matter, unsupported fenced syntax, tables, markers, and line endings.
Large inputs are generated during tests; no 1 MiB or 10 MiB fixture is checked
in.

Observed acceptance results:

- `cargo test -p umark-markdown --locked`: 36 passed, 0 failed.
- Workspace tests: 205 passed, 0 failed (96 document, 17 FFI, 43 source
  editor, 13 render model, and 36 Markdown).
- Rustdoc with warnings denied: passed.
- Dynamic 1 MiB parse: passed.
- Dynamic 10 MiB parse, middle source conversion, and outline: passed.
- `ParsedDocument: Send + Sync`: compile-time assertion passed.
- Snapshot immutability: passed; parsing did not change text or revision.
- Arena ownership: passed; all returned state is owned and the local Comrak
  arena is destroyed before return.
- UTF-8/LF/CRLF/CR/mixed source mapping: passed. CRLF remains one logical line
  and mapped spans include both physical bytes; the narrowly classified
  later-line column-zero sentinel regression also passed.
- Missing/ambiguous marker downgrade: passed with stable diagnostics and
  read-only/raw editability, without guessed punctuation.
- GPUI revision check: passed with both locked revisions unchanged.
- Internal crate graph: exact 15-package graph passed.
- FFI regression: exactly `F1`.
- FFI artifacts: Rust static library arm64; Swift Probe arm64, platform macOS,
  `minos 14.0`.

The suite must exercise paragraphs and both heading forms; nested emphasis,
strong, strike, inline-code delimiter lengths, links/images, escapes and
entities; bullet/ordered/task/nested lists; block quotes; fenced, indented, and
unclosed code; table alignment; thematic breaks; raw HTML, front matter, and
Mermaid fallback; Chinese/Emoji/combining spans; LF/CRLF/CR/mixed line endings;
outline jumps and duplicate anchors; SourceMap/MarkerMap queries; invalid-map
downgrade; `ParsedDocument: Send + Sync`; dynamic 1/10 MiB parses and outline;
snapshot immutability; and destruction of Comrak state before return.

## Verification commands

Run with the release-sensitive environment and record every real exit code:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"

git status --short
git rev-parse HEAD
rustup run 1.97.1 rustc --version --verbose
rustup run 1.97.1 cargo --version
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh
rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-markdown --locked
rustup run 1.97.1 cargo tree -p umark-ffi --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-markdown --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-markdown --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```

The final FFI result must remain `F1`, with an arm64 static library and Swift
Probe targeting macOS `minos 14.0`. No FFI ABI or render-model dependency
boundary may change.

## Known limitations and next step

Step 5B is a whole-snapshot synchronous parser. It deliberately does not
implement incremental parsing, executor scheduling, stale completion
rejection, document editing, cross-revision node reconciliation, HTML/diagram
execution, YAML parsing, output rendering, Preview, Quick Look, export, or Rich
Editor UI.

The accepted next step is **Step 5C: revision-aware Parse Service**. It must
wrap this committed-snapshot entry point without exposing Comrak, accepting
`DocumentBuffer`, retaining a full source string, or introducing an executor
dependency into the parser core.
