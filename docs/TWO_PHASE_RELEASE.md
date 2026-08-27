# Two-Phase GitHub Release

## Frozen Umark 0.1.0 identity

The Release Candidate is Apple Silicon arm64, minimum macOS 14.0, version
0.1.0, ad-hoc signed, and unnotarized. Its App ID is
`io.github.ischeneycc.umark`, its Quick Look Extension ID is
`io.github.ischeneycc.umark.quicklook`, and its Markdown UTI is
`net.daringfireball.markdown`. `CFBundleVersion` is the deterministic Git
commit count; no Build number is hand-written.

## Stage one: private candidate construction

A push of an existing `v*` Tag triggers validation, complete release dry run,
App/DMG/SHA/manifest construction, a UUID-matched private dSYM, and a private
Workflow Artifact upload. The same build-only path is available through manual
dispatch with
`publish=false`, including from `main`. Stage one has `contents: read` and
never calls a GitHub Release API.

The dSYM stays private: it is neither packaged into the DMG nor included in
the three public Release assets.

A successful Tag build is evidence about that Tag Artifact only. It does not
publish, create or move a Tag, create a Release, notarize, use Developer ID,
or make the App Gatekeeper-approved.

## Stage two: explicit public publication

After a human inspects the Tag Artifact, publication requires a second manual
dispatch on the exact `v0.1.0` Tag with `publish=true`. It is rejected unless:

- the event is `workflow_dispatch`;
- the selected ref is the exact Tag derived from the Cargo Workspace version;
- the local and remote Tag exist and resolve to the checked-out commit;
- the source identity is clean;
- no GitHub Release already exists for the Tag; and
- the Release absence probe itself completed conclusively.

The read-only build Job constructs a fresh verified Artifact. The separate
publish Job alone receives `contents: write`, downloads only that named
Artifact, reruns DMG/manifest/signature checks, and calls
`gh release create --verify-tag` once. It has no `--clobber`, overwrite,
delete, append, Tag-move, or fallback publication path.

## Action and secret boundary

Only official GitHub Actions are used, pinned to full commits: Checkout
v7.0.1, Upload Artifact v7.0.1, and Download Artifact v8.0.1. There is no
third-party Action, floating ref, `pull_request_target`, Apple secret,
Developer ID identity, notarization, stapling, network entitlement expansion,
or hidden helper process.

## Current stop boundary

Step 16A does not create `v0.1.0` or a GitHub Release. Step 16B may construct
RC1 with `workflow_dispatch`, `publish=false`, and `ref=main`. Public
publication remains blocked on completed manual QA, a real macOS 14 runtime
pass, explicit Tag approval, and separate explicit public Release approval.
