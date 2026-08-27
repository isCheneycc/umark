# Step 16A Handoff — Two-Stage Release and Code Freeze

## Scope and commit

- Baseline: `687fd9868736108b98e4bb8f33bd55c96bfc867a`.
- Subject: `ci: require explicit second-stage release publication`.
- Resolve the Step 16A SHA with:
  `git log -1 --format=%H --grep='^ci: require explicit second-stage release publication$'`.

## Release behavior

- Tag push: validate, dry run, build, verify, and upload private Artifact only.
- Manual `publish=false`: build-only from the selected branch or ref.
- Manual `publish=true`: exact existing `v0.1.0` Tag only.
- Branch, foreign/missing/mismatched/remote-divergent Tag, dirty source,
  existing Release, and inconclusive Release probe: rejected.
- Build Job/default workflow permission: `contents: read`.
- Publish Job permission: `contents: write`, isolated behind the manual-only
  condition.
- Publish Job downloads and revalidates the current run's Artifact before the
  single `gh release create --verify-tag` command.
- No overwrite, append, `--clobber`, Release deletion, Tag creation/move, or
  automatic Tag-push publication exists.

## Frozen identity

Version is 0.1.0 across Cargo, App plist, Quick Look marketing version,
Release Notes, artifact basename, manifest, updater NSBundle identity, and
the derived `v0.1.0` workflow Tag. App/Extension remain arm64/minos 14.0 with
the production IDs and Markdown UTI. Signing remains ad-hoc and notarized is
false. Build remains derived from `git rev-list --count HEAD`; Build 55 is not
hard-coded.

The frozen notes accurately state Apple Silicon-only distribution, pending
real macOS 14 QA, unnotarized Gatekeeper handling, Finder local-image
placeholders versus main-App image support, Source >2 MiB highlighting
fallback, Rich Table/Raw Split fallback, manual-only update checks, no cloud
sync, no automatic install/restart, and SHA-256's integrity-only role.

## Automated evidence

- Workflow YAML parse: passed.
- Official Action pins: Checkout v7.0.1, Upload Artifact v7.0.1, Download
  Artifact v8.0.1, each at a complete commit SHA.
- Workflow policy scenarios: Tag push/build-only, dispatch false/build-only,
  branch/foreign/missing/mismatched/existing-Release rejection, API-probe
  failure rejection, and exact-Tag allowance passed.
- Version freeze: `UmarkReleaseVersionFreezeF1`.
- GPUI revision and dependency graph remain locked.
- Local release dry run and Hosted CI are recorded after the independent
  commit; the exact Hosted Run must match this handoff commit before Step 16B.

## Boundary

No product behavior, locked Rust/GPUI/Comrak/Tree-sitter version, deployment
target, Tag, GitHub Release, Developer ID, notarization, stapling, or real user
Workspace is changed. Step 16B starts only after the exact Step 16A Hosted CI
run succeeds.
