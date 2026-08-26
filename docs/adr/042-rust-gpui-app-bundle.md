# ADR 042: Rust GPUI Application Bundle

## Status

Accepted for Umark 0.1 packaging.

## Context

The Cargo application was executable during development but was not a formal
macOS Bundle. Distribution needs stable LaunchServices identity, Markdown file
association, the existing Quick Look Extension, the real icon and notices,
and a reproducible Release build that runs independently of the checkout.

The UI welcome surface also resolved its icon through
`CARGO_MANIFEST_DIR` at runtime, and the application had not connected GPUI's
public macOS open-URL callback to the document shell. Copying more repository
resources or adding a launcher would conceal those product-boundary defects.

## Decision

`umark-app` remains the sole main executable and is copied as
`Umark.app/Contents/MacOS/Umark`. The stable App and Extension identifiers are
`io.github.ischeneycc.umark` and
`io.github.ischeneycc.umark.quicklook`. The app registers only the Markdown
UTI and five Markdown extensions with Alternate handler rank.

The welcome icon is compiled into the Rust binary. A bounded asynchronous
queue connects GPUI `application:openURLs:` events to the existing document
path preparation lane after the window is ready. Only decoded local file URLs
enter that lane; unsupported schemes are observable diagnostics.

The Quick Look target is built in Release configuration from the existing
single Swift Core and Rust FFI sources, then embedded exactly once. Its Finder
sandbox and local-image-placeholder policy do not change.

The Bundle version is 0.1.0 and its deterministic numeric build is the Git
commit count. Repository paths are remapped in Release Rust artifacts and the
inspection gate scans the complete Bundle for the checkout path.

## Consequences

The unsigned Step 15A Bundle is independently inspectable and has no current
directory or repository resource dependency. Cold and warm file-open events
share normal document safety checks. Stable Bundle identifiers now constrain
future compatibility decisions.

Signing, LaunchServices installation checks, DMG construction, notarization,
and publication remain distinct later decisions. The application still has no
project LICENSE; only the existing third-party notices are bundled.
