# Umark

Umark is an Apple Silicon macOS Markdown application under active development.
The current minimum deployment target is macOS 14.0.

## Development prerequisites

- Apple Silicon Mac running macOS;
- Xcode command-line tools and the macOS SDK;
- official `rustup` with the repository-pinned Rust 1.97.1 toolchain; and
- Swift supplied by Xcode.

Homebrew Rust may remain installed, but release-sensitive artifacts such as
the Rust/Swift static library, Quick Look extension, app, DMG, and release CI
must use the official rustup-managed toolchain.

Install the pinned toolchain components declared by `rust-toolchain.toml`, then
put the rustup shims first on `PATH`:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
rustup toolchain install 1.97.1 --profile minimal
rustup component add --toolchain 1.97.1 rustfmt clippy
rustup target add --toolchain 1.97.1 aarch64-apple-darwin
```

For macOS release-sensitive builds, also set:

```bash
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
```

The complete toolchain policy and verification commands are in
[`docs/TOOLCHAIN.md`](docs/TOOLCHAIN.md). Locked GPUI revisions and their
upgrade rules are in [`docs/DEPENDENCIES.md`](docs/DEPENDENCIES.md).
