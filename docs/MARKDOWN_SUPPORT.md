# Markdown Syntax Support

This document records the Step 5B parsing policy. “Editable” means Umark can
prove complete typed source geometry and required marker spans; it does not
mean that a public mutation API is available in this step. The original
`DocumentSnapshot` remains the sole source of truth in every category.

## Support levels

- **Lossless editable** — semantic structure, exact UTF-8 span, and required
  source markers are available without guessing.
- **Read-only structured** — semantic structure is available, but source
  reconstruction is not promised.
- **Raw fallback** — the complete validated source slice is retained as inert
  raw content.
- **CommonMark text** — a disabled or uncertain extension is interpreted by
  ordinary CommonMark rules rather than guessed.
- **Disabled** — the Comrak extension is not enabled.

An individual node may be downgraded from the normal level when its source
position or marker is missing or ambiguous. The diagnostic explains the
reason; Umark never fabricates a marker to keep a node editable.

## CommonMark and enabled GFM syntax

| Syntax | Default parse policy | Source/edit policy | Notes |
|---|---|---|---|
| Paragraph and text | CommonMark semantic node | Lossless editable when spans validate | Entities and escapes display decoded text; maps retain original bytes. |
| ATX heading H1–H6 | Semantic heading | Lossless editable when prefix/optional closing sequence are proven | One parse-wide anchorizer makes duplicate anchors unique. |
| Setext heading | Semantic heading | Lossless editable when underline is proven | Underline span remains a marker. |
| Emphasis and strong | Semantic inline | Lossless editable when both delimiters are uniquely proven | Nested and escaped delimiters are checked from source bytes. |
| GFM strikethrough | Enabled | Lossless editable when both delimiters are uniquely proven | Ambiguity downgrades the owner. |
| Inline code | Semantic inline | Lossless editable when matching delimiter lengths are proven | Interior semantic text and original backticks remain separate. |
| Link | Semantic link | Lossless editable when label/destination markers are proven | Umark does not open or validate the destination here. |
| Image | Semantic image | Lossless editable when bang, label, and destination markers are proven | Umark does not load the image here. |
| Soft/hard break | Semantic inline | Exact source span when available | CRLF is one physical line break. |
| Bullet list/item | Semantic structure | Lossless editable when the list marker is proven | Original `-`, `+`, or `*` lives only in `MarkerMap`. |
| Ordered list/item | Semantic structure | Lossless editable when the source marker is proven | Semantic start is retained; original punctuation remains a marker. |
| GFM task list | Enabled | Lossless editable when list marker and checkbox are proven | Relaxed task-list syntax and task lists in tables are off. |
| Nested list | Semantic hierarchy | Per-node editability | All items share the parse-wide node-ID namespace. |
| Block quote | Semantic structure | Lossless editable only where quote markers are proven | Each marker is sourced from snapshot bytes. |
| Fenced code | Semantic code | Lossless editable when open/info/optional close spans are proven | Full info text, first language token, fenced state, and closed state are retained. |
| Indented code | Semantic code | Structured source span | No synthetic fence markers are created. |
| Unclosed fence | Semantic code with `closed = false` | Conservative structured/editable result based on proven opening marker | A closing marker is never invented. |
| GFM table | Enabled | Read-only structured | Alignment and rectangular cells are preserved; delimiter row is mapped when proven. |
| Thematic break | Semantic block | Lossless editable when exact marker span is proven | Original marker bytes remain in `MarkerMap`. |
| GFM autolink | Enabled | Structured semantic link | Relaxed autolinks are off. |
| Raw HTML block/inline | Comrak HTML node | Raw fallback | Exact source is inert; it is neither executed nor parsed internally. |
| GFM tag filter | Enabled | Semantic/raw policy follows the containing HTML node | Rendering policy remains downstream. |
| `---` front matter | Enabled by exact delimiter | Raw fallback, hidden metadata | Full source is retained; YAML is not parsed. |

## Recognized unsupported fenced content

