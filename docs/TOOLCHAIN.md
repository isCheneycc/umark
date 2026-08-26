# Umark Toolchain Policy

## Supported release toolchain

Umark standardizes release-sensitive macOS builds on the official
rustup-managed toolchain:

| Item | Required value |
|---|---|
| Rust | 1.97.1 |
| Rust host / target | `aarch64-apple-darwin` |
| Architecture | Apple Silicon arm64 |
| Minimum macOS | 14.0 |
| Cargo profile | repository-selected stable profile |
| Toolchain manager | official rustup |

`rust-toolchain.toml` is the repository source of truth for the Rust version,
components, profile, and target. Do not upgrade or downgrade Rust, use nightly,
or add `-Z build-std` merely to make a release artifact link.

Homebrew Rust may remain installed for unrelated local use. It is not accepted
for the Rust static library, Quick Look extension, `.app`, DMG, or release CI,
because a package manager bottle can carry precompiled standard-library
objects built for the bottle host rather than Umark's deployment target.

## Why rustup is required

The Homebrew Rust 1.97.1 installation used during the original Step 3D attempt
was:

```text
rustc:  /opt/homebrew/bin/rustc
sysroot: /opt/homebrew/Cellar/rust/1.97.1
```

Its `aarch64-apple-darwin` standard-library objects were tagged for macOS 26.0.
Umark's own objects were correctly built for macOS 14.0, but the combined
static archive could not pass a strict macOS 14 Swift link.

The official rustup toolchain used for the accepted rebuild is:

```text
rustc shim:   /Users/cheney/.cargo/bin/rustc
actual rustc: /Users/cheney/.rustup/toolchains/1.97.1-aarch64-apple-darwin/bin/rustc
release:      1.97.1
commit-hash:  8bab26f4f68e0e26f0bb7960be334d5b520ea452
host:         aarch64-apple-darwin
LLVM version: 22.1.6
```

Its compiler-reported default deployment target is:

```text
MACOSX_DEPLOYMENT_TARGET=11.0
```

That default is evidence about the official toolchain, not Umark's product
policy. Every release-sensitive Umark build explicitly sets
`MACOSX_DEPLOYMENT_TARGET=14.0` and links Swift with
`-target arm64-apple-macosx14.0`.

The accepted Step 3D archive contained 432 Mach-O object members: 390 official
Rust sysroot objects at minos 11.0 and 42 Umark objects at minos 14.0. It
contained no macOS 26 object and no `/opt/homebrew` or `Cellar/rust` path
reference.

## Local setup

Install rustup without uninstalling Homebrew Rust, then install the pinned
toolchain:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
  | sh -s -- -y --default-toolchain none

export PATH="$HOME/.cargo/bin:$PATH"
hash -r

rustup toolchain install 1.97.1 --profile minimal
rustup component add --toolchain 1.97.1 rustfmt clippy
rustup target add --toolchain 1.97.1 aarch64-apple-darwin
```

Confirm both the shims and resolved binaries before a release-sensitive build:

```bash
command -v rustup
command -v rustc
command -v cargo
rustup show active-toolchain
rustup which --toolchain 1.97.1 rustc
rustup which --toolchain 1.97.1 cargo
rustup run 1.97.1 rustc --version --verbose
rustup run 1.97.1 cargo --version
```

The shims must resolve from `$HOME/.cargo/bin`, and the actual compiler and
Cargo must resolve below `$HOME/.rustup/toolchains`. A path below
`/opt/homebrew` or containing `Cellar` is not accepted for those artifacts.

Check the toolchain default independently from the product build target:

```bash
rustup run 1.97.1 rustc \
  --print=deployment-target \
  --target aarch64-apple-darwin
```

## FFI build isolation

The FFI acceptance build must not reuse objects previously produced by another
Rust distribution. It uses:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
export CARGO_TARGET_DIR="$PWD/target/ffi-rustup-1.97.1"

./scripts/build-ffi-spike.sh
./scripts/test-ffi-spike.sh
```

The expected static library is:

```text
target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a
```

The script fails fast if rustup is absent, the pinned release or host is wrong,
the resolved compiler comes from Homebrew, the deployment target is not 14.0,
the SDK is missing, a compiler/wrapper override is present, or the artifact
escapes the isolated target directory. The Cargo invocation pins `RUSTC` to
the already verified rustup compiler and disables configured wrappers.

## CI and packaging

Release CI and future Quick Look, app, and DMG jobs must:

1. install official rustup and the pinned stable toolchain;
2. add `$HOME/.cargo/bin` to subsequent GitHub Actions steps through
   `GITHUB_PATH`, then run Rust commands through `rustup run 1.97.1` or an
   exactly equivalent pinned invocation;
3. export `MACOSX_DEPLOYMENT_TARGET=14.0` and a real macOS `SDKROOT`;
4. use a clean, toolchain-specific Cargo target directory;
5. keep deployment target mismatches as linker errors; and
6. verify the final Mach-O is arm64, platform macOS, and minos 14.0.

## When to revalidate deployment compatibility

Repeat the archive-object deployment audit, native export audit, and
final-binary audit whenever any of the following changes:

- Rust version, channel, installation source, sysroot, or target component;
- Xcode, macOS SDK, linker, or symbol inspection tool;
- deployment target or target triple;
- FFI dependency graph, crate type, link flags, or build profile;
- CI image, packaging host, Quick Look target, app target, or DMG pipeline; or
- GPUI or another native dependency enters a release-sensitive artifact.

Do not infer compatibility from the final Mach-O load command alone. Preserve
the strict link, inspect the complete static archive, and verify the linked
binary's architecture, platform, minimum OS, and required ABI symbols.
