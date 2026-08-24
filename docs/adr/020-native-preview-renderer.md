# ADR 020: Native Markdown Preview Renderer

## Status

Accepted as the Step 9A design decision. Implementation acceptance and its
independent quality gate are recorded separately in
`docs/STEP_9A_HANDOFF.md`.

## Context

Step 5 established a fully owned renderer-neutral `RenderDocument` derived
from Comrak semantics. Step 6 established shared semantic Markdown theme
tokens. Step 8 established real read-only document sessions. Umark now needs a
Preview that remains native to GPUI, scales to large Markdown documents, and
does not collapse the parser, document, filesystem, or renderer boundaries.

A naive implementation would create one persistent View per block, assume
uniform row heights, shape a single multi-megabyte paragraph, or let links and
images perform I/O from the renderer. Those choices would make 10 MiB
documents unsafe and would couple Preview to application policy.

## Decision

Implement `umark-preview` as a native, read-only GPUI renderer over an
`Arc<RenderDocument>`. Comrak remains the sole Preview semantic authority;
Preview consumes the already converted Render Model and never reparses
Markdown.

The accepted dependency direction is:

```text
umark-preview
    -> umark-render-model
    -> umark-theme
    -> gpui
```

Preview does not depend on `umark-document`, `umark-markdown`,
`umark-workspace`, `umark-macos`, Comrak, Tree-sitter, Ropey, Tokio, a file
system API, an HTML renderer, or WebView/WKWebView. Its pure renderer/planner
logic forbids unsafe code.

## Model and state ownership

`NativePreview` shares one immutable `Arc<RenderDocument>` and owns only
renderer state: resolved theme, viewport, bounded layout measurements,
visible heading, and pending reveal. It holds no `DocumentBuffer`, snapshot,
parser AST, source map, Workspace, path, or source Markdown string.

`RenderNodeId` is a snapshot-local renderer identity. It can drive reveal and
visible-heading events only while the matching accepted Render Document is
current. Document-revision ordering and stale-result rejection belong to the
Step 9B analysis coordinator above Preview.

Replacing a Render Document updates the existing Preview entity. It should
preserve the logical scroll anchor where possible and safely discard a reveal
whose ID is absent. Reveal changes scroll position without implicitly stealing
keyboard focus.

## Variable-height virtualization

Use locked GPUI's public variable-height `list` + `ListState` for the native
runtime. Do not model Markdown blocks as uniform rows. `ListState` measures
intrinsic item heights, creates visible items plus 480 px overdraw, and owns
the single logical item/offset scroll coordinate.

Nested lists and quotes recurse only inside a rendered top-level item. Width
changes invalidate native item heights automatically; theme/typography
changes call `ListState::remeasure`, which preserves its logical anchor.
Snapshot replacement preserves proportional top-level position rather than
reusing snapshot-local node IDs.

A small safe custom Element records actual heading bounds. It enables precise
nested-heading reveal after the containing list item is measured and drives
post-layout visible-heading events. Oversized compound fallbacks do not index
hidden nested nodes, so reveal fails explicitly and can route the caller to
Source.

Keep the pure `PreviewLayoutPlanner`, bounded 2,048-entry cache, Fenwick index,
measurement replacement, and anchor-correction types as an independent tested
algorithm. Do not connect that estimated coordinate system to native runtime;
this prevents a second scroll truth.

## Oversized-block fallback

Virtualization across blocks cannot bound the work inside one block. Treat the
following as presentation fallbacks:

- paragraph inline text over 1 MiB: shape a bounded excerpt and display
  `Large paragraph — view in Source`;
- heading, quote, list, link/image metadata, or compound content over 1 MiB or
  20,000 descendant nodes: use one bounded excerpt budget;
- code literal over 2 MiB or over 20,000 lines: use a bounded excerpt/window
  and display `View in Source`; and
- table body over 20,000 rows or a table exceeding the same text/node budget:
  display at most 32 columns, bounded cells, its header, and 100 body rows.

The fallback does not mutate or truncate the renderer-neutral model. It caps
only the View/layout work. Formal performance benchmarking and deeper
optimization remain Step 14 work.

## Semantic rendering

Render all current Render Model semantics natively:

- paragraph text and nested emphasis, strong, strikethrough, inline code,
  links, image placeholders, soft/hard breaks, and raw inline fallbacks;
- H1–H6 headings and document-local anchors;
- bullet, ordered, nested, tight/loose, and read-only task lists;
- block quotes;
- code blocks with literal whitespace, info/language label, copy action, and
  bounded horizontal behavior, but no execution or language grammar
  injection;
