# Renderer-neutral Render Model

`umark-render-model` is the semantic handoff shared by Preview, Quick Look,
and future exporters. It contains display meaning, not parser state, source
geometry, editor state, files, platform objects, or renderer policy.

## Boundary

The model is intentionally a leaf crate with no runtime dependency. It does
not depend on `umark-document`, Comrak, Ropey, GPUI, AppKit, Swift, the file
system, or any other Umark crate. Its complete content is owned by standard
Rust `String` and `Vec` values, so a parse arena and the source string may be
dropped immediately after conversion. `RenderDocument`, `RenderBlock`, and
`RenderInline` are `Send + Sync + 'static`.

Source locations are deliberately absent. `umark-markdown` associates the
same snapshot-local `RenderNodeId` with typed `umark_document::SourceSpan`
values in a separate `SourceMap`. This keeps renderers independent from both
the document storage engine and the parser adapter.

## Identity and validation

`RenderNodeId` wraps a non-zero integer. Zero is rejected by its fallible
constructor, and no infallible integer conversion or arithmetic is provided.
An ID is meaningful only inside one `RenderDocument` / `ParsedDocument`; it is
not stable across revisions. The Markdown adapter allocates every block,
inline, list item, table row, and table cell from one namespace per parse.

`RenderDocument::validate` checks the entire nested model for:

- globally unique IDs;
- unique heading anchors using exact string equality;
- rectangular, non-empty tables;
- ordered-list starts in CommonMark's `0..=999_999_999` range; and
- consistency between a code block's retained info string and derived
  language token.

Validation performs no I/O and does not alter the model. Table construction
also offers `TableBlock::try_new` so invalid widths fail at the earliest
boundary.

## Semantic content

Blocks represent paragraphs, H1–H6 headings, block quotes, bullet/ordered/task
lists, fenced or indented code, GFM tables, thematic breaks, and explicit raw
fallbacks. Inline nodes represent text, emphasis, strong, strikethrough,
inline code, links, images, soft/hard breaks, and explicit raw fallbacks.

The model retains complete code info strings, Unicode, NUL, and original
literal content. It records link and image destinations but never opens,
executes, validates, or rewrites them; each renderer owns its URL and scheme
safety policy. Raw HTML, front matter, unsupported syntax, and parse fallbacks
are inert owned source with an explicit kind and display hint.

## Plain-text extraction

Plain-text helpers serve outline titles, accessibility labels, and summaries.
Text and inline code append literal content. Links append their label rather
than their destination; images append alternative content. Structural block
separators are deterministic: nested blocks and list items use line feeds,
table cells use tabs, and table rows use line feeds.

Every call must provide `PlainTextOptions`. `BreakText` explicitly chooses one
space or one line feed for both soft and hard breaks, and `RawTextPolicy`
explicitly includes inert source or omits it. There is no implicit default,
trimming, whitespace folding, raw execution, or URL inclusion.

## Ownership by later steps

- Step 5B owns Markdown parsing, typed source maps, raw marker maps, heading
  anchor generation, outline construction, and diagnostics.
- Step 5C owns revision-aware scheduling and stale-result rejection.
- Renderers own output escaping, URL/scheme safety, image loading, styling,
  and platform behavior.
- Rich Editor reconciliation will coordinate nodes between revisions; it must
  not reinterpret snapshot-local IDs as persistent identity.

Adding a parser type, source span, Rope, document revision, file path, editor
selection, GPUI value, or platform handle to this crate would violate this
boundary.
