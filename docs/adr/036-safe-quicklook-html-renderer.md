# ADR 036: Safe renderer-neutral Quick Look HTML

- Status: Accepted
- Date: 2026-08-26

## Context

Finder Quick Look must display the same Comrak-derived semantics as native
Preview without linking GPUI or trusting Markdown as HTML. Rendering raw
source through a web view, loading images by URL, or letting the renderer read
the document directory would combine semantic, filesystem, network, and
execution authority inside an extension-facing component.

Quick Look also needs deterministic resource bounds. A 10 MiB Markdown file
can otherwise expand beyond its input size through HTML escaping, deeply
nested markup, tables, or repeated image metadata.

## Decision

`umark-render-html` consumes only a validated, fully owned `RenderDocument`, a
renderer-neutral `QuickLookTheme`, and explicit `QuickLookRenderOptions`. Its
only internal dependencies remain `umark-render-model` and `umark-theme`; it
does not parse Markdown or access the filesystem.

Generate a complete HTML5 document with controlled inline CSS and a deny-by-
default CSP. All raw content is escaped and inert. Front matter is omitted.
Tasks use noninteractive spans. Diagrams show bounded unsupported source.
Only HTTP(S), mail, and local fragments navigate; relative links are inert and
dangerous schemes never receive `href`.

Local image candidates become renderer-generated `cid:umark-image-N`
references and an attachment manifest. Candidate validation is lexical and
rejects absolute/schemed/NUL/query/fragment/backslash/parent paths, including
percent-decoded traversal. The renderer never opens a file and the manifest
never stores attachment bytes or an absolute path.

Use hard ceilings for HTML, attachments, semantic units, nesting, and
diagnostics. Render each top-level block into bounded scratch space, commit it
only after complete closure, and roll back tentative manifest entries if it
does not fit. Per-content truncation respects UTF-8 scalar and HTML entity
boundaries. Any truncation is visible once and diagnostic; it is never silent.

Theme-to-CSS conversion accepts only numeric metrics and `Color` channels.
Font roles do not become arbitrary CSS strings; Quick Look uses fixed macOS
system UI and monospace stacks. Umark Light and Catppuccin Macchiato share one
CSS structure through light variables and a dark media query.

## Consequences

- Quick Look, Swift, and future exporters can consume one bounded HTML value
  without acquiring parser or filesystem authority.
- Raw HTML and malicious attributes cannot create executable markup.
- The platform layer must resolve and validate every attachment independently
  before constructing a `QLPreviewReplyAttachment`.
- Relative Markdown links are intentionally non-navigating in the first
  Quick Look version.
- The renderer may show a bounded fallback before the parser's full semantic
  document is exhausted; the complete document remains available in Umark.

## Rejected alternatives

- Depending on Comrak from the renderer: creates a second parse authority and
  violates the established Markdown boundary.
- Reading images in Rust HTML rendering: mixes pure rendering with sandbox and
  path authority.
- Sanitizing then executing raw HTML: expands the security surface and cannot
  satisfy the inert-source contract.
- WKWebView, JavaScript, remote CSS/fonts/images, or data URLs: violates the
  native application and no-network policy.
- Truncating one final HTML string by byte offset: can split UTF-8, entities,
  or closing markup and leave an invalid document.
