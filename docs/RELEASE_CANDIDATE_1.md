# Umark 0.1.0 Release Candidate 1

## Authority and identity

RC1 is the private Workflow Artifact produced by Hosted Release run
`33035674685` with `workflow_dispatch`, `ref=main`, and `publish=false`.
Its source identity is `f5abc789482457497fa2717a241c080b91442475`. It is not a Tag or GitHub Release.

The three authoritative files are downloaded without replacing local staging:

```text
target/release-candidate/rc1/Umark-v0.1.0-arm64-unnotarized.dmg
target/release-candidate/rc1/Umark-v0.1.0-arm64-unnotarized.dmg.sha256
target/release-candidate/rc1/Umark-v0.1.0-arm64-unnotarized.json
```

The Hosted DMG SHA-256 is:

```text
5c9d2ac3e60f8c0340686017100bc1ac311e25fd1391fe868ca942d89eb93aba
```

The manifest names the same SHA and source commit. App and Quick Look
Extension are arm64 with minimum macOS 14.0, use the frozen production Bundle
IDs and Markdown UTI, and are ad-hoc signed and unnotarized.

## Verification

Run the source-bound verifier and automated smoke against the downloaded
Hosted files:

```bash
./scripts/verify-release-candidate.sh \
  target/release-candidate/rc1 \
  f5abc789482457497fa2717a241c080b91442475

./scripts/test-release-candidate.sh \
  target/release-candidate/rc1 \
  f5abc789482457497fa2717a241c080b91442475
```

Verification checks the exact SHA record and manifest schema, source commit,
DMG format/filesystem/root, nested strict codesign, ad-hoc trust state,
arm64/minos, production IDs/UTI/updater, release notes, absence of source or
Development Host content, and the Extension's minimal network-disabled
entitlements.

Smoke mounts the Hosted DMG read-only, copies the App only to a disposable
`target` Applications directory, exercises cold/warm/deduplicated opens,
uses the production Open Folder panel against a disposable Workspace, exits
through the native termination bridge, and verifies production Quick Look
registration while the main App is stopped. It never writes `/Applications`,
uses `sudo`, clears quarantine, or changes a real Workspace.

The fixed live GitHub latest-release endpoint returned 404 during this gate;
the production contract classifies that response as `NoPublishedRelease`.

## QA workspace

`./scripts/generate-rc-qa-workspace.sh` creates the non-committed test data at
`target/release-candidate/qa-workspace/`. It refuses to overwrite an existing
QA Workspace. The package contains 14 Markdown documents plus PNG/JPEG/WebP
assets and a nested link target. It covers LF/CRLF, CJK, Emoji, ZWJ,
combining marks, GFM, outline, inline formatting, nested lists/tasks,
quote/code/unclosed fence, Raw HTML, Mermaid, Front Matter, relative links,
missing/remote images, conflict/recovery prompts, a Source file above 2 MiB,
and an exact 10 MiB document.

## Manual boundary

Automated results do not approve visual quality, IME behavior, Gatekeeper
first-open override, Finder Space, or a real macOS 14 runtime. Only the Hosted
RC1 DMG may be used for the Step 16 manual matrix. No Tag, public Release,
Developer ID, or notarization is authorized by RC1 construction.
