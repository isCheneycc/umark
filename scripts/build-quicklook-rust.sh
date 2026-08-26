#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
toolchain="1.97.1"
target_triple="aarch64-apple-darwin"
deployment_target="14.0"
rustup_binary="${HOME}/.cargo/bin/rustup"
target_dir="${repo_root}/target/quicklook-rustup-${toolchain}"
profile="${UMARK_QUICKLOOK_RUST_PROFILE:-debug}"
if [[ "${profile}" != "debug" && "${profile}" != "release" ]]; then
  echo "Quick Look Rust profile must be debug or release, found ${profile}." >&2
  exit 1
fi
static_library="${target_dir}/${target_triple}/${profile}/libumark_ffi.a"
canonical_header="${repo_root}/crates/umark-ffi/include/umark_ffi.h"
module_map="${repo_root}/macos/UmarkBridge/module.modulemap"

if [[ "$(uname -s)" != "Darwin" || "$(uname -m)" != "arm64" ]]; then
  echo "Quick Look Rust build requires Apple Silicon macOS." >&2
  exit 1
fi
if [[ ! -x "${rustup_binary}" ]]; then
  echo "Quick Look Rust build requires the rustup shim at ${rustup_binary}." >&2
  exit 1
fi
if [[ ! -f "${canonical_header}" || ! -f "${module_map}" ]]; then
  echo "Quick Look Rust build requires the canonical FFI header and module map." >&2
  exit 1
fi
if ! grep -Fq 'header "../../crates/umark-ffi/include/umark_ffi.h"' "${module_map}"; then
  echo "UmarkBridge must import the one canonical FFI header without a copied header." >&2
  exit 1
fi

for override in \
  RUSTC \
  CARGO_BUILD_RUSTC \
  RUSTC_WRAPPER \
  RUSTC_WORKSPACE_WRAPPER \
  CARGO_BUILD_RUSTC_WRAPPER \
  CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER; do
  if [[ -n "${!override:-}" ]]; then
    echo "Quick Look Rust build rejects compiler override ${override}." >&2
    exit 1
  fi
done
if [[ -n "${RUSTC_BOOTSTRAP:-}" ]]; then
  echo "Quick Look Rust build forbids RUSTC_BOOTSTRAP." >&2
  exit 1
fi
if [[ -n "${RUSTFLAGS:-}" || -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
  echo "Quick Look Rust build rejects caller-provided Rust flags." >&2
  exit 1
fi
if [[ "${MACOSX_DEPLOYMENT_TARGET:-}" != "${deployment_target}" ]]; then
  echo "Quick Look Rust build requires MACOSX_DEPLOYMENT_TARGET=${deployment_target}." >&2
  exit 1
fi
if [[ -z "${SDKROOT:-}" || ! -d "${SDKROOT}" ]]; then
  echo "Quick Look Rust build requires an existing macOS SDKROOT." >&2
  exit 1
fi

actual_rustc="$(${rustup_binary} which --toolchain "${toolchain}" rustc)"
actual_cargo="$(${rustup_binary} which --toolchain "${toolchain}" cargo)"
toolchain_root="${HOME}/.rustup/toolchains/${toolchain}-${target_triple}/bin/"
if [[ "${actual_rustc}" != "${toolchain_root}"* ||
      "${actual_cargo}" != "${toolchain_root}"* ||
      "${actual_rustc}" == /opt/homebrew/* ||
      "${actual_cargo}" == /opt/homebrew/* ]]; then
  echo "Quick Look Rust build rejected a non-rustup compiler provenance." >&2
  exit 1
fi

rustc_version="$(${rustup_binary} run "${toolchain}" rustc --version --verbose)"
rust_release="$(awk '$1 == "release:" { print $2 }' <<<"${rustc_version}")"
rust_host="$(awk '$1 == "host:" { print $2 }' <<<"${rustc_version}")"
if [[ "${rust_release}" != "${toolchain}" || "${rust_host}" != "${target_triple}" ]]; then
  echo "Quick Look Rust build requires Rust ${toolchain} for ${target_triple}." >&2
  exit 1
fi

export CARGO_TARGET_DIR="${target_dir}"
export RUSTFLAGS="--remap-path-prefix=${repo_root}=."
if [[ "${profile}" == "release" ]]; then
  RUSTC="${actual_rustc}" \
  RUSTC_WRAPPER="" \
  RUSTC_WORKSPACE_WRAPPER="" \
  "${rustup_binary}" run "${toolchain}" cargo build \
    --manifest-path "${repo_root}/Cargo.toml" \
    -p umark-ffi \
    --target "${target_triple}" \
    --release \
    --locked >&2
else
  RUSTC="${actual_rustc}" \
  RUSTC_WRAPPER="" \
  RUSTC_WORKSPACE_WRAPPER="" \
  "${rustup_binary}" run "${toolchain}" cargo build \
    --manifest-path "${repo_root}/Cargo.toml" \
    -p umark-ffi \
    --target "${target_triple}" \
    --locked >&2
fi

if [[ ! -f "${static_library}" ]]; then
  echo "Quick Look Rust build did not produce ${static_library}." >&2
  exit 1
fi
architecture="$(xcrun lipo -archs "${static_library}")"
if [[ "${architecture}" != "arm64" ]]; then
  echo "Quick Look Rust static library must be arm64, found ${architecture}." >&2
  exit 1
fi

load_commands="$(xcrun otool -l "${static_library}")"
if ! awk '$1 == "minos" && $2 == "14.0" { found = 1 } END { exit !found }' \
  <<<"${load_commands}"; then
  echo "Quick Look Rust static library contains no macOS 14.0 build record." >&2
  exit 1
fi
if awk '$1 == "minos" && ($2 + 0) > 14.0 { found = 1 } END { exit !found }' \
  <<<"${load_commands}"; then
  echo "Quick Look Rust static library contains a build record newer than macOS 14.0." >&2
  exit 1
fi

symbols="$(xcrun nm --no-llvm-bc -gU "${static_library}")"
for symbol in \
  _umark_ffi_version \
  _umark_quicklook_schema_version \
  _umark_render_quicklook \
  _umark_buffer_free; do
  if ! grep -Eq "[[:space:]]${symbol}$" <<<"${symbols}"; then
    echo "Quick Look Rust static library is missing ${symbol}." >&2
    exit 1
  fi
done

printf '%s\n' "${static_library}"
