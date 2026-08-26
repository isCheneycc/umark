# ADR 037: Versioned Quick Look FFI payload

- Status: Accepted
- Date: 2026-08-26

## Context

The Swift Quick Look layer needs Umark's established Markdown semantics and
safe HTML renderer without parsing Markdown in Swift or exposing Rust-owned
types. The existing C ABI already proves pointer/length input, Rust-owned
buffers, repeated free, panic containment, arm64 linkage, and macOS 14 minimum
deployment. A production operation must extend those rules compatibly.

The document URL is platform context, but granting Rust filesystem authority
would mix rendering with sandbox access and attachment loading. JSON also
needs an evolution contract independent of the C ABI version.

## Decision

Keep ABI version 1 and add `umark_render_quicklook` plus
`umark_quicklook_schema_version`. Preserve all existing status values and
append new invalid-argument and Quick Look failure values.

Accept Markdown and document path as separate pointer/length pairs. Markdown
is strict UTF-8, supports embedded NUL, and is rejected above 10 MiB before a
slice or document is constructed. The path is nonempty raw filesystem bytes,
may be non-UTF-8, rejects NUL, and is used only for a bounded file-stem title
fallback. Rust never opens it.

Route validated text through a `DocumentBuffer`, committed snapshot,
`umark-markdown`, `RenderDocument`, and `umark-render-html`. Keep the
`DocumentBuffer` adapter inside `umark-markdown`, preserving the established
FFI dependency graph without adding a direct document edge.

Serialize one version-1 camelCase JSON object with title, the sole HTML body,
ordered attachment requests, bounded diagnostics, and truncation state. Do
not include binary attachments, absolute paths, the source document, or a
second body representation. Use the already locked Serde 1.0.229 and
serde_json 1.0.151 only in `umark-ffi`.

Reuse the exact output initialization, alias rejection, Rust ownership/free,
and `catch_unwind` boundary of the F1 ABI. Body-free errors disclose neither
Markdown nor full document paths.

## Consequences

- Swift can verify schema version before accepting a payload and can remain a
  decoder/resource loader rather than a Markdown parser.
- The C ABI remains backward compatible; existing F1 callers and values are
  unchanged.
- The static archive gains two exports and JSON serialization code while
  retaining no GPUI, AppKit, workspace, or UI dependency.
- Path-based attachment resolution remains entirely a Step 13C Swift concern.
- A future incompatible JSON shape requires a new schema version; an ABI
  version change is not implied by additive functions alone.

## Rejected alternatives

- Passing a C string path: cannot represent raw non-UTF-8 filesystem bytes and
  makes embedded-NUL policy implicit.
- Reading Markdown or images from Rust: expands the FFI into sandbox and
  filesystem authority and prevents per-attachment Swift policy.
- Returning multiple Rust buffers for HTML and manifest: creates partial
  ownership/failure states and schema drift.
- Swift Markdown parsing or HTML construction: creates a second semantic and
  security implementation.
- Renumbering existing statuses or incrementing ABI version for additive
  symbols: needlessly breaks the accepted F1 contract.
