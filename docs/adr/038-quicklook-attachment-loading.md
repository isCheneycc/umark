# ADR 038: Quick Look attachment resolution and loading

- Status: Accepted
- Date: 2026-08-26

## Context

The renderer deliberately emits only relative attachment requests. Finder's
extension process has file access and must turn approved requests into
`QLPreviewReplyAttachment` values without granting Markdown arbitrary local
file, symlink, device, decoder, memory, or network authority. Swift must also
own the Rust buffer lifetime correctly and reject JSON schema drift.

## Decision

Create a Foundation/QuickLookUI/ImageIO/UniformTypeIdentifiers Swift Core that
can be compiled into both a command-line Probe and the future extension. Keep
the C header unique and imported through the existing UmarkBridge module.

Validate ABI and schema versions, copy every Rust buffer, and free both outputs
from `defer`. Decode a closed version-one model with bounded UTF-8 HTML,
attachment count, exact ASCII CID form, CID uniqueness, and NUL-free bounded
destinations.

Resolve only lexical relative paths under the document's parent. Reject
schemes, query/fragment data, absolute and parent paths, encoded separators,
and a symlink final component. Canonicalize root and target, then require
Foundation's directory relationship to be `contains`. Require public `lstat`
evidence of a regular target and retain device/inode/size/mtime identity for
the read boundary.

Load attachments only off the main thread. Bound one file at 16 MiB and unique
aggregate data at 64 MiB. Compare exact identity before and after one bounded
read. Use ImageIO metadata to accept only single-frame PNG, JPEG, and WebP at
or below 16,777,216 pixels. Reuse Data only for the same unchanged canonical
identity. Preserve per-CID failures instead of failing the HTML reply.

Build a data-based HTML `QLPreviewReply` with UTF-8 encoding, a 900 × 700 size
hint, and successful attachments keyed by exact CID. The reply closure captures
only already prepared HTML and attachment values and performs no disk work.
Use a fixed escaped Light/Dark error page for request-level failure.

## Consequences

- Swift remains a bounded ABI decoder and resource authority, not a Markdown
  parser or HTML renderer.
- Symlink escape, directory/device input, image bombs, animation, unsupported
  formats, and aggregate memory growth fail independently and visibly through
  existing HTML alt placeholders.
- The extension must invoke bridge and file preparation on a background lane;
  the loader refuses main-thread I/O.
- The Core has no Finder registration or extension lifecycle, so Step 13D can
  test that integration separately without duplicating policy.
- No WebView, JavaScript, network client, remote resource, or temporary preview
  file is introduced.

## Rejected alternatives

- Loading `file:` URLs directly from HTML: bypasses containment, identity, and
  image limits and is incompatible with Quick Look attachments.
- Trusting extension or media-type hints: filenames and JSON are untrusted;
  ImageIO content sniffing is authoritative.
- Following final symlinks inside the root: creates a replaceable path identity
  and complicates pre/post-read verification.
- Failing the full preview when one image fails: discards safe Markdown content
  and unrelated attachments.
- Decoding images into full pixel buffers: unnecessary for Quick Look
  attachments and increases memory pressure; bounded metadata is sufficient.
- Reading files inside the Quick Look data-creation closure: risks main-thread
  and lifecycle-sensitive I/O after reply construction.
