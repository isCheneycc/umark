# Step 13A Handoff: Safe Quick Look HTML Renderer

## Status

Step 13A is implemented from baseline:

```text
4e024c7507adff52de8fca54f12ba25a03bab30c
feat(assets): add temporary attachments and first-save migration
```

Required independent commit subject:

```text
feat(render-html): add safe Quick Look HTML renderer
```

Resolve the completion SHA after commit with:

```bash
git log -1 --format=%H -- docs/STEP_13A_HANDOFF.md
```

## Delivered

- Pure `RenderDocument + QuickLookTheme + QuickLookRenderOptions` conversion
  to `QuickLookHtmlDocument`.
- Complete HTML5, strict CSP, controlled semantic light/dark CSS, no external
  resource or executable surface.
- Paragraph, H1–H6, quote, list/task, code, table, thematic, raw, diagram, and
  complete inline rendering.
- Context-specific escaping with visible NUL and inert raw HTML.
- Clickable HTTP(S)/mail/fragment links only; relative and unsafe destinations
  remain inert.
- Renderer-generated unique CID manifest for validated relative local image
  candidates; no file reads or attachment bytes.
- Hard HTML/attachment/content/nesting/diagnostic limits with valid atomic
  block publication and one visible truncation notice.
- `#![forbid(unsafe_code)]`; no added third-party dependency.

## Automated coverage

The focused suite contains 18 tests covering empty documents, paragraphs,
H1–H6, CJK, Emoji, NUL, nested inline semantics, safe and dangerous links,
local/remote/absolute/traversal/temporary images, CID uniqueness, lists/tasks,
quotes, code, tables/alignment, raw HTML, hidden front matter, inert Mermaid,
Light/Dark CSS, CSP, malicious text/attribute input, global/per-node limits,
dynamic 10 MiB input, valid UTF-8/closing markup, and `Send + Sync`.

## Boundary result

`cargo tree -p umark-render-html --locked` contains only:

```text
umark-render-html
├── umark-render-model
└── umark-theme
```

There is no `umark-document`, `umark-markdown`, Comrak, `umark-assets`, GPUI,
AppKit, WebView, filesystem, or network dependency.

## Verification

- Focused renderer tests: 18 passed, 0 failed.
- Focused all-target Clippy with warnings denied: passed.
- `cargo test --workspace --locked`: 1,158 tests passed (1,157 crate tests
  plus one doctest), 0 failed; the intentional native termination panic-barrier
  harness also passed.
- Locked Workspace check, format, and all-target Clippy with warnings denied:
  passed.
- Warning-denied renderer Rustdoc: passed.
- Locked Cargo metadata, exact internal crate graph, and GPUI single-source
  revision checks: passed.
- Rust/Swift FFI regression: exact `F1`; staticlib and Probe arm64, Probe
  macOS minos 14.0.
- `git diff --check`: passed.

## Next boundary

Step 13B may call the existing Document/Markdown pipeline and this renderer
inside the stable C ABI, then serialize a version-one JSON payload. It must not
move parsing into Swift, expose Rust strings/vectors, read attachments in Rust,
leak absolute paths, or weaken the existing F1 Probe.
