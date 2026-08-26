# Step 15E Handoff

## Scope and lineage

- Step 15A: `2f409fbf07b3e8dac1a8153907327fb4ffc97c57`
- Step 15B: `f1e5e62b365857b231ea942e8e1acdfb671e5acc`
- Step 15C: `5a2b5fa3beb2d163e782f258bbe41c572a956fbb`
- Step 15D: `a651ae53e8e970e324f21cff9f0011f99026cb8b`
- macOS 15 Hosted CI root-cause fix:
  `5a38a002a3013d70c248ad3eb9f156e3824959c0`
- final Hosted CI portability head:
  `574b38b1d734ef999449bfd2aed27fa6afd575d9`
- Preview benchmark reliability:
  `fe5be7f63e69608961fad89ace1e91a0ae52253c`
  (`test(perf): stabilize preview regression measurement`)
- native watcher test reliability:
  `060834e332fd0095dcc8fc6ad31e043f47fbc29b`
  (`test(workspace): stabilize native watcher timing`)
- Step 15E: run `git rev-parse HEAD` at this handoff's commit.

The CI-fix series preserves the public typed AppKit termination method and uses
an explicit arm64 method encoding only when macOS 15 does not register an
`NSApplicationDelegate` protocol object. The final CI-fix head passed Hosted CI
run [32991978278](https://github.com/isCheneycc/umark/actions/runs/32991978278)
for that exact SHA. CI, benchmark, and watcher-test reliability changes are
independent commits and contain no Step 15E Update Checker code.

## Delivered behavior

`Umark → Check for Updates…` starts one explicit check. There is no launch,
timer, or silent check/download. The fixed production endpoint is:

```text
https://api.github.com/repos/isCheneycc/umark/releases/latest
```

The current formal identity comes from `NSBundle.mainBundle`; a non-bundled
Cargo Debug process uses a marked Development identity. Version comparison is
`semver` 1.0.28, including `0.10.0 > 0.9.0`. GitHub `404` maps to
`NoPublishedRelease`; equal or older maps to UpToDate; the local 0.1.1 fixture
maps to UpdateAvailable; a higher `minimumMacOS` maps to Incompatible.

Only the exact arm64 unnotarized DMG, SHA record, and JSON manifest are
accepted. Known manifest fields, Release URL, stable tag, and uploaded state
are strict. Manifest/SHA/actual DMG must agree. The 500 MiB limit is enforced
from advertised and observed bytes. Cancel, timeout, quit, and stale results
cannot publish or replace a newer state.

The cache is `~/Library/Caches/Umark/Updates/<version>/`. Staged files publish
without overwrite and cleanup uses exact device/inode identity. A verified
cache can be reused only after refreshed manifest/SHA identity and a full DMG
hash.

Open DMG uses NSWorkspace after explicit user action. It does not install,
replace Umark.app, restart Umark, write `/Applications`, use `sudo`, mount and
copy, or clear quarantine. No token, document content, paths, filenames,
clipboard, Recovery ID, serial, workspace data, or telemetry ID is sent.
Quick Look retains no network entitlement.

Debug-only Developer fixtures cover No Published Release, Up to Date 0.1.0,
Update Available 0.1.1, checksum mismatch, and incompatible macOS. Release
builds do not expose this menu.

## Dependency boundary

- `semver = 1.0.28`, default features off, `std` only, used by `umark-app`.
- `objc2-foundation = 0.3.2` features: `NSArray`, `NSBundle`, `NSData`,
  `NSDate`, `NSError`, `NSFileManager`, `NSProcessInfo`, `NSString`, `NSURL`,
  `NSURLRequest`, `NSURLResponse`, `NSURLSession`, `block2`, and `std`.
- `block2 = 0.6.2` is a direct macOS edge but an already locked package
  identity.
- No reqwest, Tokio, async-std, ureq, curl subprocess, OpenSSL, custom TLS,
  WebView, Swift launcher, or Quick Look network code.

## Automated results

Final local command evidence was recorded immediately before the Step 15E
commit:

```text
CI-fix Hosted CI: success, run 32991978278, head 574b38b1d734
Final Step 15E Hosted CI: query the exact handoff commit after push
UpdateFixture: F1, tests=true, endpoint=fixed, assets=exact, sha=three-way
Debug Workspace: passed
Release Workspace: passed
FFI: F1
QLPayload: F1
QLCore: F1, fixtures=7, imageTypes=3, isolatedFailures=4, bridgeCalls=101
QLFinderAuto: F1, localImages=placeholder, network=disabled
Performance Gate: P1, keyBenchmarks=8, structuralBudgets=passed
Stability Quick Soak: F1, repetitions=3
ReleaseDryRun: F1, api=not-called, published=false
App / Extension: arm64, minos 14.0, ad-hoc signed
Bundle identity: version 0.1.0, build 54
DMG: verified UDZO/HFS+, arm64, minos 14.0, unnotarized
Quick Look entitlement: sandbox + user-selected read-only; no network
```

On 2026-08-27 the fixed live endpoint returned HTTP 404 and the production
classification was `NoPublishedRelease`. The 0.1.1 UpdateAvailable flow,
manifest validation, strict checksum record, actual DMG hash, 500 MiB limit,
cancel cleanup, cache publication, and stale-result rejection passed through
the deterministic local fixtures. The final performance report is
`target/performance-gate/20260826T182843Z-060834e332fd/summary.md`; Document was
272.71 us and the 1,024-query Preview batch was 45.75 us. The 15% threshold was
not changed and the Step 14 baseline was not overwritten.

The complete A/B/C evidence and the retained historical failures are in
`docs/PERFORMANCE_REGRESSION_15E.md` and `docs/BLOCKED_15E.md`. The performance
resolution is `Historical environment drift; paired source-equivalent
comparison passed.`

## Manual status and limits

Automated state tests cover all presentation-state copy, inert note data,
duplicate-click handling, stale generations, cancellation, and application-
scoped dialog reopening. The dialog consumes the existing semantic Shell
palette, but final visual keyboard, Light/Macchiato, progress, Open DMG, and
Reveal in Finder review remains manual pending unless separately recorded
after a physical App run.

Known limits: the downloaded DMG is ad-hoc signed and unnotarized; SHA-256 is
integrity, not an independent publisher signature; no public Release exists
until separately approved; no automatic install/restart; no cache retention
policy beyond safe same-version reuse in this step.

No tag was created, no GitHub Release was published, no notarization or
Developer ID work was performed, and Step 16 was not executed.
