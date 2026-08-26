# Quick Look Rust FFI Payload

Step 13B extends the stable Umark C ABI with one synchronous production
render operation and an independently versioned JSON schema. ABI version 1,
the original round-trip Probe, and Rust-owned buffer lifetime rules remain
unchanged.

## Exported surface

```c
uint32_t umark_quicklook_schema_version(void);

int32_t umark_render_quicklook(
    const uint8_t *markdown_ptr,
    size_t markdown_len,
    const uint8_t *document_path_ptr,
    size_t document_path_len,
    UmarkBuffer *out_payload,
    UmarkBuffer *out_error
);
```

The only header source is `crates/umark-ffi/include/umark_ffi.h`.
`macos/UmarkBridge/module.modulemap` imports that file directly; there is no
copied Swift-side header.

## Input policy

Markdown is a pointer/length byte sequence. `NULL + 0` is an empty document;
`NULL + nonzero` is invalid. The fixed maximum is 10 MiB, validation is strict
UTF-8, and embedded NUL is ordinary document text. The limit is checked before
constructing a Rust slice or document buffer.

The document path is a nonempty pointer/length sequence containing macOS raw
filesystem-representation bytes. It need not be UTF-8 and must not contain
NUL. Rust never opens the path. A valid UTF-8 file stem supplies a bounded
fallback title when the Markdown has no heading; otherwise the title is
`Document`. The full path never enters HTML, JSON diagnostics, or errors.

## Production flow

```text
validated bytes
  -> DocumentBuffer::from_text
  -> committed_snapshot
  -> umark-markdown parse_snapshot
  -> RenderDocument
  -> umark-render-html
  -> serde_json UTF-8 bytes
  -> Rust-owned UmarkBuffer
```

`umark-markdown::parse_text` is the narrow adapter that performs the document
buffer and committed-snapshot steps without adding a direct
`umark-ffi -> umark-document` dependency. Rust does not read image files; the
payload contains only renderer-approved attachment requests.

## Schema version 1

The JSON object has fixed camelCase fields:

```json
{
  "schemaVersion": 1,
  "title": "Document",
  "html": "<!doctype html>...",
  "attachments": [
    {
      "contentId": "umark-image-1",
      "destination": "./assets/image.png",
      "altText": "image",
      "mediaTypeHint": "image/png"
    }
  ],
  "diagnostics": [
    {
      "code": "unsafe-link",
      "message": "unsafe link destination was rendered inert",
      "nodeId": 2
    }
  ],
  "truncated": false
}
```

`nodeId` and `mediaTypeHint` may be JSON `null`. The payload has no attachment
bytes, absolute path, document buffer, duplicate Markdown body, or alternative
body representation. `umark_quicklook_schema_version()` returns 1 so Swift can
reject drift before accepting the decoded value.

## Status and ownership

Existing numeric statuses 0–6 and 255 are unchanged. Additive values are:

| Value | Status |
|---:|---|
| 7 | invalid argument |
| 8 | Quick Look input too large |
| 9 | Quick Look parse error |
| 10 | Quick Look render error |
| 11 | Quick Look serialization error |

Every status-returning operation uses the same `catch_unwind` boundary.
Success fills only `out_payload`; failure fills only `out_error` when that
output is valid. Both output objects must begin as `{NULL, 0}` and must not
alias. Swift copies bytes, calls `umark_buffer_free`, and may safely call it
again on the same reset structure. Error text contains no Markdown body,
attachment bytes, or full path.

## Probe

`scripts/test-quicklook-payload.sh` builds the official Rust 1.97.1 arm64
static library at macOS deployment target 14.0, audits all five exports, links
`macos/QuickLookPayloadProbe/main.swift`, decodes schema version 1, checks UTF-8
HTML and CID/manifest agreement, verifies an empty error buffer, frees every
Rust buffer, and prints `QLPayloadF1`. It does not create a Quick Look
extension or read an attachment.
