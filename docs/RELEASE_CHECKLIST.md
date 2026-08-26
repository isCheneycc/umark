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

## Still required before publication

- [ ] Complete physical macOS 14 installation and native interaction QA.
- [ ] Complete Finder visual and first-launch review.
- [ ] Review final generated SHA-256 and manifest after the approved commit.
- [ ] Explicitly approve and create `v0.1.0` at the intended commit.
- [ ] Explicitly authorize pushing commits and the tag.
- [ ] Inspect the hosted CI and release build-only run.
- [ ] Explicitly approve public GitHub Release creation.

Step 15 does not perform any unchecked item. Notarization, Developer ID,
stapling, automatic install/restart, and public release publication are
outside this candidate boundary. Manual update checking/download does not
change the trust state.
