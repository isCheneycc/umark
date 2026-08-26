# Step 15A Handoff — Formal Umark Application Bundle

## Scope and commit

- Baseline: `0f1b057ba21619807ef475a719b66177f8b2516e`.
- Subject: `build: add final Umark application bundle`.
- Resolve the independent Step 15A SHA after checkout with:
  `git log -1 --format='%H' --grep='^build: add final Umark application bundle$'`.
- Output: `target/distribution/Umark.app`.

## Product identity and structure

- App Bundle Identifier: `io.github.ischeneycc.umark`.
- Quick Look Bundle Identifier: `io.github.ischeneycc.umark.quicklook`.
- Version: 0.1.0.
- Build number: deterministic numeric `git rev-list --count HEAD` at build
  time.
- App executable: Cargo Release binary copied as `Contents/MacOS/Umark`; no
  Swift/Objective-C launcher.
- Architectures: App arm64; Extension arm64.
- Minimum OS: App 14.0; Extension 14.0.
- Resources: the validated `Umark.icns` and `THIRD_PARTY_NOTICES.md` only at
  the App resource level.
- Quick Look Extension is embedded exactly once; the Development Host is not
  embedded.

Umark has no project LICENSE file. None was invented. Third-party notices are
still included in the Bundle.

## Runtime and file-opening correction

The welcome icon no longer reads a `CARGO_MANIFEST_DIR` repository path; its
PNG bytes are compiled into the application. Both application and FFI Release
builds remap the checkout path, and complete-Bundle inspection rejects the
repository absolute path, user/Homebrew dylibs, Cargo debug dependencies, and
Development Host identity.

GPUI's public macOS `application:openURLs:` callback now uses an ordered
asynchronous queue. Cold-launch URLs wait until the Umark window exists; warm
events use the same queue. File URLs preserve Unicode and spaces and flow into
the existing symlink/regular-file/Markdown/canonical-path/background intent
checks. Non-file and malformed URLs are rejected with observable diagnostics.

## Document and Quick Look policy

- UTI: `net.daringfireball.markdown`.
- Extensions: `md`, `markdown`, `mdown`, `mkd`, `mkdn`.
- Role/rank: Editor / Alternate.
- `public.text`: absent.
- Quick Look remains data-based, sandboxed with user-selected read-only
  access, no network, no App Group, no broad directory access, no WebView, and
  Finder local-image safe placeholders.

## Independent verification

- `cargo test -p umark-app --locked`: 55 passed.
- `cargo test --workspace --locked`: 1,186 passed; 23 explicit soak or
  diagnostic tests ignored.
- Locked Workspace check and warning-denied Clippy: passed.
- GPUI revision and internal crate dependency guards: passed.
- Quick Look Swift/Extension regression gate:
  `QLFinderAutoF1 body=passed localImages=placeholder network=disabled`.
- `make app`: passed.
- `make inspect-app`: `UmarkAppInspectF1`.
- Inspection from a non-repository current directory: passed.
- App/Extension arm64 and minos 14.0: passed.
- Generated App/Extension plists and Markdown registration: passed.
- App icon conversion and ten required icon representations: passed.
- Notices present, exactly one Extension, no Development Host: passed.
- No Homebrew/user/debug dylib or repository absolute path: passed.
- `git diff --check`: passed.

## Boundary

The Step 15A artifact is unsigned. Ad-hoc signing, LaunchServices and install
verification are Step 15B. No `/Applications` path, tag, public Release,
Developer ID, notarization, DMG, push, or Step 16 operation was performed.
