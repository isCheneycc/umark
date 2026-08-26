# Umark Application Bundle

## Formal product identity

The production application is `Umark.app` with Bundle Identifier
`io.github.ischeneycc.umark`. Its embedded data-based Preview Extension is
`io.github.ischeneycc.umark.quicklook`. The identifiers are stable product
identity and are distinct from the retained Quick Look Development Host
identifiers.

Version 0.1.0 is built for arm64 with a macOS 14.0 minimum deployment target.
`CFBundleVersion` is the numeric result of `git rev-list --count HEAD` at build
time. No timestamp or random value participates in the Bundle identity.

## Build contract

Run `make app` from any directory containing the repository checkout, or call
`scripts/build-app.sh` by absolute path. The script uses official rustup Rust
1.97.1 and an isolated Cargo target at
`target/app-rustup-1.97.1/aarch64-apple-darwin/release`. The result is:

```text
target/distribution/Umark.app/
└── Contents/
    ├── Info.plist
    ├── MacOS/Umark
    ├── Resources/Umark.icns
    ├── Resources/THIRD_PARTY_NOTICES.md
    └── PlugIns/UmarkQuickLook.appex
```

The Cargo `umark-app` executable is copied directly to `Contents/MacOS/Umark`.
There is no Swift or Objective-C launcher. The welcome icon is compiled into
the Rust binary, so the product does not read the repository at runtime.
Release builds remap repository source paths and inspection rejects repository
absolute paths and user/Homebrew dynamic-library dependencies.

The App Bundle built in Step 15A is deliberately unsigned. Signing and
installation verification are separate packaging stages.

## Markdown registration and opening

The application declares `net.daringfireball.markdown` as an Editor with
`LSHandlerRank=Alternate` for `.md`, `.markdown`, `.mdown`, `.mkd`, and
`.mkdn`. It does not claim `public.text` and does not make itself the default
handler.

GPUI's public `application:openURLs:` lane feeds an ordered application queue.
Only `file:` URLs are decoded. Unicode and percent-encoded spaces are
preserved, and every resulting path enters the same background regular-file,
Markdown-extension, symlink, canonical-path, and generation checks as the
native Open panel. The queue retains cold-launch events until the window and
document shell are ready and also accepts warm-launch events.

## Embedded Quick Look contract

The production Extension reuses the single existing Swift Core and FFI
pipeline in Release configuration. It remains arm64/minos 14.0, data-based,
Markdown-specific, sandboxed with user-selected read-only access, and without
network, App Group, broad directory entitlement, WebView, or `public.text`.
Finder local images remain safe placeholders by design.

Run `make inspect-app` after a build. Inspection validates the final generated
plists, structure, identifiers, version/build, architecture/minimum OS,
document types, dylibs, icon representations, embedded Extension policy, and
absence of Development Host or repository identities.

Umark currently has no project LICENSE file. The build does not invent one;
the existing third-party notices are distributed in the Bundle.
