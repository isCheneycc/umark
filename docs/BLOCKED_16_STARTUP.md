# Step 16 Startup Investigation

## Resolution status

**Resolved test-object identity mismatch; the overall manual release gate
remains Pending.**

The reported startup abort did not come from the Hosted RC1 App. The crash
report and the local staging App share Mach-O UUID
`F4149A49-93C5-35A3-BD33-85E61F70A391`; the exact App from the Hosted RC1 DMG
has UUID `616B6426-1960-35BA-A856-BD6D917405F6`. Version `0.1.0` and Build
`57` were insufficient to distinguish those two binaries.

After correcting the test object, the exact Hosted RC1 App started normally
from Finder and from its direct executable, with both real and isolated
Application Support. No product startup code was changed because the task
explicitly requires correcting a non-Hosted test object before changing the
product.

## Candidate identity

| Field | Observed value |
|---|---|
| Hosted Release run | `33035674685` (`publish=false`) |
| Manifest commit | `f5abc789482457497fa2717a241c080b91442475` |
| RC1 DMG SHA-256 | `5c9d2ac3e60f8c0340686017100bc1ac311e25fd1391fe868ca942d89eb93aba` |
| Version / Build | `0.1.0` / `57` |
| Hosted RC1 executable UUID | `616B6426-1960-35BA-A856-BD6D917405F6` |
| Hosted RC1 executable SHA-256 | `517cd78d0d5f006ae0f0e90cc6bf7552c67edd2e34b2842c21ce647149376c70` |
| Crash-report executable UUID | `F4149A49-93C5-35A3-BD33-85E61F70A391` |
| Matching local App | `target/distribution/Umark.app` |
| Corrected tested App | Exact `Umark.app` copied from the read-only Hosted RC1 DMG |
| Host | Mac16,7, Apple M4 Pro, macOS 26.6.2 (`25G83`) |

`scripts/verify-startup-test-identity.sh` now compares the tested executable's
UUID and SHA-256 with the App mounted from the checksum- and manifest-bound
Hosted DMG. It accepts the exact Hosted RC1 copy and rejects the local staging
App even though both display the same version and Build.

## Original failure evidence

The newest retained report is `Umark-2026-08-27-133923.ips`. It launched at
13:39:18 and was captured about 2.27 seconds later. The report records
`EXC_CRASH (SIGABRT)`, Abort trap 6, on thread 0. Its relevant stack is:

```text
abort
panic_with_hook
panic_cannot_unwind
gpui_macos::window::handle_view_event
AppKit event delivery
```

Classification: **S2 — Rust panic/abort**. A panic reached an Objective-C/AppKit
callback boundary that cannot unwind. This is not classified as a native S1
crash, an intentional S3/S4 exit, or a Gatekeeper S5 termination.

The first application-specific startup stage cannot be recovered because that
local staging build did not contain stage diagnostics and Finder did not retain
its stderr. The evidence bounds the failure to after the platform run entered
AppKit, while handling a window event. A second report from 09:58 has the same
UUID and callback stack. The matching local staging App did not reproduce the
abort during the controlled rerun, so no unsupported product root-cause claim
is made.

| Requested evidence | Result |
|---|---|
| Original App path | Diagnostic report redacted the path; UUID matches `target/distribution/Umark.app`, not Hosted RC1 |
| Gatekeeper dialog | Unknown for the original event; none for corrected RC1 |
| Crash dialog | Unknown for the original event; none for corrected RC1 |
| `.ips` | Yes for local staging; no new report for corrected RC1 |
| Exit status | Original signal 6 (shell-equivalent 134); corrected RC1 direct launches exited 0 after Cmd-Q |
| Original stderr | Not retained by Finder |
| Unified log | Retained under ignored `target/release-candidate/rc1-startup-investigation/` |
| Latest `.ips` | Retained in the same ignored evidence directory |

## Real and isolated state A/B

The real `~/Library/Application Support/Umark` directory was never moved,
deleted, or printed. The exact Hosted RC1 restored the real workspace, showed
the main window, remained running for more than 25 seconds, and exited 0 after
Cmd-Q. The protected total-plan Markdown document was not modified.

With a fresh `UMARK_APPLICATION_SUPPORT_DIRECTORY` under `/tmp`, the exact
Hosted RC1 showed its welcome window, remained running, and exited 0 after
Cmd-Q. Because both A and B passed and the original crash had a different
binary identity, B1 through B5 were not applicable to finding a Hosted RC1
state trigger. Recovery contents were not emitted.

## Corrective action

- Product startup, state, Recovery, window, and panic-handling code: unchanged.
- Manual candidate identity: now bound to exact executable UUID and SHA-256.
- Release build: emits a source-located private `Umark.app.dSYM`, verifies its
  UUID against the executable, and keeps it out of the DMG and public Release
  asset list.
- Incomplete dSYM generation warnings fail the build instead of passing
  silently.

The original local S2 evidence remains retained for future reproduction. It is
not evidence that Hosted RC1 or RC2 has the same failure.

## RC2 confirmation

Hosted RC2 was built from corrective commit
`46ae7656cb1b8d76db266c975a84fba03a592bcf` by Release run `33047941779`
with `publish=false`. Its DMG SHA-256 is
`6f4401f88a41f07ca6cf79be15159c68e0cbf0975a8adfa9876e17cace7bdde8`,
Build is `60`, and App/dSYM UUID is
`7C945026-5A0F-35E2-8853-0F5A25D9B9F9`.

The exact RC2 passed real-state and clean-state direct launches, Finder
double-click from the read-only DMG, sustained main-window checks, and normal
Cmd-Q. Both direct launches exited 0, the Finder process exited, and no new
`Umark*.ips` was generated. The publish Job was skipped; no Tag or GitHub
Release was created.
