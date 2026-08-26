# Step 13B Handoff: Quick Look Rust FFI Payload

## Status

Step 13B is implemented on the independent Step 13A commit.

Required independent commit subject:

```text
feat(ffi): add Quick Look rendering payload
```

Resolve the completion SHA after commit with:

```bash
git log -1 --format=%H -- docs/STEP_13B_HANDOFF.md
```

## Delivered

- Backward-compatible `umark_render_quicklook` and
  `umark_quicklook_schema_version` C exports; ABI version remains 1.
- Strict 10 MiB UTF-8 Markdown validation with empty/null and embedded-NUL
  semantics.
- Raw, non-UTF-8-capable, NUL-free path bytes used only for bounded title
  fallback; no Rust path or attachment reads.
- `DocumentBuffer -> committed snapshot -> umark-markdown -> RenderDocument ->
  umark-render-html` production flow while retaining the exact crate graph.
- Stable camelCase schema-version-1 JSON with one HTML body, ordered CID
  requests, bounded diagnostics, and explicit truncation state.
- Additive statuses 7–11 with existing values unchanged and body/path-safe
  error messages.
- Shared output initialization, ownership, repeat-free, alias rejection, and
  panic barrier with the original F1 Probe.
- One authoritative C header imported directly through `UmarkBridge`.
- Strict arm64/macOS-14 Swift payload Probe with schema and CID checks.

## Automated coverage

The focused FFI suite contains 29 tests. It covers the original 17 ABI tests
plus empty/ASCII/Chinese/Emoji/NUL Markdown, GFM, inert raw HTML, hidden front
matter, inert Mermaid, local image manifest, dangerous links, exact 10 MiB and
one-byte-over behavior, invalid UTF-8/null inputs, output aliases, raw non-UTF8
path bytes, schema and HTML structure, 32-attachment truncation, repeated free,
panic containment, and original roundtrip regression.

## Verification

- Focused FFI tests: 29 passed, 0 failed.
- Quick Look Payload Probe: `QLPayloadF1`.
- Existing Swift ABI Probe: exact `F1`.
- Static library: arm64; exports all five required symbols.
- Both Swift Probes: arm64, platform macOS, minos 14.0.
- Locked Workspace check, format, and all-target Clippy with warnings denied:
  passed.
- `cargo test --workspace --locked`: 1,170 tests passed (1,169 crate tests
  plus one doctest), 0 failed; the intentional native termination panic-barrier
  harness also passed.
- Locked Cargo metadata, exact internal crate graph, and GPUI single-source
  revision checks: passed.
- `git diff --check`: passed.

## Boundary result

`umark-ffi` retains only `umark-markdown` and `umark-render-html` internal
dependencies. Serde and serde_json are the exact already-locked versions. It
has no GPUI, AppKit, UI, Workspace, source-editor, WebView, filesystem-read,
or network authority.

## Next boundary

Step 13C may decode schema version 1 in a Foundation-only Swift core, perform
bounded lexical/canonical attachment validation and byte reads, and construct
CID-keyed attachment values for a Probe. It must not create the extension,
parse Markdown, request a network, use a WebView, or weaken per-image failure
isolation.
