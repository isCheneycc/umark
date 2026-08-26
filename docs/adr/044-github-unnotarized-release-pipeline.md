# ADR 044: GitHub Unnotarized Release Pipeline

- Status: Accepted for Step 15D local candidate
- Date: 2026-08-26

## Context

Umark 0.1.0 needs reproducible CI and release-candidate construction without
claiming Apple distribution trust that the project does not have. The product
is arm64-only, targets macOS 14, embeds a Sandbox Quick Look Extension, and is
currently signed ad hoc. Publishing must never turn a mistyped or missing tag
into a release implicitly.

## Decision

Use the GitHub-hosted arm64 `macos-15` runner while explicitly preserving
`MACOSX_DEPLOYMENT_TARGET=14.0`. Use only current official Node-24 GitHub
Actions pinned to audited full SHAs. Install exact Rust 1.97.1 with official
rustup commands.

CI has read-only repository contents permission and verifies both Rust
profiles, native bridges, final Bundle, signatures, DMG, checksum, manifest,
and quarantine behavior before uploading a private Workflow Artifact.

Release uses write permission only in its dedicated workflow. Build-only is
the default. Publication requires either an explicit existing version-tag push
or `publish=true` while dispatching from that existing tag. The tag must match
the Workspace version and resolve to the checked-out commit. The final command
uses `gh release create --verify-tag`; no workflow creates or pushes tags.

The pipeline does not read Apple secrets, sign with Developer ID, enable a
network entitlement, notarize, staple, publish automatically from a pull
request, or use `pull_request_target`.

## Consequences

The same scripts construct local and hosted artifacts, and every candidate
advertises its ad-hoc/unnotarized state in its filename, manifest, and notes.
The output remains unsuitable for public release until physical QA and
explicit human approval. A hosted status is unavailable until an authorized
push; local syntax, policy, and dry-run evidence must not be presented as a
successful GitHub Actions run.