The first whitespace-delimited fence info token is compared exactly after the
normal fence parse. `mermaid`, `plantuml`, and `puml` are retained as
`UnsupportedExtension` raw blocks. The complete fenced source is preserved;
no diagram engine runs and no executable representation is created.

## Disabled extensions

These Comrak extensions are off by default and are not exposed as toggles to
Comrak's public options:

| Extension | Step 5B behavior |
|---|---|
| Math | Disabled; preserve CommonMark meaning unless a complete raw range is safely recognized. |
| Footnotes / inline footnotes | Disabled; preserve CommonMark meaning. |
| WikiLinks | Disabled; ordinary `[[` text alone is never promoted to raw syntax. |
| Alerts / callouts | Disabled; ordinary `:::` text alone is never promoted. |
| Description lists | Disabled; preserve CommonMark meaning. |
| Multiline block quotes | Disabled. |
| Superscript / subscript | Disabled. |
| Underline / highlight / insert / spoiler | Disabled. |
| Shortcodes | Disabled, including Emoji shortcodes. |
| Block directives | Disabled. |
| CJK-friendly emphasis | Disabled; CommonMark delimiter rules apply. |
| Attributes | Disabled and not added as a dependency feature. |
| HEEx | Disabled. |

When a future policy recognizes one of these constructs, it may produce a raw
fallback only after proving the complete syntax span. If recognition is
uncertain, the parser keeps CommonMark semantics and may emit
`UnsupportedSyntax`; it never consumes a larger range based on a punctuation
hint.

## Text and line-ending guarantees

- UTF-8 byte offset is canonical; Unicode scalar and UTF-16 positions are
  converted only through `DocumentSnapshot` APIs.
- Chinese, Emoji, combining sequences, entities, escapes, and embedded NUL are
  retained without lossy transcoding.
- LF, CRLF, a lone CR, and mixed endings are never normalized by parsing.
- CRLF is one line ending, while a returned source span still covers both
  physical bytes.
- Span endpoints inside a multibyte scalar are rejected rather than rounded.
- A final line with or without a terminator follows document-core line
  semantics.

## Safety boundaries

`umark-markdown` does not execute HTML, JavaScript, diagrams, or directives;
open links; load images; sanitize output; edit the buffer; or access the file
system. Preview, Quick Look, and exporters must each apply output-context
escaping, URL-scheme, and resource-loading policy.

Comrak is a private implementation detail. No arena, node, source-position,
options, or lifetime appears in an Umark public type. Renderer consumers see
the owned `umark-render-model` tree; editor consumers additionally receive the
owned typed source and marker maps.

## Application and Finder Quick Look support

Finder Quick Look receives access to the Markdown file, not to arbitrary
related asset directories. This is a platform authorization boundary, not a
Markdown parsing limitation.

| Capability | Umark App | Finder Quick Look |
|---|---:|---:|
| Markdown text | Yes | Yes |
| GFM table | Yes | Yes |
| Code block | Yes | Yes |
| Raw HTML execution | No | No |
| Local image | Yes | Placeholder |
| Remote image | No network | No network |
| Temporary attachment | Yes | Not applicable |
| PNG/JPEG/WebP decode | Yes | Core probe only |

The Finder placeholder preserves escaped alt text and never exposes an
absolute path or raw sandbox error. Explicitly accessible fixtures still prove
CID attachment and decoder behavior; that result does not claim Finder access
to sibling Markdown assets.

## Changing support

Changing a syntax from disabled/raw/read-only to lossless editable requires:

1. fixtures for normal, nested, escaped, ambiguous, Unicode, and CRLF cases;
2. an exact typed source-span conversion with round-trip boundary checks;
3. source-derived markers, with safe diagnostic downgrade when ambiguous;
4. semantic, source-map, marker-map, outline, and raw-preservation tests as
   applicable;
5. `ParsedDocument: Send + Sync` and no arena-lifetime regression;
6. 1 MiB and 10 MiB correctness coverage without hard timing thresholds; and
7. the complete Workspace, dependency-graph, rustdoc, macOS 14 arm64, and FFI
   F1 gates.
