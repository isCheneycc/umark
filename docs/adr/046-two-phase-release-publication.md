# ADR 046: Two-Phase Release Publication

- Status: Accepted
- Date: 2026-08-27

## Context

The Step 15 workflow allowed a version Tag push to build and immediately
publish an unnotarized GitHub Release. A Tag is already an important human
decision, but it does not provide a review point for the exact Hosted Artifact
before that Artifact becomes public.

## Decision

Separate candidate construction from publication. Tag pushes and manual
`publish=false` dispatches are read-only, build-only runs that upload private
Workflow Artifacts. Public publication is possible only from a second manual
`publish=true` dispatch on the exact existing Workspace-version Tag.

The second path revalidates local and remote Tag identity, clean source,
existing-Release absence, and the downloaded Artifact. Only its isolated
publish Job has `contents: write`. It uses `gh release create --verify-tag`
without overwrite behavior.

## Consequences

An existing Tag cannot publish by itself. Reviewers can inspect the Tag
Artifact before deciding whether to dispatch publication. Publication takes a
second build, but that repetition ensures the exact Tag remains buildable and
revalidated. A pre-existing Release, missing Tag, branch ref, version mismatch,
remote divergence, or inconclusive API probe is a hard stop.

This decision does not improve the trust state of the ad-hoc, unnotarized
binary. Physical Gatekeeper and macOS 14 QA remain required, and no Developer
ID or notarization capability is introduced.
