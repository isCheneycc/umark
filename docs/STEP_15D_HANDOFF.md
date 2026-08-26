# Step 15D Handoff

## Commit lineage

- Step 15A: `2f409fbf07b3e8dac1a8153907327fb4ffc97c57`
- Step 15B: `f1e5e62b365857b231ea942e8e1acdfb671e5acc`
- Step 15C: `5a2b5fa3beb2d163e782f258bbe41c572a956fbb`
- Step 15D subject: `ci: add Umark build and release workflows`
- Query the final Step 15D identity after commit with
  `git log -1 --format=%H -- docs/STEP_15D_HANDOFF.md`.

## CI and Action policy

- Runner: GitHub-hosted `macos-15`, currently arm64; runtime assertion
  requires `uname -m == arm64`.
- Deployment target: explicitly 14.0.
- Checkout: official `actions/checkout` v6.0.2 pinned to
  `de0fac2e4500dabe0009e67214ff5f5447ce83dd`.
- Artifact upload: official `actions/upload-artifact` v7.0.1 pinned to
  `043fb46d1a93c77aae656e7c1c64a875d1fc6a0a`.
- Both selected Actions use Node 24.
- CI permission: `contents: read`.
- Release permission: `contents: write`.
- Third-party Actions, `pull_request_target`, Apple secrets, Developer ID,
  notarization, stapling, and broad entitlements: absent and policy-rejected.

CI covers locked metadata/policy, check/fmt/Clippy, debug and release Workspace
tests, four bridge gates, App assembly/signature, DMG/SHA/manifest, quarantine,
and private Workflow Artifact upload. The complete soak is intentionally not
part of ordinary CI.

## Release safety

Manual dispatch defaults to `publish=false`. A publishing event must reference
the already existing `v0.1.0` tag, which must resolve to the checked-out commit.
The workflow does not create or push a tag. The optional GitHub command is
constructed with `gh release create --verify-tag` and cannot run from a pull
request. No GitHub API call is made by the local dry run.

Local acceptance requires:

- YAML parse and workflow policy: `UmarkWorkflowPolicyF1`;
- debug/release Workspace gates;
- FFI `F1`, `QLPayloadF1`, `QLCoreF1`, and `QLFinderAutoF1`;
- P1 `PerformanceGateF1` and quick `StabilitySoakF1`;
- final App/Extension arm64/minos-14 inspection;
- deep strict ad-hoc signatures and exact Extension entitlements;
- LaunchServices cold/warm/deduplicated open plus safe termination;
- verified UDZO/HFS+ DMG, SHA, manifest, and quarantine propagation; and
- `ReleaseDryRunF1` with simulated tag, no API, and no publication.

The workflows were subsequently pushed. Hosted run `32964671402` reached the
Debug Workspace suite and exposed that the macOS 15 Objective-C runtime did
not register the `NSApplicationDelegate` protocol object. The public AppKit
method and ABI remained available. A follow-up independent correction keeps
the runtime protocol description as the preferred source and adds an explicit
arm64/64-bit AppKit ABI source, followed by the same typed selector, installed
encoding, delegate identity, and preserved-method verification. Resolve that
correction with:

```text
git log -1 --format=%H --grep='^fix(macos): support termination bridge on macOS 15$'
```

The exact Debug and Release Workspace suites that failed on the hosted Runner
pass locally after the correction. The hosted rerun remains pending until that
independent commit is explicitly authorized for push. App installation
visuals, first-launch confirmation, Finder Light/Dark review, and a physical
macOS 14 pass remain manual Step 16 work.

No `v0.1.0` tag, GitHub Release, Developer ID signature, notarization, or
stapling is created. Step 16 is not executed.