- aligned GFM tables with restrained borders and overflow;
- thematic breaks; and
- escaped/inert raw HTML, hidden front matter, unsupported-extension source,
  and parser fallback source.

Chinese, Emoji, combining sequences, and NUL remain literal data. Raw HTML,
Mermaid, PlantUML, code, and other extensions are never executed.

## Theme decision

Convert renderer-neutral `UmarkTheme` values at the Preview GPUI boundary.
Use `MarkdownTheme` and `MarkdownTypography` semantic tokens for every block
and inline style instead of scattering product RGB literals through Views.
A theme change redraws the same semantic tree and invalidates measurements
affected by colors, fonts, metrics, spacing, or padding.

## Link, image, and clipboard policy

Preview classifies destinations into external HTTP, mail, in-document anchor,
relative document, relative resource, or unsupported scheme. It emits a typed
link event and never opens a browser. Only `http`, `https`, and `mailto` are
external-safe classifications; `javascript`, `data`, `file`, unknown, and
custom schemes remain unsupported.

An image produces a bounded semantic placeholder and a typed resource request.
Preview performs neither disk nor network I/O and has no current-document path
with which to resolve the destination. The upper layer owns safe resolution,
loading, and response coordination.

Copy Code emits the exact code literal as an explicit event. The GPUI boundary
performs that requested clipboard write for ordinary blocks. Giant-code
fallbacks do not clone the complete multi-megabyte literal during rendering;
copy is disabled there and Source remains the complete-content path. Preview
does not infer any other side effect from content.

## Event boundary

Preview events contain presentation-domain values only:

- visible `RenderNodeId` heading changes;
- a classified `PreviewLink`;
- a requested code literal copy; or
- an image node ID and destination request.

They never carry a document buffer, parser document, Workspace, file content,
or View object.

## Accessibility decision

Provide heading levels, focusable links, readable Copy Code labels, basic
table semantics, raw-block labels, image alternative text, keyboard scrolling,
and focus-preserving reveal. This is a baseline for keyboard and semantic
accessibility, not a claim of complete VoiceOver support. Native assistive
technology behavior remains subject to manual and later focused validation.

## Consequences

- Preview cannot disagree with Comrak by introducing a second parser.
- Quick Look and native Preview can share the Render Model without sharing a
  renderer.
- A 10 MiB many-block document does not require one permanent View per block.
- Variable height and measurement corrections do not require a linear prefix
  scan or a visible scroll jump.
- A single pathological block receives bounded rendering work.
- Theme switching stays semantic and renderer-neutral.
- Links and images cannot silently cross a system, network, or file boundary.
- Source positions, Outline synchronization, and stale parse acceptance remain
  outside the Preview crate.

The trade-off is a small Umark-owned height planner and explicit measurement
invalidation policy. It requires careful tests for prefix sums, lower-bound
range selection, cache bounds, anchor preservation, width/theme invalidation,
and node reveal.

## Rejected alternatives

- **WebView or HTML renderer:** violates the native UI goal, duplicates theme
  behavior, and introduces a separate security/execution surface.
- **Preview reparses Markdown with Comrak or Tree-sitter:** creates competing
  semantics and pulls parser ownership into a View.
- **Preview reads `DocumentBuffer`:** couples rendering to editor storage and
  permits main-thread parsing/materialization.
- **One permanent GPUI View per block:** makes large documents allocate UI
  objects proportional to total block count.
- **`uniform_list` for Markdown blocks:** cannot represent real variable block
  heights without incorrect offsets.
- **Unbounded measurement map:** retains resource usage proportional to every
  encountered block/document.
- **Shape every byte of a giant block:** lets one paragraph, code fence, or
  table bypass top-level virtualization.
- **Open URLs or read image paths inside Preview:** mixes untrusted content
  with application/system side effects.
- **Execute raw HTML, diagrams, or code:** contradicts the inert render-model
  contract and the read-only renderer boundary.
- **Hard-coded Preview palette:** diverges from the semantic theme system.

## Follow-up

Step 9B introduces a renderer-neutral Document Analysis Session and associates
one accepted parse's Render Document, Source Map, and Outline. Step 9C connects
Preview to Shell modes, background parse scheduling, a real Outline, and
application-owned link/image policy. Step 10 adds file editing and lifecycle;
Step 14 owns formal performance benchmarks and later planner optimization.
