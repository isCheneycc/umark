# GitHub Release Workflow

## Two-stage safe default

`.github/workflows/release.yml` runs for `v*` Tag pushes or manual dispatch.
The manual `publish` input defaults to `false`. A Tag push and a manual
`publish=false` dispatch build and upload the verified unnotarized candidate
as a private Workflow Artifact. They never call the GitHub Release API.

Public publication is a distinct second human decision. It requires a manual
dispatch on the exact existing `v0.1.0` Tag with `publish=true`. The build Job
revalidates and uploads a fresh Artifact; a separate publish Job downloads
that exact Artifact, repeats Tag/source/artifact validation, and only then may
call `gh release create --verify-tag`.

For publication, the selected ref must already be the exact
`v<workspace-version>` Tag locally and on `origin`, and both must resolve to
the checked-out commit. `scripts/validate-release-publication.sh` rejects a
branch, Tag push, `publish=false`, missing/mismatched Tag, dirty source, remote
identity mismatch, existing Release, and an indeterminate Release API probe.
The workflow never runs `git tag` or `git push`; a missing Tag is a hard
failure rather than implicit creation.

A branch dispatch with the default `publish=false` is a build-only candidate.
Branch `publish=true` is rejected. Fork pull requests cannot enter this
workflow and `pull_request_target` is not used.

The workflow defaults to `contents: read`, and the build Job repeats that
read-only permission. Only the manual-only publish Job has `contents: write`.
Official Checkout, Upload Artifact, and Download Artifact Actions are pinned
to audited full commit SHAs. Publication never overwrites an existing Release,
appends unknown assets, uses `--clobber`, deletes a Release, or moves a Tag.

## Artifact and trust state

The release candidate must remain:

- version 0.1.0;
- arm64 with minos 14.0;
- ad-hoc signed and unnotarized;
- named with `unnotarized`;
- bound to the current commit through its JSON manifest; and
- accompanied by the fixed SHA-256 file and explicit release notes.

The private build Artifact also includes `Umark.app.dSYM`, whose arm64 UUID
and source line tables are verified against the App executable. It is an
investigation artifact only: it is not inside the DMG and is not passed to
`gh release create`. The public/update contract remains the exact three
DMG/SHA/JSON assets.

The workflow has no Developer ID identity, certificate secret, Apple
developer secret, hardened-runtime step, notarization, or stapling. The only
token used by the optional publication step is GitHub's scoped repository
token. Build permissions are `contents: read`; only the isolated publish Job
receives `contents: write`. CI remains `contents: read`.

Step 16A validates syntax, exact version identity, two-stage permissions,
Tag/build-only behavior, every publication rejection path, and the complete
local release dry run. It does not create a Tag or publish a Release.

The Step 15E update gate still verifies exact three-asset selection, fixed
API/header policy, three-way integrity, and unchanged network-disabled Quick
Look entitlement. Fixture tests do not call GitHub. Public publication still
requires a non-empty frozen Release-notes body and the three exact assets.
