# RC1 Automated Results

## Candidate

| Field | Result |
|---|---|
| Hosted Release run | `33035674685` |
| Event / input | `workflow_dispatch` / `publish=false` |
| Source commit | `f5abc789482457497fa2717a241c080b91442475` |
| Conclusion | `success` |
| DMG SHA-256 | `5c9d2ac3e60f8c0340686017100bc1ac311e25fd1391fe868ca942d89eb93aba` |
| Manifest commit | `f5abc789482457497fa2717a241c080b91442475` |
| App | arm64 / minos 14.0 / ad-hoc |
| Quick Look Extension | arm64 / minos 14.0 / ad-hoc |
| Markdown UTI | `net.daringfireball.markdown` |
| Notarized | false |

The first Hosted attempt, run `33035453895`, failed before compilation because
`release-dry-run.sh` redirected Cargo metadata into an absent `target/`
directory on a clean runner. Local runs had masked the defect with an existing
build directory. The fail-fast correction is
`f5abc789482457497fa2717a241c080b91442475`; it creates only that exact output
directory and changes no product behavior. The successful RC run is bound to
the corrected commit. The failed attempt uploaded no Artifact and is not RC1.

## Complete local gate

| Gate | Result |
|---|---|
| GPUI revision / dependency graph | Passed |
| Cargo metadata / check / fmt / clippy | Passed |
| Debug Workspace | Passed |
| Release Workspace | Passed |
| UpdateFixture | `F1` |
| FFI | `F1` |
| QLPayload | `F1` |
| QLCore | `F1`, fixtures=7, imageTypes=3, isolatedFailures=4 |
| QLFinderAuto | `F1`, body=passed, localImages=placeholder, network=disabled |
| Performance | `P1`, keyBenchmarks=8, structuralBudgets=passed |
| Stability quick soak | `F1`, repetitions=3 |
| App / Extension | arm64 / minos 14.0 |
| DMG | verified UDZO/HFS+, exact root, strict signature |
| ReleaseDryRun | `F1`, api=not-called, published=false |
| git diff check | Passed |

The performance gate now uses the committed source-equivalent Step 15D paired
baseline at `benchmarks/baselines/step15d-paired-preview-batch`. The runner
preflights all eight exact metric identities and numeric confidence fields
before doing expensive work. It no longer selects the first unrelated old
result found below `target/`. The 15% plus separated-confidence-interval rule
and every structural budget remain unchanged. The Step 14 baseline is not
overwritten.

## Hosted Artifact verification and smoke

`UmarkRCVerifyF1` passed the SHA/manifest/source binding, exact IDs and UTI,
arm64/minos-14 Mach-O checks, strict nested codesign, plain ad-hoc signatures,
notarized=false, exact DMG root, source/Development-Host/path rejection,
production updater endpoint, release notes, and Quick Look's two-key
network-disabled entitlement contract.

`UmarkRCSmokeF1` passed Hosted-artifact cold open, warm open, same-file tab
deduplication, production Open Folder through the native panel, one App
instance, isolated Application Support, guarded native termination, and
Quick Look registration while the App was stopped. The live endpoint returned
404 and was classified as `NoPublishedRelease` by the tested production
contract.

On macOS 26, `qlmanage -p -x` itself aborts in ExtensionFoundation with an
`NSInvalidArgumentException` for this data-based Extension. It is not used as
a release oracle. `QLFinderAutoF1` remains the automated body-rendering gate;
real Finder Space is explicitly manual Pending.

The local automation environment was Apple M4 Pro (`Mac16,7`), 24 GB RAM,
macOS 26.6.2. No serial number or other device identity is recorded.

## Not automated or approved

Gatekeeper visible first-open handling, visual quality, menu/mouse feel,
Chinese IME/candidate placement, Finder Space, and real Apple Silicon macOS
14 execution remain manual. No Tag or public GitHub Release exists.
