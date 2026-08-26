# GitHub Actions

## Runner and toolchain

Both Umark workflows use the GitHub-hosted `macos-15` label. GitHub's current
runner reference maps that standard label to an arm64 Apple Silicon runner;
the workflow also checks `uname -m` before any build. The build target remains
macOS 14.0 and does not inherit the runner operating-system version as its
minimum deployment target.

Rust is installed through the runner's official `rustup` command with exact
toolchain 1.97.1, `rustfmt`, `clippy`, and `aarch64-apple-darwin`. Workflows do
not use a third-party Rust setup Action.

## Action policy

Only GitHub's official Actions are used. Each invocation is pinned to a full
commit SHA with its stable release tag on the same line:

- `actions/checkout@de0fac2e4500dabe0009e67214ff5f5447ce83dd`
  (`v6.0.2`);
- `actions/upload-artifact@043fb46d1a93c77aae656e7c1c64a875d1fc6a0a`
  (`v7.0.1`).

These selected stable releases use Node 24. The SHA values were resolved from
the official repositories, not copied from a third-party workflow.

`scripts/check-github-workflows.sh` parses both YAML files and then enforces
the runner, exact Action allowlist and SHAs, inline tag comments, permissions,
triggers, existing-tag publication rule, artifact names, and forbidden
surfaces. It rejects `pull_request_target`, tag creation/push, notarization
tools, Developer ID/Apple certificate inputs, network entitlement expansion,
or any unapproved Action.

## CI workflow

`.github/workflows/ci.yml` runs on main pushes, pull requests, and manual
dispatch with `contents: read`. It verifies:

1. arm64 runner and macOS 14 deployment environment;
2. locked dependency and Cargo metadata policy;
3. Workspace check, formatting, and warning-denied Clippy;
4. debug and release Workspace tests;
5. FFI, QLPayload, QLCore, and Quick Look Extension gates;
6. final App assembly, ad-hoc signing, strict verification, DMG creation,
   checksum/manifest verification, and quarantine smoke; and
7. upload of only the DMG, SHA-256 file, and JSON manifest as a private
   Workflow Artifact.

Ordinary CI does not run the complete Step 14 soak. The current-machine P1
performance gate and quick deterministic soak remain explicit final local
release gates; the full soak remains manual.

The workflow definitions are locally parsed and policy-tested in Step 15D.
An actual hosted run cannot exist until a later authorized push.
