#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$repo_root"
export PATH="$HOME/.cargo/bin:$PATH"

export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
export CARGO_NET_OFFLINE=true
export CARGO_TERM_COLOR=never

rust_release="$(rustup run 1.97.1 rustc --version | awk '{print $2}')"
host_triple="$(rustup run 1.97.1 rustc --version --verbose | awk '/^host:/ {print $2}')"
if [[ "$rust_release" != "1.97.1" || "$host_triple" != "aarch64-apple-darwin" ]]; then
  printf 'release regression requires Rust 1.97.1 on aarch64-apple-darwin\n' >&2
  exit 1
fi

./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh
rustup run 1.97.1 cargo metadata --format-version 1 --locked --offline >/dev/null
rustup run 1.97.1 cargo test --workspace --release --locked --offline
rustup run 1.97.1 cargo bench --workspace --no-run --locked --offline
./scripts/test-ffi-spike.sh
./scripts/test-quicklook-payload.sh
./scripts/test-quicklook-core-probe.sh
./scripts/test-quicklook.sh

printf 'ReleaseRegressionF1 workspace=passed benchTargets=compiled FFI=F1 QLPayload=F1 QLCore=F1 QLFinderAuto=F1\n'
