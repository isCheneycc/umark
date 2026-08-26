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

`make app` and `make inspect-app` implement the first boundary. Later targets
are reserved for signing, verification, DMG construction, DMG verification,
and release dry run; their scripts are added only in their corresponding
independent steps.

The formal product identifiers are:

- App: `io.github.ischeneycc.umark`
- Quick Look Extension: `io.github.ischeneycc.umark.quicklook`

The artifact is arm64-only, version 0.1.0, and requires macOS 14.0. Release
builds use official rustup Rust 1.97.1 and locked dependencies. The app is the
Rust GPUI executable itself; no native launcher wraps it.

Step 15A does not sign, install, create a DMG, create a tag, publish a GitHub
Release, use Developer ID, or invoke notarization tools. App signing is not an
implicit side effect of Bundle assembly.

All destructive staging operations are limited to the exact
`target/distribution/Umark.app` identity. Packaging scripts do not write to
`/Applications` and do not request administrator privileges.
