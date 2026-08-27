# Step 16C-R Handoff — Startup Identity and RC2

## Investigation outcome

- Reported failure classification: S2 Rust panic/abort in
  `gpui_macos::window::handle_view_event`.
- Reported executable UUID:
  `F4149A49-93C5-35A3-BD33-85E61F70A391`.
- Exact Hosted RC1 executable UUID:
  `616B6426-1960-35BA-A856-BD6D917405F6`.
- Root cause of the RC1 release-blocker report: the tested binary was the local
  staging App, not the App from Hosted RC1.
- Exact Hosted RC1 passes Finder double-click, direct launch, real state,
  isolated state, and normal Cmd-Q on the investigation Mac.
- B1 state-only and Recovery-only isolation were not run because both exact
  Hosted RC1 A/B cases passed; there is no Hosted RC1 state trigger to reduce.
- Product startup code was intentionally not changed.

Full retained-evidence details are in `docs/BLOCKED_16_STARTUP.md`. Raw startup
logs, unified logs, and the latest `.ips` remain under the ignored
`target/release-candidate/rc1-startup-investigation/` directory and are not
published.

## Corrective infrastructure

- `scripts/verify-startup-test-identity.sh` mounts the checksum- and
  manifest-bound DMG, then requires both UUID and executable SHA-256 equality
  for the App under manual test.
- `scripts/build-app.sh` preserves release line information long enough to run
  `dsymutil`, then strips the shipped App executable.
- `scripts/verify-dsym.sh` requires arm64 UUID equality, a line table, located
  functions, and remapped source paths.
- CI and build-only Release workflows upload `Umark.app.dSYM` only as a private
  Workflow Artifact. The DMG root and the public `gh release create` asset list
  exclude it.
- `scripts/verify-release-candidate.sh` verifies the downloaded private dSYM
  against the App mounted from the same Hosted candidate.

## RC2 authority

Corrective commit:

`46ae7656cb1b8d76db266c975a84fba03a592bcf`

It can also be resolved with:

```bash
git log -1 --format=%H --grep='^test(release): bind startup QA to hosted candidate$'
```

- Hosted CI: `33046106891`, success for the exact corrective commit.
- Hosted RC2 Release run: `33047941779`, `workflow_dispatch`,
  `publish=false`, validate-build success; publish Job skipped.
- Artifact ID: `9637252510`; private Workflow Artifact, not expired.
- Manifest commit: `46ae7656cb1b8d76db266c975a84fba03a592bcf`.
- DMG SHA-256:
  `6f4401f88a41f07ca6cf79be15159c68e0cbf0975a8adfa9876e17cace7bdde8`.
- App version / Build: `0.1.0` / `60`.
- App and private dSYM UUID:
  `7C945026-5A0F-35E2-8853-0F5A25D9B9F9`.
- Exact App executable SHA-256:
  `5fadc54a227f9c0ba5c4bcfb281f05e78648b748def572c8a0b9a22ee98e2fe8`.
- dSYM: 251,222 functions with source locations and a 15,008,246-byte line
  table; absent from the DMG and public asset list.
- Candidate verification: `UmarkRCVerifyF1`, arm64/minos 14.0, nested
  codesign strict, ad-hoc, unnotarized, minimal Extension entitlements.
- Startup identity: `UmarkRCStartupIdentityF1`; UUID and executable SHA match
  the checksum/manifest-bound DMG.
- Real Application Support: main window restored, sustained 51 seconds,
  normal Cmd-Q, direct-process exit 0.
- Clean override: welcome window shown, sustained 27 seconds, normal Cmd-Q,
  direct-process exit 0.
- Finder double-click: one process only, exact read-only DMG executable path,
  main window shown for 43 seconds, normal Cmd-Q, process exited.
- Terminal direct: passed through both real and clean launches.
- Diagnostic reports: zero new `Umark*.ips` across all RC2 startup checks.
- `ReleaseDryRunF1`: `api=not-called`, `published=false`.

RC2 remains private and unnotarized. Evidence logs remain below ignored
`target/release-candidate/rc2/`.

## Manual boundary

- Automated = Passed for the corrective commit and Hosted RC2.
- Manual = Pending.
- Item 8, App starts normally = Passed for exact Hosted RC2.
- The other 149 items remain Pending.
- macOS 14 runtime = Blocked.
- No Tag, GitHub Release, `publish=true`, Developer ID, notarization, or Step
  16D is authorized or performed.
