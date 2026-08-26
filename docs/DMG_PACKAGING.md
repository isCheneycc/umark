# DMG Packaging

## Artifact contract

Umark 0.1.0 is packaged locally as:

```text
target/distribution/Umark-v0.1.0-arm64-unnotarized.dmg
```

The image is a compressed, read-only `UDZO` HFS+ image. Its root contains
exactly the signed `Umark.app` and `Applications -> /Applications`. It does
not contain source, Cargo output, test fixtures, the Quick Look Development
Host, or checkout paths.

The image deliberately says `unnotarized` in its filename. It contains an
ad-hoc-signed arm64 application with a macOS 14.0 minimum deployment target;
it is not a Developer ID, notarized, stapled, or Gatekeeper-approved release.

## Build boundary

Build and verify the nested-signed App first, then create the image:

```bash
make sign-app
make verify-app
make dmg
make verify-dmg
```

`scripts/build-dmg.sh` stages only beneath `target/dmg-staging`, copies the
already signed App without modifying it, creates the Applications link, and
uses Apple's `hdiutil`. It never writes `/Applications` and never uses `sudo`.

Existing DMG, checksum, or manifest artifacts are not overwritten. A caller
must pass `scripts/build-dmg.sh --force` explicitly to replace those exact
files below `target/distribution`. Interrupted builds clean only the exact
staging identity and any incomplete exact DMG output.

## Verification

`scripts/verify-dmg.sh` performs all of these checks:

- `hdiutil verify` and read-only mounting;
- UDZO image format and HFS+ filesystem;
- exact root App and `/Applications` symlink;
- deep strict nested code signatures;
- arm64 App and Extension with minos 14.0;
- production Bundle identifiers and Markdown UTI;
- checksum and Release Manifest identity;
- absence of source, Development Host, sensitive user paths, and unexpected
  root content; and
- safe detach on success, error, or interruption.

`scripts/quarantine-release-smoke.sh` operates only on temporary copies. It
adds a quarantine attribute to the copied DMG, proves propagation to a copied
App, verifies the signature remains intact, and requires Gatekeeper to reject
the ad-hoc, unnotarized App. It never launches the App or bypasses Gatekeeper.
