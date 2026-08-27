# Changelog

## 0.1.0 — Unreleased

- Added the native Rust/GPUI Markdown application Bundle and production Quick
  Look Extension for Apple Silicon and macOS 14+.
- Added safe local attachment import, clipboard/Finder image insertion,
  Untitled Recovery, and atomic first-save attachment migration.
- Added bounded large-document fallbacks, reproducible performance gates, and
  deterministic stability soak coverage.
- Added ad-hoc signing, disposable LaunchServices/Quick Look installation
  checks, an unnotarized DMG with SHA-256/manifest, and GitHub CI/release
  workflow definitions.
- Added manual-only GitHub Release update checking and bounded verified DMG
  download without automatic installation, restart, or background checks.
- Froze the Release Candidate contract: Apple Silicon/macOS 14+, Finder local
  image placeholders, main-App local images, Source >2 MiB highlighting
  fallback, Rich Table/Raw Split fallback, and no cloud sync.
- Split publication into a private Tag/build stage and a separate exact-Tag
  manual `publish=true` stage.

This version remains a local candidate. It is not tagged, published,
Developer ID signed, notarized, or Gatekeeper-approved.
