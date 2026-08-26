# Release Artifacts

## Local 0.1.0 candidate

Step 15C produces four ignored local artifacts:

| Artifact | Purpose |
|---|---|
| `target/distribution/Umark.app` | Ad-hoc-signed production App Bundle |
| `target/distribution/Umark-v0.1.0-arm64-unnotarized.dmg` | Read-only HFS+ installation image |
| `target/distribution/Umark-v0.1.0-arm64-unnotarized.dmg.sha256` | Fixed-basename SHA-256 record |
| `target/distribution/Umark-v0.1.0-arm64-unnotarized.json` | Machine-readable build identity |

The checksum file has exactly this shape:

```text
<64-lowercase-hex-digits>  Umark-v0.1.0-arm64-unnotarized.dmg
```

Verify it from `target/distribution` with `shasum -a 256 -c` or run
`make verify-dmg`.

## Manifest

The JSON manifest records product, version, exact source commit,
architecture, minimum macOS, signing/notarization state, both Bundle
identifiers, the Quick Look UTI, DMG basename, and SHA-256. It never records a
user path, checkout path, machine name, signing identity, or Apple secret.

The manifest commit identifies the commit used to build the local artifact.
Because generated artifacts are ignored, rebuilding after a source commit
intentionally changes both the build number/commit identity and the DMG hash.

These are local candidate artifacts only. Step 15C does not create a Git tag,
upload a Workflow Artifact, publish a GitHub Release, notarize, or staple.

## Update checker contract

Step 15E selects exactly the three published DMG/SHA/JSON basenames above for
the accepted Release version. Missing, duplicate, non-uploaded, differently
named, non-arm64, or oversized assets fail closed. The manifest SHA, strict
single-line SHA asset, and actual DMG bytes must agree before the no-overwrite
cache publication. This is integrity verification, not an independent
publisher signature, Developer ID, or notarization.
