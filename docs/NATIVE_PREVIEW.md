# Native Markdown Preview

## Status

This document defines the Step 9A contract for `umark-preview`. The renderer
is native GPUI UI over the renderer-neutral model. It is not an HTML preview,
does not contain a WebView, and does not parse or load a Markdown file.

The independent implementation and quality-gate record belongs in
`docs/STEP_9A_HANDOFF.md`.

## Source of truth and ownership

Preview receives one immutable:

```rust
Arc<umark_render_model::RenderDocument>
```

The authoritative path is:

```text
Comrak ParsedDocument
        -> RenderDocument
        -> Arc<RenderDocument>
        -> NativePreview
```

Comrak remains the Markdown semantic authority. Preview never reparses
Markdown and never uses Tree-sitter to infer display meaning. It also does not
hold `DocumentBuffer`, `DocumentSnapshot`, `ParsedDocument`, `SourceMap`, a
Workspace, a document path, or a complete Markdown source string.

The crate dependency boundary is:

```text
umark-preview
    -> umark-render-model
    -> umark-theme
    -> gpui
```

There is no dependency on `umark-document`, `umark-markdown`,
`umark-workspace`, `umark-macos`, Comrak, Tree-sitter, Ropey, Tokio, a file
system API, an HTML renderer, or WebView/WKWebView.

`RenderNodeId` is meaningful only within the current `RenderDocument`.
Preview may use it to reveal or identify a node, but must not treat it as an
identity that survives reparsing.

## Renderer state

`NativePreview` owns presentation state around the shared document:

- the current `Arc<RenderDocument>`;
- the resolved renderer-neutral `UmarkTheme`;
- viewport metadata mirrored from the native list;
- one locked-GPUI `ListState` as the runtime scroll and measurement truth;
- the visible heading, if any; and
- a pending node reveal, if any.

Replacing the document does not require replacing the Preview entity. The
renderer preserves a proportional top-level position and always clears an
old pending reveal; it never reconciles two snapshots by their local node-ID
numbers. Revision ordering belongs to the analysis/session coordinator above
it. Preview itself has no document-revision or parse-coordinator authority.

The public state transition boundary provides the semantic equivalents of:

```text
set_document
set_theme
reveal_node
scroll_to_top
visible_heading
```

`reveal_node` adjusts scrolling without stealing keyboard focus unless an
explicit caller policy later requests focus.

## Variable-height top-level virtualization

Preview virtualizes top-level Markdown blocks. Nested list, quote, and list
item content can recurse inside one visible top-level block, but the renderer
does not retain one permanent GPUI View per block in a large document.

The native runtime uses the locked GPUI `list` + `ListState` public API. This
list measures intrinsic item heights, invalidates them when width changes,
remeasures them when typography changes, and preserves a logical item/offset
anchor. It is the only runtime scroll truth; Preview does not combine a
`ScrollHandle` coordinate with estimated spacer coordinates.

The render path is:

```text
GPUI ListState logical offset
        -> exact variable-height item measurement
        -> visible top-level blocks + 480 px overdraw
        -> native block views
```

`ListState` creates only visible items plus bounded overdraw and retains
measurements rather than permanent GPUI Views. A small custom safe Element
records exact heading bounds for nested-heading reveal and visible-heading
events. Width, theme, programmatic scrolling, and pointer scrolling schedule
one post-layout geometry refresh; they do not start a perpetual animation.

`PreviewLayoutPlanner`, its Fenwick index, `PreviewLayoutCache`, and anchor
types remain renderer-neutral pure logic for deterministic planning and
testing. The cache capacity is 2,048. They are deliberately not attached to
`NativePreview`, avoiding two competing runtime scroll coordinate systems.

## Bounded treatment of exceptionally large blocks

Top-level virtualization is insufficient when one block is itself enormous.
Step 9A therefore establishes deterministic fallback thresholds:

| Block | Bounded threshold | Fallback |
|---|---:|---|
| Paragraph | source-equivalent inline text over 1 MiB | bounded excerpt and `Large paragraph — view in Source` |
| Heading / quote / list | over 1 MiB presentation strings or 20,000 descendant nodes | bounded semantic excerpt and `View in Source` |
| Code block | literal over 2 MiB or over 20,000 lines | bounded line/text window and `View in Source` |
| Table | body over 20,000 rows, presentation budget exceeded, or an oversized cell | at most 32 columns, bounded cells, header plus 100 body rows, and `Large table — view in Source` |

The fallback must not shape all paragraph text, allocate one permanent View
per code line, or layout every table row. The complete owned semantic value
remains in `RenderDocument`; the Preview presentation alone is bounded.

These limits are correctness and responsiveness boundaries, not Step 14
benchmark claims.

## Block semantics

Preview renders every Step 5 render-model block without consulting source
Markdown:

- paragraphs;
- H1 through H6 headings using `MarkdownTypography`;
- nested block quotes with semantic `quote_text` and `quote_bar` tokens;
- bullet and ordered lists, including ordered starts, tight/loose spacing,
  nested blocks, and read-only task states;
- fenced or indented code with its info string, language label, whitespace,
  line endings, NUL safety, copy affordance, and bounded horizontal behavior;
- rectangular GFM tables with header, alignment, padding, restrained borders,
  empty cells, long Unicode/link content, and horizontal overflow;
