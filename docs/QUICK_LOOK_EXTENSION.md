# Quick Look Preview Extension

Step 13D delivers `UmarkQuickLook.appex`, a data-based Markdown Preview
Extension, embedded in `UmarkQuickLookDevHost.app` for development registration.
The Host is not the final Umark application bundle; Step 15 owns final product
integration and packaging.

## Product layout

```text
macos/UmarkQuickLook.xcodeproj
macos/Config
macos/UmarkQuickLook
macos/UmarkQuickLookCore
macos/UmarkQuickLookDevHost
macos/UmarkQuickLookTests
```

The extension is Swift, arm64-only, and targets macOS 14.0. Its data-based
principal class is `UmarkQuickLook.PreviewProvider`. Final built metadata is
audited for:

```text
NSExtensionPointIdentifier = com.apple.quicklook.preview
QLIsDataBasedPreview = true
QLSupportedContentTypes = [net.daringfireball.markdown]
```

## Request lifecycle

`PreviewProvider` accepts the async macOS 14-compatible Quick Look request,
then dispatches the bounded Markdown read, Rust bridge, payload decode,
attachment classification, and reply preparation off the main thread. Exactly
one prepared reply resumes the checked continuation. File I/O never occurs in
the `QLPreviewReply` data callback.

A document-level failure becomes a fixed escaped error page. Per-image failure
remains inside a successful reply and never calls the document failure path.

## Attachment dispositions

The reusable Swift Core reports one bounded disposition per considered CID:

```text
loaded
unavailableInFinderSandbox
missing
rejected
unsupported
```

Foundation file-read permission error 257 and POSIX `EPERM`/`EACCES`, including
bounded underlying-error chains, map to `unavailableInFinderSandbox`. This
classification does not replace lexical traversal, canonical containment,
symlink, regular-file, byte, animation, type, pixel, or identity checks.

For a failed CID, the reply factory replaces only the renderer-generated
`<figure>` carrying that exact CID. It uses the structured descriptor's escaped
alt text and a fixed category message. It never embeds the destination or raw
NSError. Multiple failures still produce one valid HTML reply, and retained
failure/disposition counts cannot exceed the 32-entry manifest limit.

## Finder sandbox constraint

Finder authorizes the requested Markdown file, not arbitrary sibling or nested
asset directories. A parent URL derived from the request does not inherit a
directory security scope. The production extension does not retry or attempt
to expand this authorization.

The following workarounds are intentionally absent:

- Downloads, Desktop, Pictures, Documents, absolute-path, or full-disk access;
- App Group, helper, XPC bypass, private sandbox API, or container copies;
- network entitlement, external image URL, WebView, or JavaScript;
- `NSFilePresenter` related-item claims for arbitrary Markdown paths.

Apple related-item access models declared, coordinated sidecars. An arbitrary
Markdown destination such as `assets/diagram.png` is not a same-path,
same-basename sidecar with a different extension and cannot use that mechanism.

## Bundle CID fixtures

The extension embeds fixed `ordinary.png`, `ordinary.jpg`, and
`ordinary.webp` resources solely for automated verification. The Swift tests
load these explicitly accessible Bundle bytes through `AttachmentLoader`,
construct `QLPreviewReplyAttachment` values, and prove exact CID dictionary
matching.

This test does not claim that Finder can read an adjacent Markdown image.

## Entitlements

The complete Extension entitlement set is:

```text
com.apple.security.app-sandbox = true
com.apple.security.files.user-selected.read-only = true
```

The automated gate rejects network client/server, App Group, read-write user
files, Downloads access, temporary file exceptions, and broad Mach lookup
exceptions. Built metadata is also rejected if it contains `public.text`.

## Build, signing, and registration

`scripts/build-quicklook-rust.sh` uses official rustup Rust 1.97.1, an isolated
`target/quicklook-rustup-1.97.1` directory, arm64, and
`MACOSX_DEPLOYMENT_TARGET=14.0`. `scripts/build-quicklook.sh` creates:

```text
target/quicklook-dev/UmarkQuickLookDevHost.app
```

The Host, embedded extension, and nested Mach-O use consistent ad-hoc
development signatures. `codesign --verify --deep --strict` is mandatory.
This signature is not a final Gatekeeper-friendly release signature.

`scripts/register-quicklook-dev.sh` registers the Development Host with
`pluginkit` and resets Quick Look discovery without installing into
`/Applications`, requesting `sudo`, or unconditionally killing Finder.

No notarization, Developer ID signing, DMG, or release publication occurs in
Step 13D.
