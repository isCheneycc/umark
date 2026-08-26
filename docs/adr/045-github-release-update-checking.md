# ADR 045: GitHub Release Manual Update Checking

- Status: Accepted
- Date: 2026-08-26

## Context

Umark 0.1 ships an ad-hoc-signed, unnotarized arm64 DMG. Users need an honest
way to discover and download a later candidate, while the product must not
silently network, install, replace the running App, widen Quick Look
entitlements, or introduce a second HTTP/TLS runtime.

The first public `v0.1.0` Release does not yet exist, so implementation and
UpdateAvailable acceptance cannot depend on the live endpoint.

## Decision

Adopt a manual-only application-scoped coordinator with injected
`UpdateReleaseSource`, `UpdateTransport`, and `UpdateDownloadTransport`.
Production uses one fixed GitHub latest endpoint and a public NSURLSession
adapter in `umark-macos`; tests and the Debug Developer menu use local
fixtures.

`umark-app` owns semantic versions, GitHub JSON, exact asset selection,
manifest/checksum/DMG validation, generations, cancellation, cache
publication, and lifecycle. `umark-ui` owns only actions and presentation.
No update code enters document, Markdown, workspace, editor, FFI, or Quick
Look crates.

Pin `semver` 1.0.28 with default features off and `std` on only for
`umark-app`. Reuse locked serde, serde_json, sha2, dirs, objc2, Foundation,
and AppKit packages. Enable only the Foundation features required by existing
file integration and the new NSBundle/NSProcessInfo/NSURLSession boundary.

Accept only canonical stable tags and exactly three versioned arm64
unnotarized assets. Require strict known manifest fields and a three-way
SHA-256 match. Cache below the macOS Caches directory with no symlink
following, no overwrite, exact staged-file cleanup, a 500 MiB ceiling, and
stale-generation rejection.

Treat GitHub `404` as `NoPublishedRelease`, never `UpToDate`. Render Release
notes as inert bounded text. Opening a verified DMG remains an explicit
NSWorkspace action and performs no installation.

## Consequences

The application can safely check and download without a GitHub token or user
content. Debug fixtures provide deterministic pre-release acceptance. Closing
the dialog does not lose an application-scoped download; application quit
cancels and waits for bounded staged-file cleanup.

SHA-256 establishes asset consistency, not independent publisher identity.
The current candidate remains ad-hoc signed and unnotarized. Automatic
installation, restart, quarantine changes, Sparkle, Developer ID, and
notarization remain outside this decision. A future automatic installer must
use a signed updater framework rather than extending this downloader's
privileges.