- thematic breaks as light semantic separators; and
- explicit raw blocks.

Task controls are display-only. Code is never executed, and Step 9A does not
claim language-specific Rust, JavaScript, Python, or other grammar injection.

If the first analysis of a document fails, Preview displays the concrete
parser error with Retry and `Open in Split`; it does not collapse the failure
to `Preview unavailable`. Source remains usable in Split. If an earlier
analysis succeeded, Preview retains that last-good document and shows that the
current Markdown revision failed instead of replacing the surface with an
empty state.

Raw HTML is escaped and inert. Front matter with `HiddenMetadata` stays out of
normal Preview output. Unsupported extensions such as Mermaid or PlantUML and
parse fallbacks use a bounded read-only source presentation with an honest
`Unsupported extension` or `View in Source` affordance; they are never
executed or diagram-rendered.

## Inline semantics

Inline rendering supports literal text, emphasis, strong, strikethrough,
inline code, links, image placeholders, soft breaks, hard breaks, and inert raw
inline source. Styles may nest without exposing Markdown markers. Link labels
show their children rather than raw destination syntax, and inline-code text
is never reinterpreted as Markdown.

Soft and hard breaks retain distinct presentation semantics. Chinese, Emoji,
combining content, and embedded NUL must remain safe. Raw inline HTML is shown
only as escaped/inert content and cannot create a native or web executable
surface.

## Semantic theme adapter

Preview consumes `UmarkTheme` and converts renderer-neutral colors and
typography at its GPUI boundary. Body, heading, link, quote, inline-code,
code-block, table, task, thematic-break, raw, and image-placeholder styling
come from `MarkdownTheme` and `MarkdownTypography` semantic tokens.

Product colors are not hard-coded throughout block Views. A theme change
updates rendering and invalidates height measurements whose typography or
spacing may have changed. Both Umark Light and Catppuccin Macchiato therefore
share one semantic rendering path.

Step 16C-V2B-1 aligns Preview fenced-code chrome with the same Markdown
content column as paragraphs. The renderer consumes `CodeBlockMetrics` for
20 px outer margin, 16 px four-sided body padding, 12/12 px badge top/right
offsets, and the shared radius. Its Header and Copy control
remain Preview-specific; the bounded giant-code fallback stays visible and
uses the same inner geometry. Rich and Preview therefore share box, text,
font, line-height, and radius semantics without sharing GPUI components.
Finder Quick Look HTML/CSS is outside this contract and remains unchanged.

## Links, images, and side effects

Preview classifies a destination but does not open it. The supported link
classes are:

```text
ExternalHttp       http / https
ExternalMail       mailto
InDocumentAnchor   current-document fragment
RelativeDocument   relative Markdown document
RelativeResource   other relative resource
UnsupportedScheme  javascript, data, file, custom, or unknown schemes
```

Activation emits a typed `LinkActivated(PreviewLink)` event. The upper layer
decides whether and how to open a browser, switch a document, reveal a heading,
or resolve a local resource. Preview never calls a system browser itself and
never resolves a relative destination against a file path it does not own.

Images use a semantic placeholder with alternative text, destination,
loading/failed state, and bounded width. A request emits
`ImageResourceRequested { node_id, destination }`. The Preview crate performs
no disk or network I/O and never treats the destination as an already trusted
path. Step 9C may coordinate a safe local resource response; full decoding may
remain deferred to the attachment/image lifecycle step.

Code-copy activation emits `CopyCodeRequested(String)`. The GPUI integration
places that explicit literal on the clipboard for ordinary code blocks. A
degraded giant code block does not clone the full multi-megabyte literal while
rendering and therefore disables Preview copy with an honest Source affordance.
No other block obtains a clipboard or file-system side effect implicitly.

## Events and visible heading

Preview emits only presentation-domain values:

```rust
pub enum PreviewEvent {
    VisibleHeadingChanged(Option<RenderNodeId>),
    LinkActivated(PreviewLink),
    CopyCodeRequested(String),
    ImageResourceRequested {
        node_id: RenderNodeId,
        destination: String,
    },
}
```

Events never contain a document buffer, Workspace, file content, parser AST,
or GPUI View. The visible-heading event changes when the heading at the
viewport's leading edge changes; the analysis/session layer may use the
snapshot-local ID to synchronize an Outline for the same accepted parse.

## Accessibility boundary

Step 9A provides a foundation rather than claiming complete VoiceOver
acceptance:

- heading level semantics;
- keyboard-focusable links;
- a readable Copy Code control label;
- basic table semantics;
- labels for raw fallbacks;
- image alternative text;
- keyboard scrolling; and
- focus-preserving reveal behavior.

Platform screen-reader traversal, announcements, rotor behavior, and complete
VoiceOver interaction require manual and later accessibility validation.

## Step boundaries

Step 9A owns the native Preview renderer and its pure layout planner. It does
not schedule parsing or connect a Workspace document.

Step 9B adds the renderer-neutral Document Analysis Session that coordinates
an accepted `ParsedDocument`, Render Model, Source Map, Outline, and stale
parse results. Step 9C connects that session to Shell Source/Preview modes,
the real Outline sidebar, link/resource policy, and GPUI background parsing.
Step 10, not Preview, owns editing, saving, watching, and external-file
conflict handling.
