# Step 15C Handoff

## Accepted lineage

- Step 15A: `2f409fbf07b3e8dac1a8153907327fb4ffc97c57`
- Step 15B: `f1e5e62b365857b231ea942e8e1acdfb671e5acc`
- Step 15C subject: `build: add unnotarized Umark DMG packaging`
- Query the final Step 15C identity after commit with
  `git log -1 --format=%H -- docs/STEP_15C_HANDOFF.md`.

## Delivered boundary

Step 15C packages the independently verified ad-hoc production App as a
compressed, read-only UDZO HFS+ image. The mounted root contains only
`Umark.app` and `Applications -> /Applications`. The nested signatures remain
valid; App and Quick Look Extension remain arm64/minos 14.0 with production
Bundle identifiers and the Markdown-specific UTI. Source, test fixtures,
sensitive paths, and the Development Host are rejected.

The local candidate built from Step 15B commit
`f1e5e62b365857b231ea942e8e1acdfb671e5acc` measured 16,837,261 bytes with
SHA-256:

```text
d7d027499b33b9aaa8ba4d9b15f94b8fc061512eee6c89beb814b63c83845f17
```

This hash is evidence for that exact build input, not a permanent release
hash. Any rebuild after committing Step 15C/15D must generate and verify the
new manifest and checksum.

## Gate evidence

- App signature before imaging: deep/strict valid.
- `hdiutil verify`: valid.
- Image format/filesystem: UDZO/HFS+.
- Mount: read-only and exact App plus Applications link.
- Mounted App inspection: production IDs, arm64, minos 14.0, Markdown UTI.
- Checksum and manifest: matched exact artifact basename and source commit.
- Overwrite guard: rejected an existing artifact without `--force`; existing
  checksum remained unchanged.
- Quarantine: DMG attribute propagated to the copied App, signature stayed
  valid, and `spctl` rejected it as expected.
- Gatekeeper bypass, launch, `/Applications` writes, `sudo`, Developer ID,
  notarization, stapling, tags, uploads, and publication: not attempted.

The FFI, QLPayload, QLCore, QLFinderAuto, Workspace, warning-denied, and policy
bridge gates are rerun before accepting this independent commit. Native visual
DMG installation and first-launch interaction remain manual Step 16 work.

Step 15D CI/release workflow work has not been included in this commit.
