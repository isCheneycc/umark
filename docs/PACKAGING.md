# Packaging

## Pipeline boundary

Umark packaging is staged so that each artifact boundary can be inspected
before the next state change:

```text
Rust Release + Quick Look Release
→ unsigned Umark.app
→ ad-hoc signed Umark.app
→ unnotarized DMG
→ local release dry run
```

`make app` and `make inspect-app` implement the first boundary. `make sign-app`
and `make verify-app` rebuild, sign nested-first, verify exact permissions,
record expected Gatekeeper rejection, and simulate quarantine on a separate
copy. `make dmg` and `make verify-dmg` create and mount-verify the fixed-name
UDZO HFS+ image, checksum, and manifest. Release dry run remains a later
boundary.

The formal product identifiers are:

- App: `io.github.ischeneycc.umark`
- Quick Look Extension: `io.github.ischeneycc.umark.quicklook`

The artifact is arm64-only, version 0.1.0, and requires macOS 14.0. Release
builds use official rustup Rust 1.97.1 and locked dependencies. The app is the
Rust GPUI executable itself; no native launcher wraps it.

Step 15B ad-hoc signs and runs disposable LaunchServices/PluginKit integration
without writing `/Applications`. It does not create a DMG or tag, publish a
GitHub Release, use Developer ID, enable hardened runtime, or invoke
notarization tools. Signing remains an explicit step, not a side effect of
Bundle assembly.

Step 15C copies that exact signed App into an installation image containing
only `Umark.app` and `Applications -> /Applications`. It creates a fixed
SHA-256 record and path-free JSON manifest, refuses replacement without an
explicit `--force`, and verifies quarantine propagation plus expected
Gatekeeper rejection on temporary copies. It still does not tag, publish,
notarize, staple, or bypass Gatekeeper.

Step 15D applies the same scripts on an arm64 `macos-15` GitHub runner. CI is
read-only and uploads private Workflow Artifacts. Release build-only is the
default; publication requires an existing, exact version tag and
`gh release create --verify-tag`. The local `make release-dry-run` force-
replaces only the exact ignored candidate artifacts, validates their new
source identity, and never calls GitHub or changes refs.

All destructive staging operations are limited to the exact
`target/distribution/Umark.app` identity. Packaging scripts do not write to
`/Applications` and do not request administrator privileges.
