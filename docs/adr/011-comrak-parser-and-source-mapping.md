# ADR 011: Comrak Parser Adapter and Typed Source Mapping

## Status

Accepted on 2026-08-21 by Step 5B. The complete verification record is in
`docs/STEP_5B_HANDOFF.md`; resolve the immutable completion commit with
`git log -1 --format=%H -- docs/STEP_5B_HANDOFF.md`.

## Context

Umark needs one CommonMark/GFM interpretation for Preview, Quick Look,
exporters, outline navigation, and the future Rich Editor. The semantic render
tree alone is intentionally free of source geometry, while source editing
requires exact UTF-8 spans and original delimiter markers. The parser must
therefore join an immutable document snapshot to both the renderer-neutral
model and an editor-oriented source description without leaking its own arena
or position types.

Comrak source positions use parser-specific one-based line/column values and
inclusive ends. Umark's document core instead defines typed, zero-based,
half-open UTF-8 spans and treats LF, CRLF, and lone CR as line endings. A naive
column copy, Unicode-scalar interpretation, or silent rounding inside a
multibyte character would make edits unsafe. Marker reconstruction from
decoded semantic text would also lose escapes, entity spellings, delimiter
lengths, and original list punctuation.

## Decision

### Comrak 0.54.0 with no default features

The Workspace pins `comrak` exactly at `0.54.0` with
`default-features = false`. This version implements the required CommonMark
0.31.2 and selected GFM behavior on the project's rustup-managed Rust 1.97.1
toolchain. Exact pinning makes parser semantics, source positions, dependency
features, and licenses auditable.

Default features are disabled so Umark acquires the parsing library, not its
CLI, syntax-highlighting, native regular-expression, platform-directory, or
other unrelated surfaces. The accepted dependency tree must not contain
Comrak CLI, Clap, Syntect, Oniguruma, XDG integration, an async runtime, GPUI,
or AppKit. `umark-markdown` directly uses only Comrak, `thiserror`,
`umark-document`, and `umark-render-model`.

### Explicit dialect policy

Every parse constructs a private Comrak options value from owned
`MarkdownOptions`. Public APIs never expose Comrak options.

Defaults enable GFM tables, task lists, strikethrough, autolinks, and tag
filtering; an exact `---` front-matter delimiter; and escaped-character spans.
They explicitly keep byte source columns, smart punctuation, relaxed
autolinks, relaxed task lists, and task lists in tables off. Math, footnotes,
inline footnotes, WikiLinks, alerts, description lists, multiline block
quotes, superscript, subscript, underline, highlight, insert, spoiler,
shortcodes, block directives, attributes, HEEx, and CJK-friendly emphasis are
not enabled.

### Arena-local parse and owned conversion

`parse_snapshot` is the production boundary. It receives an immutable
committed `DocumentSnapshot`, materializes its text once for a background
whole-document parse, creates Comrak's arena locally, and converts the tree
recursively into owned Umark values before returning. The materialized source
and arena are dropped at the end of the synchronous call.

No `Arena`, AST node, `NodeValue`, `RefCell`, parser source-position or options
type, arena lifetime, Ropey value, or source borrow crosses the public API.
`ParsedDocument` and all of its components are `Send + Sync`.

### Byte columns and inclusive-to-half-open conversion

Comrak remains configured with `sourcepos_chars = false`; columns therefore
refer to UTF-8 bytes. Its one-based start `(line, column)` becomes:

```text
DocumentSnapshot::line_start_utf8(LineIndex(line - 1)) + (column - 1)
```

Its one-based inclusive end becomes:

```text
DocumentSnapshot::line_start_utf8(LineIndex(line - 1)) + column
```

Comrak 0.54 additionally emits a container-only end sentinel on a later line
at column zero. That form is already exclusive and maps exactly to the later
line's start. Umark accepts it only when the end line strictly follows the
start line; it rejects every zero start coordinate and every same/earlier-line
zero end. A regression test locks the observed list/code-container cases so a
future Comrak change cannot silently reinterpret the exception.

The result is Umark's half-open `[start, end)` `SourceSpan`. The adapter uses
snapshot line APIs rather than scanning another complete text string. Both
endpoints are round-tripped through the snapshot's exact UTF-8 conversion, and
line-local/document bounds are checked. CRLF uses one document line break but
retains both physical bytes in spans. Invalid, reversed, overflowing, or
mid-scalar positions are never rounded and never panic.

A fatal mapping inconsistency returns an error when no safe aggregate can be
formed. A local limitation that can preserve a complete result emits a stable
diagnostic and downgrades the relevant node to `ReadOnlyStructured` or
`RawFallback`.

### SourceMap remains separate from Render Model

`umark-render-model` remains a zero-dependency semantic leaf. A separate owned
`SourceMap` in `umark-markdown` associates its IDs with typed
`umark_document::SourceSpan` values and parent/child/query indexes. Renderers
can consume the semantic tree alone; editor consumers receive the parsed
aggregate. No naked range or parser position is added to the render model.

