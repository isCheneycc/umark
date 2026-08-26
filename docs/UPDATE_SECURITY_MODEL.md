# Update Security Model

The Step 15E updater is a bounded integrity downloader, not an installer or a
publisher-authentication system.

## Trust boundary

The fixed GitHub repository and exact Release asset naming prevent ordinary
feed substitution. HTTPS protects transport. The manifest, checksum asset,
and downloaded DMG must agree on one lowercase SHA-256, which detects
truncation, corruption, and disagreement among Release assets.

SHA-256 here does **not** provide an independent publisher signature. It is
not Developer ID, Apple notarization, stapling, or a substitute for those
systems. An actor able to replace all assets and metadata at the GitHub
publisher boundary can replace all three matching hashes. The UI therefore
continues to describe the DMG as ad-hoc signed and unnotarized and never
claims Apple verification.

## Accepted inputs

- one fixed HTTPS latest-release endpoint;
- one fixed GitHub owner/repository;
- canonical stable semantic-version tags only;
- one exact GitHub Release page path;
- exactly the arm64 unnotarized DMG, SHA record, and JSON manifest;
- HTTPS GitHub asset URLs and HTTPS final redirects;
- bounded Release JSON (2 MiB), manifest (256 KiB), checksum (4 KiB),
  Release notes (64 KiB), and DMG (500 MiB).

There is no user-configurable repository, feed, URL, token, TLS stack, helper
process, shell download, or broad retry loop. HTTP downgrade, credentials,
ports, query/fragment-bearing metadata URLs, duplicate names, wrong state,
wrong architecture, symlink cache paths, unknown occupied files, and
identity changes are hard errors.

Release notes are rendered only as text. They do not execute Markdown HTML,
links, scripts, or downloaded content.

## Platform adapter

`umark-macos` is the only Objective-C boundary. It uses public ephemeral
NSURLSession data/download tasks and NSWorkspace. Completion blocks catch
Rust panics, complete once, bound bytes, expose status/final HTTPS metadata,
and never log response bodies or URL queries. Cancellation and timeouts call
the task's public cancel API. Download progress comes from actual
NSURLSessionTask byte counters; no percentage is fabricated.

The Quick Look Extension is not linked to update code and keeps its existing
Sandbox entitlements with no network client entitlement.

## Local file safety

The fixed per-user cache uses no configurable path. New directory components
receive mode `0700`. Identity and staged files use no-overwrite creation.
The precise staged file device/inode is retained for cleanup, so a replacement
path is refused rather than deleted. Publication is a no-overwrite hard link
followed by exact staged-name removal and a directory sync. A valid existing
DMG is reused only after identity refresh and full SHA-256 verification.

Umark never executes the DMG, writes `/Applications`, modifies the current
App, invokes `sudo`, clears quarantine, or performs Install and Relaunch.
Open DMG delegates only the user's explicit action to NSWorkspace.

## Future automatic installation

Automatic replacement/relaunch must not grow out of this downloader by
adding filesystem privileges. It should use a separately reviewed signed
updater framework with Developer ID, notarization, publisher signature,
rollback, and privileged-boundary design.
