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

## Local application bundle

Build and inspect the formal arm64/macOS-14 application with:

```bash
make app
make inspect-app
make sign-app
make verify-app
make dmg
make verify-dmg
```

The current 0.1 artifact is ad-hoc signed and **not notarized**. Gatekeeper
rejection is expected. Read [`docs/INSTALLATION.md`](docs/INSTALLATION.md) and
[`docs/UNNOTARIZED_DISTRIBUTION.md`](docs/UNNOTARIZED_DISTRIBUTION.md) before
testing a downloaded build. The scripts do not install to `/Applications`.
The local DMG, fixed SHA-256 record, and release manifest contracts are in
[`docs/DMG_PACKAGING.md`](docs/DMG_PACKAGING.md) and
[`docs/RELEASE_ARTIFACTS.md`](docs/RELEASE_ARTIFACTS.md).

Validate the pinned official GitHub workflow policy with
`./scripts/check-github-workflows.sh`. `make release-dry-run` repeats all
release-sensitive build and packaging gates locally without creating a tag,
calling the GitHub API, or publishing a Release. See
[`docs/GITHUB_ACTIONS.md`](docs/GITHUB_ACTIONS.md) and
[`docs/GITHUB_RELEASE_WORKFLOW.md`](docs/GITHUB_RELEASE_WORKFLOW.md).

Umark also provides a manual **Umark → Check for Updates…** command. It reads
only the fixed `isCheneycc/umark` latest Release endpoint, accepts the exact
DMG/SHA/manifest contract, and downloads a verified candidate to the macOS
Caches directory. It never checks automatically, installs, replaces the App,
restarts, or clears quarantine. See
[`docs/UPDATE_CHECKING.md`](docs/UPDATE_CHECKING.md) and
[`docs/UPDATE_SECURITY_MODEL.md`](docs/UPDATE_SECURITY_MODEL.md).
