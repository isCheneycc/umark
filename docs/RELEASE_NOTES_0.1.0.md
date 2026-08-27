# Umark 0.1.0

> Umark 0.1.0 is distributed as an ad-hoc-signed, unnotarized Apple Silicon application.
>
> macOS may block the first launch. Follow the installation instructions to
> open it manually. Do not disable Gatekeeper globally.

Umark is an Apple Silicon-only Markdown editor for macOS 14 and later. A real
Apple Silicon macOS 14 runtime pass is still required before publication. The
download includes a SHA-256 file; verify it before opening the DMG. SHA-256 is
an integrity check, not an independent publisher signature.

Highlights:

- native GPUI editing, split editing/preview, and Finder Quick Look;
- local images render in the main application;
- Finder Quick Look shows a safe placeholder for local images because Finder
  grants the Extension access to the Markdown file, not arbitrary asset
  directories;
- remote images are never fetched;
- raw HTML remains inert and does not execute;
- GFM tables render, while Rich Editor routes Table and Raw editing to Split
  mode;
- source files above 2 MiB use the documented plain-highlighting fallback;
- crash Recovery, safe attachment import, and first-save temporary-attachment
  migration; and
- manual **Check for Updates…** only, with no launch/background check,
  automatic installation, or restart; and
- no WebView, cloud sync, network image loading, or automatic updater.

This build is not Apple-verified, notarized, Developer ID signed, or
Gatekeeper-approved. It is a local release candidate until physical QA, an
explicit version tag, and an explicitly authorized GitHub Release are
completed.
