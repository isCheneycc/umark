# Swift Quick Look Core

Step 13C provides the reusable Swift boundary between a file-preview request
and the versioned Rust payload. It has no Finder registration, extension
principal class, host application, WebView, JavaScript, network client, or
temporary-file output.

## Components

```text
RustBridge
  -> QuickLookPayload decoder
  -> AttachmentResolver
  -> AttachmentLoader
  -> QuickLookReplyFactory
```

`QuickLookErrorPage` is a fixed fail-closed alternative for a request-level
error. `QuickLookLimits` is the single Swift source for ABI/schema versions and
Markdown, HTML, attachment, image-byte, aggregate-byte, and decoded-pixel
ceilings.

## Rust ownership boundary

`RustBridge` verifies ABI version 1 and Quick Look schema version 1 before
calling `umark_render_quicklook`. Markdown uses `Data.withUnsafeBytes`; the
document URL uses `withUnsafeFileSystemRepresentation`, so non-UTF-8 path bytes
do not pass through a Swift String. Both C outputs begin empty and are released
by `umark_buffer_free` from one `defer` on every success and error exit.

Swift copies each nonempty Rust buffer into `Data` before free. It never uses
`String(cString:)`, libc `free`, no-copy Data ownership, or a pointer after the
defer runs. A nonzero status becomes a typed `RustBridgeError`; no bridge code
logs the Markdown body, JSON, HTML, diagnostics, attachment data, or path.

## Payload validation

The decoder accepts only schema version 1. HTML must round-trip to UTF-8 and be
at most 16 MiB. The manifest may contain at most 32 entries. Every content ID
must have the exact ASCII form `umark-image-N`, duplicates are rejected, and
destinations containing NUL or more than 4 KiB are rejected. Diagnostics stay
as data and are never forwarded to a system logger.

The decoded HTML is the only body. `QuickLookReplyFactory` converts it to UTF-8
Data, sets `.utf8` string encoding and a bounded payload/file title, and maps
successful attachment data under the exact manifest CID. For a failed CID, it
replaces only the exact renderer-generated figure with a fixed category
placeholder built from escaped structured alt text. No destination, absolute
path, or raw NSError enters the HTML. The factory performs no file read in its
Quick Look data-creation closure; attachment work is complete before the reply
is returned.

## Attachment path authority

Resolution starts at the canonical form of
`documentURL.deletingLastPathComponent()`. Destination validation rejects
empty/oversized values, NUL, query, fragment, backslash, absolute paths,
schemes, empty components, literal/percent-decoded parent traversal, and
percent-encoded path separators.

The candidate's final component is inspected with public `lstat` and must be a
regular file, not a symlink, directory, socket, or device. Foundation resolves
intermediate symlinks, and `FileManager.getRelationship` must prove the
canonical target is contained by the canonical document directory. A symlink
that resolves outside the root is rejected. Resolution returns a device,
inode, size, and nanosecond modification identity without retaining or logging
a user-facing absolute path.

## Image loading

Image loading fails closed on the main thread and is intended for the
extension's background request lane. Each resolved file must be no larger than
16 MiB before read. The bytes are copied/mapped once, rechecked against the
pre-read size, and the same regular-file identity must still exist after read.

ImageIO sniffs actual content. Only PNG, JPEG, and WebP are allowed;
`CGImageSourceGetCount` must equal one, so animated WebP and other multi-frame
formats are rejected. Width and height metadata must be positive and multiply
without exceeding 16,777,216 pixels. GIF, SVG, AVIF, HEIC, corrupt data, and
unsupported types remain placeholders.

The loader caps the manifest at 32 and unique accepted bytes at 64 MiB. A
device/inode/size/mtime cache reuses one `Data` value when multiple CIDs refer
to the same unchanged canonical file and charges its bytes once. Every
descriptor produces an independent, bounded reason and one of `loaded`,
`unavailableInFinderSandbox`, `missing`, `rejected`, or `unsupported`. Cocoa
file-read permission error 257 and POSIX `EPERM`/`EACCES` map to the Finder
sandbox disposition without masking traversal, symlink, limit, animation,
type, or identity checks. One failure never discards another attachment. The
loader performs no network request and writes no file.

## Reply and error page

`QuickLookReplyFactory` builds a 900 × 700 HTML `QLPreviewReply` and
`QLPreviewReplyAttachment(data:contentType:)` values using public QuickLookUI,
UniformTypeIdentifiers, and ImageIO APIs. It does not create a WebView.

The error page uses a fixed complete HTML template and fixed CSP. Only the
file name and a category-level message appear. Both are HTML-escaped; the full
directory, Rust error text/backtrace, Markdown, and attachments are omitted.
Fixed Light/Dark CSS is local and contains no script or remote URL.

## Probe

`scripts/test-quicklook-core-probe.sh` strictly compiles the Core and
`QuickLookCoreProbe` as arm64/macOS-minos-14.0 against the single UmarkBridge
header and official Rust 1.97.1 static library. The Probe runs off the main
thread, reads the CommonMark, GFM, CJK, Emoji, Raw HTML, Front Matter, and Table
fixtures, exercises an exact 10 MiB document and invalid UTF-8, loads PNG/JPEG/
static WebP, checks CID reply mapping, and verifies safe missing-image
replacement while retaining successful CIDs.

The Probe also covers unknown schema, duplicate CID, HTML/count/NUL limits,
absolute/remote/temporary/traversal paths, directory targets, final and
escaping intermediate symlinks, missing images, animated WebP, pixel and byte
limits, total-byte accounting, canonical-data reuse, one-image failure
isolation, a raw non-UTF-8 document URL, error-page escaping, and repeated
buffer-owning FFI calls. It prints only a bounded summary beginning `QLCoreF1`.
