# Finder Quick Look

Umark supplies a data-based macOS Quick Look Preview Extension for saved
Markdown documents. Finder sends the selected file to the extension, Swift
performs a bounded background read, Rust produces the versioned HTML payload,
and the system Quick Look renderer displays the returned HTML. The extension
does not use WebView, JavaScript, a network client, or the Umark application
process.

## Supported document type

The system identifier used by the extension and Development Host is:

```text
net.daringfireball.markdown
```

The Host declares `md`, `markdown`, `mdown`, `mkd`, and `mkdn`. The extension
does not register `public.text` and does not take over arbitrary plain-text
files.

## Data flow

```text
QLFilePreviewRequest.fileURL
  -> bounded background Markdown read
  -> umark_render_quicklook FFI
  -> schema-v1 payload
  -> safe attachment classification
  -> QLPreviewReply HTML
  -> system Quick Look renderer
```

The renderer retains its attachment manifest and `cid:` output. Explicitly
accessible resources can still become `QLPreviewReplyAttachment` values, as
proved by the Swift Core and Extension Bundle fixtures.

## Finder image policy

In the tested Finder Quick Look sandbox context, `QLFilePreviewRequest` only
provides authorization for the requested Markdown file. The extension has no
public directory-grant API for arbitrary relative image resources such as
`assets/image.png`.

`QLPreviewReplyAttachment` requires the extension to obtain the image bytes
first. A CID maps already available bytes into returned HTML; it does not
expand filesystem access.

Therefore a local Markdown image is a successful safe placeholder in Finder:

```text
[image icon]
Architecture
Local image unavailable in Finder Quick Look
Open in Umark to view this image
```

The alternative text is preserved and escaped. The placeholder contains no
absolute path, user directory, raw sandbox error, or attachment bytes. Empty
attachments are valid, and one inaccessible image never fails the complete
preview. The full Umark application retains its existing local-image support.

Missing, traversal, remote, temporary, unsupported, oversized, animated, and
changed resources remain independently classified. Remote images are never
downloaded.

## Why related-item access does not apply

Apple's related-item mechanism uses `NSFilePresenter`,
`primaryPresentedItemURL`, and `NSIsRelatedItemType` for declared sidecar
relationships, conventionally a same-directory, same-basename item with a
different extension. It requires a known secondary item and coordinated
presenter relationship.

Markdown image destinations are arbitrary relative paths and may name nested
asset folders or unrelated basenames. They are not a declared sidecar type, so
related-item access does not authorize them.

## Limits

| Resource | Limit |
|---|---:|
| Markdown | 10 MiB |
| HTML payload | 16 MiB |
| Attachment manifest | 32 entries |
| One explicitly accessible image | 16 MiB |
| Total explicitly accessible images | 64 MiB |
| Decoded image area | 16,777,216 pixels |

Limit or document-level failures return a fixed escaped error page or the
renderer truncation notice. Diagnostics contain only bounded categories and
counts; no Markdown body, absolute path, payload HTML, or image bytes are
logged.

## Security boundary

- Raw HTML is escaped and inert.
- The Content Security Policy disables scripts, connections, objects, frames,
  media, fonts, forms, and base URL changes.
- Images may use only controlled CID values.
- Remote, `file:`, `data:`, custom-scheme, traversal, and temporary-asset
  destinations never become filesystem or network requests.
- The Extension has only App Sandbox and user-selected read-only access.
- There is no network, App Group, broad directory, or temporary-exception
  entitlement.

See `docs/QUICK_LOOK_EXTENSION.md` for the bundle boundary and
`docs/QUICK_LOOK_TESTING.md` for automated and Finder verification.
