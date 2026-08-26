# Step 13D Blocked: Finder Cannot Read Markdown Sibling Images

## Status

**Resolved by documented product-scope adjustment.**

The original stop record below is preserved as the evidence that informed the
Step 13D-R decision. Step 14 was not started.

The end-to-end `QLPreviewReplyAttachment` path cannot satisfy the required Finder image acceptance under the mandated sandbox boundary. The Swift core can construct CID attachments when it already has image bytes, but the real Finder extension receives access to the Markdown file only and cannot read sibling PNG, JPEG, or WebP files.

This triggers the Step 13D stop condition: the required Attachment CID flow does not work end to end in Finder.

## Environment

```text
macOS:       26.6.2 (25G83)
Xcode:       26.6 (17F113)
Rust:        rustc 1.97.1 (8bab26f4f 2026-07-14)
Architecture: arm64
Extension minos: 14.0
```

The extension is ad-hoc signed and registered as:

```text
io.umark.quicklook.devhost.preview
```

Its complete entitlements are:

```text
com.apple.security.app-sandbox = true
com.apple.security.files.user-selected.read-only = true
```

There is no network, App Group, Downloads, Documents, or broad directory entitlement.

## Minimal Reproduction

The uncommitted Step 13D worktree preserves the development host, extension, registration scripts, and Finder fixture:

```text
resources/quicklook/finder-qa.md
resources/quicklook/assets/ordinary.png
resources/quicklook/assets/ordinary.jpg
resources/quicklook/assets/ordinary.webp
```

1. Run `./scripts/register-quicklook-dev.sh`.
2. Ensure the Umark application is not running.
3. Select `resources/quicklook/finder-qa.md` in Finder and press Space.
4. Observe that the Markdown body renders, rejected traversal and remote images receive safe placeholders, but the valid local PNG, JPEG, and static WebP render as broken images.
5. Inspect the bounded lifecycle diagnostics without logging document contents, paths, or image bytes:

```bash
/usr/bin/log show --last 5m --info --debug --style compact \
  --predicate 'eventMessage CONTAINS[c] "Security scopes" OR eventMessage CONTAINS[c] "Preview completed attachments"'
```

Observed in a fresh independent directory:

```text
Security scopes document=false directory=false
Preview completed attachments=0 failures=4 categories=missingOrNotRegular=1,unreadableImage=3
```

The three `unreadableImage` results are the valid PNG, JPEG, and static WebP. The fourth failure is the intentional missing-image fixture.

## What Is Working

- Finder invokes the extension for the actual `net.daringfireball.markdown` UTI; `public.text` is not registered.
- The data-based extension renders HTML through system Quick Look without WebView or JavaScript.
- Paragraphs, H1-H6, CJK, Emoji, emphasis, lists, tasks, blockquotes, code, tables, inert raw HTML, Mermaid fallback, and long links render in Finder.
- Traversal and remote image destinations remain rejected and do not trigger network access.
- The host and extension are arm64, the extension has minos 14.0, and ad-hoc signing and `pluginkit` registration succeed.
- The Step 13C core probe can load the same ordinary image formats and construct `QLPreviewReplyAttachment` values when it runs outside the Finder extension sandbox.

## Root Cause

`QLFilePreviewRequest` exposes only the requested file URL. Starting security-scoped access on that URL and on a parent URL derived from it returns `false` in the extension. Finder nevertheless grants implicit access sufficient to read the requested Markdown file, but that grant does not cover sibling image files.

Apple's App Sandbox documentation says recursive access applies when the system grants a security-scoped URL for a directory. It also describes document-relative bookmarks for supporting files, but those bookmarks must be created while access exists and stored with the document. An arbitrary Markdown file supplies relative path strings, not directory authorization or stored security-scoped bookmark data.

Relevant public API documentation:

- <https://developer.apple.com/documentation/quicklookui/qlfilepreviewrequest>
- <https://developer.apple.com/documentation/quicklookui/qlpreviewreplyattachment>
- <https://developer.apple.com/documentation/security/accessing-files-from-the-macos-app-sandbox>

No public Quick Look API was found that upgrades a file-only preview request into read access for its containing directory.

## Rejected Workarounds

The following would violate the Step 13 requirements and were not implemented:

- broad absolute-path, Downloads, Documents, or full-disk access;
- a network entitlement or external image URL;
- `file:` URLs, WebView, JavaScript, or a private API;
- an App Group or dependency on launching the Umark application;
- writing attachment bytes to a temporary file;
- registering the extension for `public.text`.

## Required Decision Before Resuming

Step 13D can resume only if an Apple-supported way to grant the preview extension access to Markdown-related sibling files is identified, or the product requirements explicitly change the sandbox/storage model. Until then, the preserved implementation is a minimal reproduction, not a releasable Step 13D result.

No Step 13D handoff or commit was created. Nothing was pushed.

## Resolution Decision

The failure was confirmed as a Finder Quick Look sandbox access limitation for
plain Markdown documents that reference arbitrary sibling or nested resources.

Umark v0.1 completes Finder Quick Look with safe local-image placeholders. The
full application continues to render local images.

The existing attachment pipeline remains available for explicitly accessible
resources and future platform capabilities.

Apple's `NSFilePresenter.primaryPresentedItemURL` / `NSIsRelatedItemType`
mechanism applies to a declared secondary sidecar relationship, conventionally
the same path and basename with a different extension. It does not authorize
arbitrary Markdown image destinations or nested asset folders.

This resolution does not rewrite or invalidate the original failure log. It
changes the Finder product acceptance criterion from local-image rendering to
a successful escaped placeholder with no network, path disclosure, or expanded
filesystem authority.
