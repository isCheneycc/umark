# Umark 0.1.0 Release Checklist

## Automated candidate gate

- [x] Rust 1.97.1 and Apple Silicon host enforced.
- [x] GPUI and internal dependency graph locked.
- [x] Debug and release Workspace tests pass.
- [x] FFI, QLPayload, QLCore, and QLFinderAuto remain F1.
- [x] Current-machine P1 performance gate passes.
- [x] Deterministic stability soak quick mode passes.
- [x] App and Extension are arm64/minos 14.0.
- [x] Nested-first ad-hoc signature passes deep strict verification.
- [x] Extension entitlements remain Sandbox plus user-selected read-only.
- [x] DMG is UDZO/HFS+, mounts read-only, and has exact root contents.
- [x] DMG checksum and source-bound JSON manifest verify.
- [x] Quarantine propagates and Gatekeeper rejection is expected.
- [x] Workflow YAML parses and Actions use approved full SHA pins.
- [x] Local release dry run does not change tags or call GitHub.
- [x] Manual update fixture validates canonical SemVer, exact three assets,
      strict manifest/SHA/DMG agreement, bounded download, cancel, and stale
      rejection without calling GitHub.
- [x] Quick Look remains network-disabled after adding the main-App updater.
- [x] Tag push and manual `publish=false` are private Artifact-only builds.
- [x] Only a second exact-Tag manual `publish=true` Job has `contents: write`.
- [x] Missing/mismatched/remote-divergent Tags and existing Releases fail
      closed without overwrite.
- [x] Version 0.1.0, arm64, minos 14.0, Bundle IDs, UTI, ad-hoc signing, and
      unnotarized identity are frozen; Build remains commit-count-derived.
- [x] Hosted RC1 build-only Workflow completes from its exact source commit.
- [x] Hosted RC1 SHA, manifest, DMG root, nested signature, architecture,
      deployment target, production updater, and minimal entitlements verify.
- [x] Hosted RC1 disposable cold/warm/dedup/Open Folder/native-termination
      smoke passes with production Quick Look registered while the App is off.
- [x] RC QA Workspace is dynamically generated below ignored `target` with 14
      documents, image types, Source fallback, and an exact 10 MiB fixture.
- [x] The final manual gate contains exact ordered items 1–150 with only the
      four permitted statuses; item 8 alone is Passed after exact Hosted RC1
      startup verification and the other 149 remain Pending.
- [x] Manual startup testing is bound to the exact Hosted DMG executable UUID
      and SHA-256, rather than version and Build alone.
- [x] Hosted RC2 contains a private source-located dSYM with an App-matching
      UUID; the dSYM is absent from the DMG and public Release asset list.
- [x] Exact Hosted RC2 starts with real and clean state through Terminal and
      Finder, sustains a main window, exits normally, and creates no `.ips`.
- [x] Current-machine and macOS 14 environments are recorded without serial
      number or an inferred macOS 14 runtime pass.

## Still required before publication

- [ ] Complete physical macOS 14 installation and native interaction QA.
- [ ] Complete Finder visual and first-launch review.
- [ ] Review final generated SHA-256 and manifest after the approved commit.
- [ ] Explicitly approve and create `v0.1.0` at the intended commit.
- [ ] Explicitly authorize pushing commits and the tag.
- [x] Inspect the Step 16A Hosted CI and the Hosted RC1 build-only run.
- [ ] Complete all 150 Step 16 manual QA items with no Failed status.
- [ ] Explicitly approve public GitHub Release creation.

Current manual state: `Automated = Passed`, `Manual = Pending`, item 8 Passed,
149 of 150 items Pending, and `macOS 14 runtime = Blocked`. This is an
intentional stop condition, not a release approval.

Step 15 does not perform any unchecked item. Notarization, Developer ID,
stapling, automatic install/restart, and public release publication are
outside this candidate boundary. Manual update checking/download does not
change the trust state.
