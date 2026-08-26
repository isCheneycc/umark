# Step 13D Handoff: Finder Markdown Quick Look Extension

## Status and commits

Step 13D-R completes the Finder extension with the documented local-image
placeholder policy. It stops at this boundary: Step 14, DMG packaging,
Developer ID signing, notarization, and Release publication were not started.

Accepted predecessor commits:

```text
Step 13A  e2aa6fad8850cdcaa0ea0e6e62f86523607acf78
Step 13B  5ba6f865de1aaa2095e879875024aec0bff57ee7
Step 13C  cd12afb451e89e11af4463b036294ac339c5b4fd
```

Required Step 13D commit subject:

```text
feat(quicklook): add Finder Markdown preview extension
```

Resolve the completion SHA after commit with:

```bash
git log -1 --format=%H -- docs/STEP_13D_HANDOFF.md
```

## Sandbox resolution

`QLFilePreviewRequest` only provides authorization for the requested Markdown
file in the tested Finder Quick Look sandbox context. The extension has no
public directory-grant API for arbitrary relative image resources such as
`assets/image.png`. `QLPreviewReplyAttachment` requires the extension to first
obtain the image bytes; CID attachments do not expand filesystem access.

Apple's `NSFilePresenter.primaryPresentedItemURL` / `NSIsRelatedItemType`
related-item mechanism applies to same-path, same-basename sidecars with a
different extension. It does not authorize arbitrary Markdown image paths or
nested asset folders. The original reproduction and failure evidence remain
unchanged in `docs/BLOCKED_13D.md`; its resolution is a documented product-scope
adjustment, not a sandbox workaround.

Finder Quick Look therefore receives access to the Markdown file, not to
arbitrary related asset directories. A sandbox-denied local image becomes a
successful escaped placeholder containing its alt text, `Local image
unavailable in Finder Quick Look`, and `Open in Umark to view this image`.
The placeholder exposes no destination, absolute path, or raw sandbox error.
Missing, traversal, remote, temporary, unsupported, and other security
rejections retain their specific safe classifications. No image failure can
fail the whole preview.

The full Umark application continues to render authorized local images. The
renderer Attachment Manifest, schema-v1 payload, CID model, and Swift
`AttachmentResolver`, `AttachmentLoader`, and `QuickLookReplyFactory` remain
intact for explicitly accessible resources, Bundle fixtures, controlled hosts,
and future platform capabilities.

## Automated results

Accepted final gate:

```text
Workspace       1,170 unit/integration tests + 1 doctest, 0 failed
Swift Extension 11 tests, 0 failed
FFI             F1
QLPayload       QLPayloadF1
QLCore          QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4 bridgeCalls=101
QLFinderAuto    QLFinderAutoF1 body=passed localImages=placeholder network=disabled
```

The Extension test suite proves valid replies with empty attachments,
permission-denied local-image placeholders, escaped alt text, no path/error
disclosure, multiple inaccessible images, bounded failure counts, no network,
and the fixed error page. It also mechanically rejects broad entitlements,
App Group, `public.text`, WebKit/WebView, directory scope escalation, and
network APIs.

The Swift Core Probe continues to load explicitly accessible PNG, JPEG, and
static WebP fixtures, map exact CIDs, enforce attachment limits, reject
traversal and symlink escape, isolate missing images, reject animated WebP, and
free every Rust-owned buffer. Extension Bundle fixtures independently validate
PNG/JPEG/static-WebP ImageIO decode plus `QLPreviewReplyAttachment` CID wiring;
they are not evidence that arbitrary sibling images are readable in Finder.

## Built extension

```text
Host                         target/quicklook-dev/UmarkQuickLookDevHost.app
Extension                    Contents/PlugIns/UmarkQuickLook.appex
Host architecture            arm64
Extension architecture       arm64
Extension minimum OS         macOS 14.0
Supported UTI                net.daringfireball.markdown
QLIsDataBasedPreview         true
Extension identifier         io.umark.quicklook.devhost.preview
Signature                    ad-hoc; codesign --verify --deep --strict passed
pluginkit                    registered at the development product path
```

The complete extension entitlements are:

```text
com.apple.security.app-sandbox = true
com.apple.security.files.user-selected.read-only = true
```

There is no network entitlement, App Group, broad directory entitlement,
Downloads/Pictures access, temporary exception, or `public.text` wildcard.

## Finder acceptance

Finder Space preview was exercised with the Umark application not running:

| Capability | Result |
|---|---|
| Paragraph and H1-H6 | Passed |
| GFM table, lists, tasks, quote, code | Passed |
| Chinese and Emoji | Passed |
| Raw HTML | Inert — passed |
| Front Matter | Hidden — passed |
| Mermaid | Source fallback — passed |
| Local PNG/JPEG/WebP references | **Safe placeholder — by design** |
| Missing image | Safe placeholder — passed |
| Traversal image | Rejected placeholder — passed |
| Remote image | Not fetched — passed |
| Light appearance | Passed |
| Dark appearance | Passed |
| Exact 10 MiB Markdown | Passed; completion and explicit truncation notice |
| 10 MiB + 1 byte | Fixed safe error page — passed |
| Extension completion | Passed |
| Main app not running | Passed |

The local-image placeholders preserve alt text, do not expose a user path or
raw sandbox diagnostic, and do not turn `attachments=0` into an Extension
failure. Repeated warm/cold Finder previews completed without a crash.

## Manual and release status

Manual Finder QA on the current arm64 development host is complete for body,
GFM, image classifications, Light/Dark appearance, main-app-independent
operation, exact 10 MiB input, one-byte-over error handling, signing, and
registration. The built artifact's deployment metadata is macOS 14.0; a
physical macOS 14 runtime remains Release QA and is not inferred from that
metadata.

Known platform limitation: plain Markdown files cannot confer Finder Quick
Look sandbox access to arbitrary sibling or nested asset directories. Finder
local images therefore remain placeholders until Apple exposes appropriate
authorization or Umark adopts a separately approved packaged-document model.
The main app is unaffected.

Step 14 was not executed. DMG creation, Developer ID signing, notarization,
Apple submission, GitHub Release, and other publication work were not executed.
