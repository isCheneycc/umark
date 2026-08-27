# Step 16C Handoff — Final Manual QA Gate

## Commits and candidate

- Step 16A: `d5675143ae08412d6cf95fe2e3412fc27637b469`.
- Clean-run release blocker correction:
  `f5abc789482457497fa2717a241c080b91442475`.
- Step 16B: `08d8e1adfb0b0f5f94d05dcf7f48c1a2a4615d01`.
- Step 16C subject: `test(release): add final Umark manual QA gate`.
- Resolve the Step 16C SHA with:
  `git log -1 --format=%H --grep='^test(release): add final Umark manual QA gate$'`.
- Resolve its final Hosted CI after push with:

  ```bash
  gh run list --workflow CI \
    --commit "$(git log -1 --format=%H --grep='^test(release): add final Umark manual QA gate$')" \
    --limit 1
  ```

RC1 is the private Workflow Artifact from Hosted Release run `33035674685`
(`workflow_dispatch`, `publish=false`). Its head and manifest commit are
`f5abc789482457497fa2717a241c080b91442475`; its DMG SHA-256 is
`5c9d2ac3e60f8c0340686017100bc1ac311e25fd1391fe868ca942d89eb93aba`.
The App and Extension are arm64/minos 14.0, build 57, plain ad-hoc signed, and
unnotarized. Strict nested codesign verification passed.

## Automated result

- Step 16A Hosted CI: `33033335582`, success.
- Clean-run blocker Hosted CI: `33035655411`, success.
- RC build-only Release run: `33035674685`, success; publish Job skipped.
- Step 16B Hosted CI: `33037227960`, success.
- Debug and Release Workspace: passed.
- UpdateFixture, FFI, QLPayload, QLCore, and QLFinderAuto: F1.
- Performance: P1, eight metrics and structural budgets passed.
- Stability quick soak: F1.
- ReleaseDryRun: F1, `api=not-called`, `published=false`.
- Hosted source-bound verifier and RC smoke: F1.
- Cold/warm/deduplicated opens, Open Folder, native termination, production
  Quick Look registration with App off, and live `NoPublishedRelease`: passed.

## Manual gate

- Automated = Passed.
- Manual = Pending.
- Manual QA total = 150.
- Pending = 149; Passed = 1; Failed = 0; Not Applicable = 0. Item 8 alone was
  executed against the exact Hosted RC1 during Step 16C-R.
- Environment A is documented but unexecuted: Mac16,7, Apple M4 Pro, 24 GB,
  macOS 26.6.2 (`25G83`), preparation date 2026-08-27.
- Environment B is unavailable: `macOS 14 runtime = Blocked`.
- The authoritative matrix is `docs/STEP_16_MANUAL_QA.md` and uses only the
  Hosted RC1 DMG with the ignored QA Workspace or a disposable copy.
- `scripts/check-manual-qa.sh --expect-startup-passed` verifies exact ordered
  IDs 1–150, allowed statuses, and only item 8 Passed;
  `scripts/test-manual-qa.sh` covers malformed and later-progress states.

Known release blocks and expected product constraints are recorded in
`docs/RC1_KNOWN_ISSUES.md`. In particular, Finder Space, Gatekeeper first-open,
visual behavior, IME, and subjective performance remain manual. The macOS 26
`qlmanage -p -x` system-tool abort is not used as a product gate; Finder Space
remains Pending.

## Stop and approval boundary

No `v0.1.0` Tag or GitHub Release exists. No publish=true dispatch, Developer
ID signing, notarization, DMG publication, or Step 16D was performed.

Only after a human completes the matrix may the user return exactly:

```text
Manual QA = Passed
macOS 14 runtime = Passed
Explicit Tag approval = Granted
Explicit public Release approval = Granted
```

Until then, remain stopped at the Step 16C manual acceptance point.
