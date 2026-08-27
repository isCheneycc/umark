# Step 16B Handoff — Umark 0.1.0 RC1

## Scope and commits

- Step 16A: `d5675143ae08412d6cf95fe2e3412fc27637b469`.
- Clean-run Release blocker correction:
  `f5abc789482457497fa2717a241c080b91442475`.
- Step 16B subject: `test(release): validate Umark 0.1.0 release candidate`.
- Resolve the Step 16B SHA with:
  `git log -1 --format=%H --grep='^test(release): validate Umark 0.1.0 release candidate$'`.

The correction was required after Hosted run `33035453895` proved a fresh
checkout had no `target/` directory before the dry-run metadata redirect. It
is intentionally separate, one line, and product-neutral. RC1 therefore uses
the corrected source commit `f5abc789482457497fa2717a241c080b91442475`, not the failed Step 16A-only
attempt. No failed-run Artifact exists.

## Hosted RC1

- Release Workflow run: `33035674685`.
- Trigger: `workflow_dispatch`, `ref=main`, `publish=false`.
- Head: `f5abc789482457497fa2717a241c080b91442475`.
- Conclusion: success.
- Artifact: `Umark-v0.1.0-arm64-unnotarized`.
- DMG SHA-256: `5c9d2ac3e60f8c0340686017100bc1ac311e25fd1391fe868ca942d89eb93aba`.
- Manifest commit: `f5abc789482457497fa2717a241c080b91442475`.
- Download: `target/release-candidate/rc1/`; local distribution was not
  overwritten.
- No GitHub Release API path ran; publish Job was skipped.

## Product identity and security

- App: `io.github.ischeneycc.umark`, arm64, minos 14.0.
- Extension: `io.github.ischeneycc.umark.quicklook`, arm64, minos 14.0.
- UTI: `net.daringfireball.markdown` only; no `public.text` wildcard.
- Both products: plain ad-hoc signatures; strict deep verification passed.
- Manifest: notarized=false.
- Main App entitlements: none.
- Extension entitlements: App Sandbox plus user-selected read-only only; no
  network, App Group, broad-directory, write, or debug entitlement.
- DMG: read-only compressed UDZO/HFS+, root exactly App + Applications link.
- No Development Host, source, user/Homebrew dylib, WebView, Apple secret,
  Developer ID, or notarization surface.
- Production updater contains only the fixed GitHub endpoint; Release build
  has no Debug fixture menu.

## Automated results

- Debug and Release Workspace: passed.
- UpdateFixture / FFI / QLPayload / QLCore / QLFinderAuto: F1.
- Performance: P1, eight paired key metrics and structural budgets passed.
- Stability quick soak: F1, three Quick Look/FFI repetitions.
- ReleaseDryRun: F1, `api=not-called`, `published=false`.
- Hosted source-bound Artifact verifier: F1.
- Hosted RC smoke: F1 — cold/warm/dedup, Open Folder, native termination,
  production Quick Look registered while App off, live 404 classified
  `NoPublishedRelease`.
- QA package: 14 Markdown files, PNG/JPEG/WebP, nested resource, CRLF, Source
  >2 MiB, exact 10 MiB.

`qlmanage -p -x` is not used as a product gate because the macOS 26 system
tool itself aborts in ExtensionFoundation for this data-based Extension.
Automated body rendering remains `QLFinderAutoF1`; Finder Space remains manual.

## Manual and stop boundary

All visual, IME, Gatekeeper, Finder Space, and macOS 14 runtime items remain
Pending. Step 16C prepares exactly 150 manual items without claiming any
manual pass. RC1 construction created no Tag or Release and performed no
Developer ID signing or notarization.
