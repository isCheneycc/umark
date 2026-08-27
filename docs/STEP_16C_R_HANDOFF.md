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

Resolve the corrective commit with:

```bash
git log -1 --format=%H --grep='^test(release): bind startup QA to hosted candidate$'
```

Hosted CI, Hosted RC2 Release run, RC2 DMG SHA-256, Build, App/dSYM UUID, and
the final RC2 real/clean/Finder results are recorded here after the build-only
workflow completes. RC2 remains private and unnotarized.

## Manual boundary

- Automated = Passed for the previous RC1 gate; new commit and RC2 Hosted gates
  must pass before this handoff is final.
- Manual = Pending.
- Item 8, App starts normally = Passed for exact Hosted RC1.
- The other 149 items remain Pending.
- macOS 14 runtime = Blocked.
- No Tag, GitHub Release, `publish=true`, Developer ID, notarization, or Step
  16D is authorized or performed.
