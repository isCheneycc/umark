# Markdown Core and Typed Source Mapping

`umark-markdown` is the synchronous adapter between an immutable committed
`DocumentSnapshot` and Umark's owned Markdown results. It parses CommonMark
0.31.2 plus the explicitly enabled GFM subset, copies all useful state out of
Comrak's arena, and returns a `ParsedDocument` that can safely cross worker
thread boundaries.

The crate does not edit a `DocumentBuffer`, schedule work, read files, render
HTML, or expose Comrak. Step 5C owns scheduling and stale-result rejection;
future Rich Editor work owns source mutations.

## Parse contract

The production entry point is:

```rust
pub fn parse_snapshot(
    snapshot: &DocumentSnapshot,
    options: &MarkdownOptions,
) -> Result<ParsedDocument, MarkdownError>;
```

Callers obtain the argument with `DocumentBuffer::committed_snapshot()`. That
gate rejects active IME composition, so parse jobs never observe provisional
composition text. Parsing records the snapshot's `DocumentRevision` and does
not mutate the snapshot, its originating buffer, save state, or filesystem.

`parse_snapshot` deliberately materializes the snapshot exactly once. This is
an O(n) allocation at the background parse boundary, not an API for the
keystroke, layout, or render path. Comrak borrows that one `String` while its
arena exists. Conversion then copies semantic strings, raw source slices,
typed spans, markers, and diagnostics into owned Umark values. The source
string and arena are dropped before the function returns.

The returned aggregate contains the source revision, renderer-neutral
`RenderDocument`, `BlockTree`, `SourceMap`, `MarkerMap`, `Outline`, and
diagnostics. It is `Send + Sync`; it contains no arena node, `RefCell`, parser
lifetime, Ropey type, or borrowed source text.

## Options and dialect

`MarkdownOptions` is an owned, comparable, `Send + Sync` Umark policy. A fresh
private Comrak options value is built for every parse. Comrak options are never
part of the public API.

The default dialect is CommonMark 0.31.2 with these GFM features enabled:

- tables;
- task lists;
- strikethrough;
- autolinks; and
- tag filtering.

Front matter uses the exact `---` delimiter and escaped-character source spans
are enabled. Byte-column source positions are mandatory:

```text
sourcepos_chars = false
smart punctuation = false
relaxed autolinks = false
relaxed task lists = false
task lists in tables = false
```

Math, footnotes, inline footnotes, WikiLinks, alerts, description lists,
multiline block quotes, superscript, subscript, underline, highlight, insert,
spoiler, shortcodes, block directives, and CJK-friendly emphasis remain off.
See [`MARKDOWN_SUPPORT.md`](MARKDOWN_SUPPORT.md) for the complete support and
fallback policy.

## One snapshot-local identity namespace

Each parse creates one checked ID allocator beginning at one. It allocates
every block, inline, list item, table row, and table cell from the same
namespace. Zero is invalid and exhaustion is an error; allocation never wraps.

`RenderDocument`, `BlockTree`, `SourceMap`, `MarkerMap`, and `Outline` refer to
the same `RenderNodeId` values. IDs are unique only inside one
`ParsedDocument`. They are neither derived from a source span nor stable across
document revisions. Cross-revision reconciliation belongs to later Rich
Editor work.

## Source-position conversion

Comrak is configured with byte columns. Its source positions use one-based
line and column values and an inclusive end column. Umark uses zero-based,
half-open UTF-8 byte spans. The private adapter converts them as follows:

```text
start = line_start(start_line - 1) + (start_column - 1)
end   = line_start(end_line - 1)   + end_column
span  = [start, end)
```

The second formula advances beyond Comrak's inclusive final byte. Conversion
uses `DocumentSnapshot::line_start_utf8` and line/span APIs; it does not scan a
second full text string to discover line starts. Both endpoints are validated
through the snapshot's exact UTF-8 boundary conversion, so the adapter rejects
an endpoint inside a Chinese character, Emoji, combining sequence encoding,
or any other multibyte scalar. One-past-the-document-end is accepted only when
it is a real document boundary.

Marker extraction that needs the final character's line never subtracts one
raw byte from a half-open span. It asks
`DocumentSnapshot::previous_utf8_boundary`, which converts the exact end byte
to a character index, moves by one character, and converts back to UTF-8. This
keeps block-quote markers valid when a line ends in Chinese, Emoji, Japanese,
Korean, or a combining mark under LF and CRLF.

Comrak 0.54 also emits a documented-by-test container sentinel whose end is a
later line at column zero (for example `1:1-3:0` for a list ending immediately
before line three). Umark accepts that one shape only when the end line strictly
advances and maps it to the already-half-open start of that later line. A zero
start coordinate, a zero end on the same/earlier line, or any other zero-column
shape is rejected. This exception is source-tested rather than treated as a
general relaxation of Comrak's one-based inclusive coordinates.

Line mapping follows the document core's Markdown line semantics. LF, CRLF,
and a lone CR are line endings, and CRLF is one break. `line_span` includes the
physical terminator, which lets inclusive Comrak end columns map to exact
half-open source bytes without line-ending normalization. Mixed endings and a
final empty line use the snapshot's established line-count rules.

