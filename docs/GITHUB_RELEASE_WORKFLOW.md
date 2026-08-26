# GitHub Release Workflow

## Safe default

`.github/workflows/release.yml` runs for `v*` tag pushes or manual dispatch.
The manual `publish` input defaults to `false`. Every invocation builds and
uploads the verified unnotarized candidate as a Workflow Artifact, but it
creates a GitHub Release only for a tag-push event or an explicit
`publish=true` dispatch.

For publication, the selected ref must already be the exact
`v<workspace-version>` tag and that tag must resolve to the checked-out
commit. `scripts/validate-release-context.sh` rejects missing, mismatched, or
foreign tags and a dirty source worktree. The workflow never runs `git tag` or
`git push`; `gh release create` includes `--verify-tag`, so a missing tag is a
hard failure rather than an implicit creation.

A manual `publish=true` dispatch must be launched from the existing version
tag. A branch dispatch with the default `publish=false` is a build-only dry
run. Fork pull requests cannot enter this workflow and
`pull_request_target` is not used.

## Artifact and trust state

The release candidate must remain:

- version 0.1.0;
- arm64 with minos 14.0;
- ad-hoc signed and unnotarized;
- named with `unnotarized`;
- bound to the current commit through its JSON manifest; and
- accompanied by the fixed SHA-256 file and explicit release notes.

The workflow has no Developer ID identity, certificate secret, Apple
developer secret, hardened-runtime step, notarization, or stapling. The only
token used by the optional publication step is GitHub's scoped repository
token. Release permissions are `contents: write`; CI remains `contents: read`.

Step 15D validates syntax, command construction, tag/version logic, and the
complete local release dry run. It does not call the GitHub API, create a tag,
or publish a Release.

Step 15E adds `UpdateFixtureF1` to CI and the local dry run. The gate verifies
the checker uses the exact three Release assets, fixed API/header policy,
three-way integrity contract, and unchanged network-disabled Quick Look
entitlement. Fixture tests are local and do not call GitHub. Release
publication still requires a non-empty checked-in Release-notes body and the
three exact assets; `publish=false` remains the default and no tag is created.
