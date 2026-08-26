# ADR 039: Data-based Finder Quick Look extension

- Status: Accepted
- Date: 2026-08-26

## Context

Umark needs Finder previews for saved Markdown without launching the main
application, using a WebView, enabling JavaScript, or requesting a network.
The accepted Rust renderer and FFI already produce bounded HTML plus a CID
attachment manifest, and the Swift Core can resolve explicitly accessible
static PNG, JPEG, and WebP.

Finder's tested Quick Look sandbox grants the extension enough access to read
the requested Markdown file but not arbitrary sibling or nested image paths.
`QLPreviewReplyAttachment` accepts bytes already owned by the extension; CID
mapping does not grant filesystem access.

## Decision

Ship an arm64, macOS-14 data-based Preview Extension embedded in a
development-only Host. Register only `net.daringfireball.markdown` and keep
the exact App Sandbox plus user-selected read-only entitlements.

Run bounded document reading, Rust FFI rendering, payload decoding, attachment
classification, and reply preparation on a background lane. Preserve the
renderer attachment manifest and the Swift resolver/loader/reply factory.

Classify file permission denial as `unavailableInFinderSandbox` without
changing traversal, symlink, regular-file, type, animation, byte, pixel, or
identity rejection. Replace each failed renderer-generated CID figure with a
fixed escaped placeholder. A Finder local image is therefore a successful
placeholder by product design, while explicitly accessible Bundle/Core Probe
fixtures continue to prove CID and decoder correctness.

Do not use `NSFilePresenter` related-item access. That mechanism models a
declared supporting-file relationship, conventionally same-directory and
same-basename with a different extension. Markdown permits arbitrary relative
paths and nested asset folders, which do not match that model.

## Consequences

- Finder renders Markdown, GFM, CJK, Emoji, tables, code, inert raw HTML, and
  explicit safe fallbacks without the Umark application running.
- Finder does not render arbitrary local Markdown images; it preserves escaped
  alt text and tells the person to open Umark.
- `attachments=0` is a valid successful reply.
- The full Umark application continues to render local attachments using its
  established resource lane.
- Future package formats or platform-granted directories can reuse the same
  manifest, resolver, loader, and CID reply path.
- The Development Host uses ad-hoc signing only and is not a final release.
- macOS 14 runtime validation remains Release QA when development occurs on a
  newer macOS host.

## Rejected alternatives

- Parent-directory security-scope derivation: Finder did not grant that scope.
- `NSIsRelatedItemType`: does not model arbitrary Markdown resource paths.
- Downloads/Desktop/Pictures/Documents, full-disk, or temporary-exception
  access: violates least privilege.
- App Group, helper, XPC bypass, container copy, or main-app dependency:
  expands authority and lifecycle coupling.
- Remote URLs or network entitlement: violates offline preview policy.
- WebView, JavaScript, private sandbox API, Finder injection, or a nonsandboxed
  extension: violates the security architecture.
- Removing the manifest/CID path: would break the accepted Core Probe and
  prevent reuse for explicitly accessible resources.