An invalid line, zero start/non-advancing zero end, overflowing column,
out-of-bounds endpoint, reversed range, or non-UTF-8 boundary never panics and
is never rounded. If a complete
safe aggregate cannot be established, parsing returns `MarkdownError`.
Otherwise a node whose exact editable geometry is unavailable receives a
stable diagnostic and is downgraded to `ReadOnlyStructured` or `RawFallback`.

## Owned block and inline trees

`BlockTree` preserves the structural parse result needed by the Rich Editor.
Each `ParsedBlock` records its ID, kind, complete source span, optional content
span, editability, child blocks, and inline children. It covers paragraphs,
headings, block quotes, lists and items, code blocks, tables, thematic breaks,
front matter, and raw fallbacks.

`ParsedInline` similarly records ID, kind, span, editability, and child
inlines for text, emphasis, strong, strikethrough, inline code, links, images,
soft/hard breaks, and raw inline content.

Editability is an explicit safety statement:

- `LosslessEditable` means the semantic node, full span, content range, and
  required raw markers were mapped without guessing;
- `ReadOnlyStructured` preserves reliable structure but does not promise a
  lossless source rewrite; and
- `RawFallback` preserves exact source for syntax Umark does not structurally
  edit.

A missing or ambiguous marker prevents `LosslessEditable`. Consumers must not
infer stronger editability from the node kind alone.

## SourceMap

`SourceMap` is the owned join between snapshot-local semantic IDs and typed
`umark_document::SourceSpan` values. Keeping it separate lets Preview, Quick
Look, and exporters consume the zero-dependency render model without acquiring
the document storage implementation.

It supports span, parent, children, containing-node, deepest-node, and
top-level-block queries. Entries are indexed once during conversion; queries
do not materialize Markdown text. Nested spans may overlap, but every child
span must be contained by its parent and an ID cannot acquire conflicting
spans. Violations are observable diagnostics and cannot silently replace an
earlier mapping.

## MarkerMap

`MarkerMap` contains only marker spans proven from original snapshot bytes.
It can record heading prefixes/closing sequences/setext underlines, emphasis,
strong, strikethrough, inline-code delimiters, link label and destination
delimiters, image bang, list and task markers, block-quote markers, code fence
open/info/close sections, thematic breaks, and table delimiter rows.

The adapter inspects source slices inside already validated node spans. It
does not reconstruct punctuation from decoded semantic text. Escapes, nested
emphasis, varying backtick/fence lengths, optional closing markers, and
ambiguous delimiters are therefore handled conservatively. If a unique source
marker cannot be demonstrated, the marker is omitted, a stable
`MarkerNotFound` or `AmbiguousMarker` diagnostic is emitted, and the owning
node's editability is downgraded. `MarkerMap` is read-only metadata; it never
changes the document.

## Semantic render conversion

The semantic model and editor trees are produced during the same arena walk
and share IDs. Text contains Comrak's decoded semantic value, while source and
marker maps continue to point at the original escaped/entity bytes. Lists,
tasks, tables, code, quotes, links, images, and breaks retain their owned
structure.

One anchorizer instance handles all headings in a parse. It derives an anchor
from heading plain text and adds deterministic suffixes for duplicates.
Unicode titles remain valid owned titles. `Outline` is then built from H1–H6
nodes without reparsing: it retains heading ID, level, title, anchor, span, and
hierarchy, including deliberate level jumps such as H1 to H3.

## Raw and unsupported syntax

Raw content is inert and exact:

- HTML blocks/inlines keep their validated original source slice and are not
  executed or parsed as an HTML DOM;
- `---` front matter keeps the complete source, is tagged as hidden metadata,
  and is not parsed as YAML;
- fenced blocks whose first info token is `mermaid`, `plantuml`, or `puml`
  become unsupported raw blocks and preserve the whole fence; and
- other disabled extensions become raw fallbacks only when their complete
  syntax range can be recognized safely.

Ordinary `$`, `[[`, or `:::` text is not enough to reclassify a paragraph.
When recognition is uncertain, CommonMark semantics win and an optional
diagnostic may explain the unsupported construct. Parsing never rewrites the
source snapshot.

## Diagnostics and failure boundary

Diagnostics have a stable code, severity, message, optional typed span, and
optional node ID. Stable codes cover invalid source positions, UTF-8 boundary
mismatches, children outside parents, missing or ambiguous markers,
unsupported syntax, raw fallback, node-ID exhaustion, and internal invariant
failures.

Recoverable geometry or feature limitations return a complete
`ParsedDocument` with diagnostics. `Err` is reserved for conditions where a
safe and internally consistent owned result cannot be produced. Neither path
swallows the underlying reason.

## Performance and lifecycle

Parsing is a whole-snapshot operation in Step 5B. It performs one deliberate
full source allocation and creates one owned result; it does not claim
incremental parsing. Dynamic 1 MiB and 10 MiB correctness tests exercise parse,
source mapping, outline construction, ownership, and snapshot immutability
without machine-sensitive time thresholds. Step 5C may run this synchronous
operation on a worker, but this crate does not create a thread or depend on an
async runtime.

Any Comrak upgrade must revalidate byte-column and inclusive-end semantics,
CRLF conversion, marker extraction, raw preservation, ownership, dependency
features, 1/10 MiB cases, the internal crate graph, and Rust/Swift FFI F1.
