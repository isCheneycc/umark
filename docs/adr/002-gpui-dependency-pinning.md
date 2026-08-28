# ADR 002: GPUI Dependency Pinning

## Status

Accepted on 2026-08-20.

## Context

Umark uses GPUI directly and also consumes gpui-component. Cargo package versions alone do not establish Rust type compatibility for Git dependencies: the source identity and resolved commit are part of a package's identity. Resolving Umark and gpui-component against different Zed sources would produce incompatible GPUI types and an unreliable native UI boundary.

The selected gpui-component workspace declares its Zed dependencies using an unqualified Git URL and pins the actual revision through its lockfile. Adding a `rev` only to Umark's direct declaration would describe a different Cargo source and can resolve a duplicate GPUI package.

## Decision

Umark pins `gpui-component` and `gpui-base` to the same exact longbridge commit. Umark uses the same Zed Git source declaration as that longbridge workspace and commits the resolved Zed revision in `Cargo.lock`.

Only `umark-app` and `umark-ui` receive GPUI dependencies. `umark-app` uses `gpui`, `gpui_platform`, and gpui-component. `umark-ui` uses `gpui`, gpui-component, and the pinned gpui-base value-transition primitive for interruptible, reduced-motion-aware native sidebar animation. No gpui-base type crosses a renderer-neutral crate boundary.

## Selected Revisions

- gpui-component repository: `https://github.com/longbridge/gpui-component.git`
- gpui-component commit: `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`
- gpui-base commit: `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`
- Zed repository: `https://github.com/zed-industries/zed`
- Zed GPUI commit: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`

## Why Exact Revisions Are Required

An exact longbridge revision makes gpui-component and gpui-base reproducible as one reviewed snapshot. The committed Umark lockfile makes the unqualified Zed source reproducible at the exact revision used by that snapshot. Both parts are necessary: a longbridge revision alone does not pin its unqualified transitive Zed source in a downstream lockfile.

## Why Duplicate GPUI Crates Are Unacceptable

GPUI types cross the boundary between Umark views and gpui-component controls. Duplicate source identities would make nominally identical types distinct, inflate platform state, and risk separate global initialization paths. Umark does not alias, convert, or wrap duplicate GPUI packages to hide that error.

## Revision Check

`scripts/check-gpui-revision.sh` uses only Cargo and standard POSIX shell tools. It:

1. Runs locked Cargo metadata resolution.
2. Requires `cargo tree -i gpui` and `cargo tree -i gpui_platform` to resolve without package ambiguity.
3. Reads the actual full sources for gpui-component, gpui-base, GPUI, macros, and platform packages from `Cargo.lock`.
4. Requires gpui-component and gpui-base to share one longbridge source and commit.
5. Requires every detected Zed GPUI package to use the documented Zed source and commit.
6. Returns a non-zero status and prints the observed sources when any invariant fails.

## Upgrade Procedure

Audit one longbridge commit, update both longbridge dependency revisions together, inspect its Zed lock revision, deliberately move Umark's Zed source with `cargo update -p gpui --precise <sha>`, update dependency documentation, and run the full dependency/build/test/manual-window validation set. Unscoped `cargo update` is prohibited.

## Consequences

- GPUI upgrades are explicit, reviewed changes rather than incidental lockfile movement.
- `Cargo.lock` is part of the architecture contract.
- Umark can pass native GPUI types directly to gpui-component.
- Dependency updates require both automated source checks and manual window interaction verification.
- The selected component library brings a substantial transitive dependency graph even though Umark uses only `Root` and `Button` in this step.

## Known Limitations

- The Zed revision is enforced by `Cargo.lock`, not by a `rev` field, because a differently qualified Git declaration would create a second source identity.
- The selected upstream workspace enables cross-platform GPUI feature names even though Umark builds only the macOS Apple Silicon target.
- No compatibility claim is made for a different Rust toolchain, target, longbridge commit, or Zed commit until the full validation procedure is repeated.