### Snapshot-local IDs

One checked allocator starts at one for each parse and supplies every block,
inline, list item, table row, and table cell. The semantic tree, parsed trees,
source map, marker map, and outline share those IDs. Zero and overflow are
errors. IDs are not spans and make no cross-revision stability promise;
future reconciliation owns persistent editor identity.

### Conservative MarkerMap

Markers are obtained only from validated original snapshot slices. The parser
adapter does not infer a delimiter from decoded semantic content. Nested and
escaped emphasis, varying backtick/fence lengths, optional closers, list
punctuation, and other ambiguous constructs must be proven uniquely inside an
already validated owner span.

When a marker cannot be found unambiguously, Umark omits it, emits a stable
marker diagnostic, and downgrades editability. It does not guess merely to
preserve a lossless-editable label. `MarkerMap` describes source; it never
mutates it.

### Raw HTML, front matter, and unsupported syntax

HTML block/inline source is retained exactly as inert raw content. It is not
executed or parsed as an HTML document. Exact `---` front matter is retained
as hidden-metadata raw source and is not interpreted as YAML.

Fenced blocks with first info token `mermaid`, `plantuml`, or `puml` are
unsupported raw blocks, with the complete fence preserved and no diagram
execution. Other disabled extensions become raw only when their complete
syntax span can be recognized safely. A bare `$`, `[[`, or `:::` is
insufficient; uncertain input keeps ordinary CommonMark semantics and may
produce a diagnostic.

## Consequences

- Preview, Quick Look, exporters, outline navigation, and future editor logic
  share one semantic parse without sharing Comrak types.
- Rich Editor work can query exact typed source geometry and raw markers while
  the renderer leaf remains independent of `umark-document`.
- Parsing performs one intentional O(n) source allocation and an owned tree
  conversion; Step 5B does not claim incremental parsing.
- Exact UTF-8 validation and conservative marker extraction may downgrade
  nodes instead of presenting unsafe editability.
- Raw and unsupported source remains observable and round-trippable, but no
  parser or render adapter executes it.
- Snapshot-local IDs require later cross-revision reconciliation rather than
  accidental identity by span.
- The synchronous parser is compatible with Step 5C's executor-neutral worker
  jobs because no arena lifetime or mutable document state escapes.

## Rejected alternatives

- Returning Comrak's AST or retaining its arena was rejected because it leaks
  implementation lifetimes, interior mutability, and non-owned parser state.
- Enabling Comrak defaults was rejected because CLI and unrelated feature
  dependencies would expand application, Quick Look, and FFI linkage.
- Interpreting source columns as Unicode character positions was rejected
  because configured Comrak positions are UTF-8 byte columns.
- Copying inclusive Comrak values directly into `SourceSpan` was rejected
  because Umark ranges are half-open and would truncate or overrun nodes.
- Scanning a second full materialized document for line starts was rejected
  because `DocumentSnapshot` already owns authoritative, typed line mapping.
- Adding spans to `umark-render-model` was rejected because it would couple all
  renderers to the document storage model.
- Reconstructing delimiters from semantic strings was rejected because it
  cannot distinguish escapes, entities, nesting, or source delimiter lengths.
- Treating ambiguous syntax as lossless editable was rejected because an
  incorrect source mutation is worse than an explicit read-only/raw downgrade.
- Making node IDs stable by hashing spans was rejected because spans change and
  repeated syntax collides across revisions.
- Parsing HTML, YAML, math, WikiLinks, or diagrams in this step was rejected as
  both out of scope and an execution/safety policy violation.

## Comrak upgrade procedure

1. Select and pin one exact stable version; do not enable default features.
2. Audit the resolved Cargo features, licenses, minimum Rust version, and tree
   for CLI, Clap, Syntect, Oniguruma, XDG, async, GPUI, or AppKit additions.
3. Confirm the stated CommonMark version and every explicitly enabled/disabled
   option; never inherit a new default silently.
4. Reverify one-based byte columns, inclusive ends, and the narrowly accepted
   later-line zero-column container sentinel directly against ASCII, Chinese,
   Emoji, combining text, LF, CRLF, lone CR, mixed
   endings, soft/hard breaks, and cross-line nodes.
5. Reverify exact markers for headings, nested/escaped emphasis, links/images,
   varying inline-code/fence lengths, lists/tasks, block quotes, thematic
   breaks, and tables, including safe downgrade paths.
6. Reverify semantic conversion, global node-ID uniqueness, source-parent
   containment, duplicate heading anchors, outline jumps, raw HTML, front
   matter, unsupported fences, and arena destruction before return.
7. Run dynamic 1 MiB and 10 MiB parse/outline correctness tests without timing
   thresholds and verify snapshots are unchanged.
8. Run Workspace check/fmt/clippy/tests/rustdoc, exact crate-graph and GPUI-pin
   gates, then rebuild the arm64 macOS 14 Rust/Swift FFI probe and require F1.
9. Update the dependency source of truth, third-party notices, syntax support,
   this ADR, and the step handoff in the same independent commit.
