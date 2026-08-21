# Umark Dependencies

This document is the source of truth for revisions that affect GPUI type identity.

## Toolchain and Target

- Rust: official rustup-managed `1.97.1`
- Edition: `2024`
- Cargo resolver: `3`
- Target: `aarch64-apple-darwin`
- Minimum macOS: `14.0`

`rust-toolchain.toml` pins the release, components, profile, and target. Put
`$HOME/.cargo/bin` before Homebrew on `PATH`, and run release-sensitive builds
through the official rustup toolchain. Homebrew Rust may remain installed but
must not build the Rust/Swift static library, Quick Look extension, `.app`,
DMG, or release CI artifacts.

Those builds explicitly set `MACOSX_DEPLOYMENT_TARGET=14.0`, use a real macOS
`SDKROOT`, and use a clean toolchain-specific Cargo target directory. See
[`TOOLCHAIN.md`](TOOLCHAIN.md) for setup, path verification, deployment audits,
and revalidation triggers.

## Locked GPUI Revisions

Selection date: 2026-08-20

```text
gpui_component_commit = "5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3"
gpui_base_commit = "5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3"
zed_gpui_commit = "e0931d5a9dbf4f781b336fdf448739e74a2ac0b5"
```

| Package | Repository | Locked commit |
|---|---|---|
| `gpui-component` | `https://github.com/longbridge/gpui-component.git` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| `gpui-base` | `https://github.com/longbridge/gpui-component.git` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| `gpui`, `gpui_platform`, `gpui_macros`, and platform implementation crates | `https://github.com/zed-industries/zed` | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

The selected longbridge commit contains both `gpui-component` 0.5.2 and `gpui-base` 0.5.2. Its root manifest uses the same unqualified Zed Git source for GPUI packages, and its committed lockfile resolves that source to the Zed commit recorded above. The revision was selected because it is one auditable repository snapshot containing both required packages, its own lockfile supplies a coherent Zed revision, and the combination compiles with Umark's pinned Rust toolchain.

## Source Identity Rule

Rust treats two crates from different Cargo sources as different types even when their package names and versions match. A `gpui::Window` from one Zed source cannot safely substitute for a `gpui::Window` used by gpui-component from another source. Umark therefore requires exactly one resolved source for every Zed GPUI package.

The longbridge manifests declare Zed dependencies as:

```toml
git = "https://github.com/zed-industries/zed"
```

Adding a `rev` only to Umark's direct Zed dependencies would create a second Cargo source identity. Umark deliberately uses the identical Git declaration and pins the resolved Zed commit in `Cargo.lock`. The check script verifies the full commit in the lockfile. Do not delete `Cargo.lock`, and do not run an unscoped `cargo update`.

## Enabled Features

Umark directly requests:

- `gpui`: `profiler`, matching the selected longbridge workspace declaration.
- `gpui_platform`: `font-kit`, required for native macOS text rendering.
- `gpui-component`: default features only.
- `gpui-base`: default features only, resolved transitively through gpui-component; Umark does not directly depend on it from a member crate in this step.

The selected longbridge workspace also enables `runtime_shaders`, `x11`, and `wayland` on its shared `gpui_platform` dependency. Cargo unifies those feature names, while the `aarch64-apple-darwin` target builds the macOS platform implementation. Umark does not enable gpui-component's Tree-sitter or inspector features and does not add WebView, `gpui-wry`, or a network client.

## Upgrade Procedure

1. Select one exact longbridge commit that contains both `gpui-component` and `gpui-base`.
2. Inspect that commit's root `Cargo.toml`, `Cargo.lock`, `crates/base/Cargo.toml`, and `crates/ui/Cargo.toml`.
3. Record the exact Zed commit resolved by the upstream lockfile.
4. Change the `gpui-component` and `gpui-base` revisions together in the root workspace manifest.
5. Keep Umark's Zed Git declarations byte-for-byte compatible with the longbridge declaration.
6. Update only the Zed source to the audited commit with `cargo update -p gpui --precise <full-zed-sha>`.
7. Update the machine-readable revisions in this document and the GPUI pinning ADR.
8. Run every command below and manually verify the native window and interaction.

Required checks after an update:

```bash
cargo metadata --format-version 1 --locked
cargo tree -d
cargo tree -i gpui
cargo tree -i gpui_platform
./scripts/check-gpui-revision.sh
cargo check --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -p umark-app --locked
```
