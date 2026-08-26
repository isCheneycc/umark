#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
toolchain="1.97.1"
target_triple="aarch64-apple-darwin"
deployment_target="14.0"
target_dir="${repo_root}/target/ffi-rustup-${toolchain}"
static_library="${target_dir}/${target_triple}/debug/libumark_ffi.a"
output_binary="/tmp/umark-ffi-spike"
module_cache="${target_dir}/ffi-spike/module-cache"
diagnostics_dir="${target_dir}/ffi-spike/diagnostics"
archive_members="/tmp/umark-ffi-ar-members.txt"
raw_archive_nm_out="${diagnostics_dir}/archive-nm-default.out"
raw_archive_nm_err="${diagnostics_dir}/archive-nm-default.err"
archive_nm_out="${diagnostics_dir}/archive-nm-native.out"
archive_nm_err="${diagnostics_dir}/archive-nm-native.err"
binary_nm_out="${diagnostics_dir}/probe-nm.out"
binary_nm_err="${diagnostics_dir}/probe-nm.err"
archive_required_symbols=(
  _umark_ffi_version
  _umark_ffi_probe_roundtrip
  _umark_quicklook_schema_version
  _umark_render_quicklook
  _umark_buffer_free
)
probe_required_symbols=(
  _umark_ffi_version
  _umark_ffi_probe_roundtrip
  _umark_buffer_free
)

fail_toolchain() {
  printf '%s\n' \
    "Step 3D requires the rustup-managed Rust 1.97.1 toolchain." \
    "Homebrew Rust is not accepted for the macOS 14 staticlib build." >&2
  exit 1
}

if [[ "$(uname -s)" != "Darwin" || "$(uname -m)" != "arm64" ]]; then
  echo "Step 3D requires an Apple Silicon macOS host." >&2
  exit 1
fi

if ! command -v rustup >/dev/null 2>&1; then
  fail_toolchain
fi

rustup_binary="$(command -v rustup)"
rustc_shim="$(command -v rustc || true)"
cargo_shim="$(command -v cargo || true)"
expected_shim_dir="${HOME}/.cargo/bin"
if [[ "${rustup_binary}" != "${expected_shim_dir}/rustup" ||
      "${rustc_shim}" != "${expected_shim_dir}/rustc" ||
      "${cargo_shim}" != "${expected_shim_dir}/cargo" ]]; then
  fail_toolchain
fi

active_toolchain="$(cd "${repo_root}" && rustup show active-toolchain)"
if [[ "${active_toolchain}" != "${toolchain}-${target_triple}"* ]]; then
  fail_toolchain
fi

actual_rustc="$(rustup which --toolchain "${toolchain}" rustc)"
actual_cargo="$(rustup which --toolchain "${toolchain}" cargo)"
toolchain_root="${HOME}/.rustup/toolchains/${toolchain}-${target_triple}/bin/"
if [[ "${actual_rustc}" != "${toolchain_root}"* ||
      "${actual_cargo}" != "${toolchain_root}"* ||
      "${actual_rustc}" == /opt/homebrew/* ||
      "${actual_cargo}" == /opt/homebrew/* ||
      "${actual_rustc}" == *Cellar* ||
      "${actual_cargo}" == *Cellar* ]]; then
  fail_toolchain
fi

rustc_version="$(rustup run "${toolchain}" rustc --version --verbose)"
rust_release="$(awk '$1 == "release:" { print $2 }' <<<"${rustc_version}")"
rust_host="$(awk '$1 == "host:" { print $2 }' <<<"${rustc_version}")"
if [[ "${rust_release}" != "${toolchain}" || "${rust_host}" != "${target_triple}" ]]; then
  fail_toolchain
fi

for override in \
  RUSTC \
  CARGO_BUILD_RUSTC \
  RUSTC_WRAPPER \
  RUSTC_WORKSPACE_WRAPPER \
  CARGO_BUILD_RUSTC_WRAPPER \
  CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER; do
  if [[ -n "${!override:-}" ]]; then
    echo "Step 3D rejects compiler override ${override}; rustc provenance must be exact." >&2
    fail_toolchain
  fi
done

if [[ -n "${RUSTC_BOOTSTRAP:-}" ]]; then
  echo "Step 3D forbids RUSTC_BOOTSTRAP and nightly-only build-std workarounds." >&2
  exit 1
fi

if [[ "${MACOSX_DEPLOYMENT_TARGET:-}" != "${deployment_target}" ]]; then
  echo "Step 3D requires MACOSX_DEPLOYMENT_TARGET=${deployment_target}." >&2
  exit 1
fi

if [[ -z "${SDKROOT:-}" || ! -d "${SDKROOT}" ]]; then
  echo "Step 3D requires SDKROOT to name an existing macOS SDK directory." >&2
  exit 1
fi

if [[ -n "${CARGO_TARGET_DIR:-}" && "${CARGO_TARGET_DIR}" != "${target_dir}" ]]; then
  echo "Step 3D requires the isolated Cargo target directory: ${target_dir}" >&2
  exit 1
fi
export CARGO_TARGET_DIR="${target_dir}"

mkdir -p "${module_cache}" "${diagnostics_dir}"

RUSTC="${actual_rustc}" \
RUSTC_WRAPPER="" \
RUSTC_WORKSPACE_WRAPPER="" \
rustup run "${toolchain}" cargo build \
  --manifest-path "${repo_root}/Cargo.toml" \
  -p umark-ffi \
  --target "${target_triple}" \
  --locked

if [[ ! -f "${static_library}" ]]; then
  echo "Missing Rust static library: ${static_library}" >&2
  exit 1
fi

resolved_static_library="$(cd "$(dirname "${static_library}")" && pwd -P)/$(basename "${static_library}")"
resolved_target_dir="$(cd "${target_dir}" && pwd -P)"
if [[ "${resolved_static_library}" != "${resolved_target_dir}/"* ]]; then
  echo "Rust static library escaped the isolated target directory: ${resolved_static_library}" >&2
  exit 1
fi

file "${static_library}" >&2
static_architecture="$(xcrun lipo -archs "${static_library}")"
if [[ "${static_architecture}" != "arm64" ]]; then
  echo "Expected an arm64-only static library, found: ${static_architecture}" >&2
  exit 1
fi
printf 'Static library architecture: %s\n' "${static_architecture}" >&2

xcrun ar -t "${static_library}" >"${archive_members}"
if [[ ! -s "${archive_members}" ]]; then
  echo "Static library archive has no members: ${static_library}" >&2
  exit 1
fi

# Preserve and classify the default reader result before selecting the native
# Mach-O symbol tables. The accepted local and Hosted CI Xcode/Rust pairs
# report only the exact LLVM reader incompatibility and symbol-free-member
# diagnostics below. Any other message, status, or missing Umark export is a
# hard failure.
set +e
xcrun nm -gU "${static_library}" \
  >"${raw_archive_nm_out}" 2>"${raw_archive_nm_err}"
raw_archive_nm_status=$?
set -e

awk '{ print $NF }' "${raw_archive_nm_out}" | sort -u \
  >"${diagnostics_dir}/archive-symbols-default.txt"
for symbol in "${archive_required_symbols[@]}"; do
  if ! grep -Fxq "${symbol}" "${diagnostics_dir}/archive-symbols-default.txt"; then
    cat "${raw_archive_nm_err}" >&2
    echo "Default nm output is missing required FFI symbol: ${symbol}" >&2
    exit 1
  fi
done

if [[ "${raw_archive_nm_status}" -eq 0 ]]; then
  if [[ -s "${raw_archive_nm_err}" ]]; then
    cat "${raw_archive_nm_err}" >&2
    echo "Default nm returned status 0 with unexpected stderr." >&2
    exit 1
  fi
elif [[ "${raw_archive_nm_status}" -eq 1 ]]; then
  cat "${raw_archive_nm_err}" >&2
  if [[ ! -s "${raw_archive_nm_err}" ]]; then
    echo "Default nm returned status 1 without a diagnostic." >&2
    exit 1
  fi

  unexpected_nm_diagnostics="$(awk '
    /^[[:space:]]*$/ { next }
    /: no symbols$/ { next }
    /nm: error:/ &&
      /Unknown attribute kind \((102|105)\)/ &&
      /LLVM22\.1\.6-rust-1\.97\.1-stable/ &&
      /LLVM APPLE_1_(1700\.0\.13\.5|2100\.1\.1\.101)_0/ { next }
    { print }
  ' "${raw_archive_nm_err}")"
  if [[ -n "${unexpected_nm_diagnostics}" ]]; then
    printf 'Unclassified default nm diagnostics:\n%s\n' \
      "${unexpected_nm_diagnostics}" >&2
    exit 1
  fi
  echo "Default nm status 1 classified as the pinned LLVM metadata-reader incompatibility and symbol-free members." >&2
else
  cat "${raw_archive_nm_err}" >&2
  echo "Default nm failed with unexpected status ${raw_archive_nm_status}." >&2
  exit 1
fi

# The pinned Apple LLVM 17/21 default bitcode readers cannot decode LLVM 22
# metadata in Rust 1.97.1 archive members. Disable only that reader and audit
# the complete archive's native Mach-O globally-defined symbols. This second
# command must complete with status 0 and empty stderr.
set +e
xcrun nm --no-llvm-bc -gU "${static_library}" \
  >"${archive_nm_out}" 2>"${archive_nm_err}"
archive_nm_status=$?
set -e
if [[ "${archive_nm_status}" -ne 0 || -s "${archive_nm_err}" ]]; then
  cat "${archive_nm_err}" >&2
  echo "Complete static archive symbol inspection failed with status ${archive_nm_status}." >&2
  exit 1
fi

awk '{ print $NF }' "${archive_nm_out}" | sort -u >"${diagnostics_dir}/archive-symbols.txt"
for symbol in "${archive_required_symbols[@]}"; do
  if ! grep -Fxq "${symbol}" "${diagnostics_dir}/archive-symbols.txt"; then
    echo "Missing required FFI symbol in static archive: ${symbol}" >&2
    exit 1
  fi
done

xcrun swiftc \
  -swift-version 6 \
  -warnings-as-errors \
  -target arm64-apple-macosx14.0 \
  -sdk "${SDKROOT}" \
  -module-cache-path "${module_cache}" \
  -I "${repo_root}/macos/UmarkBridge" \
  -Xcc "-fmodule-map-file=${repo_root}/macos/UmarkBridge/module.modulemap" \
  "${repo_root}/macos/FFISpike/main.swift" \
  "${static_library}" \
  -Xlinker -deployment_target_mismatches \
  -Xlinker error \
  -o "${output_binary}"

file "${output_binary}" >&2
binary_architecture="$(xcrun lipo -archs "${output_binary}")"
if [[ "${binary_architecture}" != "arm64" ]]; then
  echo "Expected an arm64-only Swift Probe, found: ${binary_architecture}" >&2
  exit 1
fi
printf 'Swift Probe architecture: %s\n' "${binary_architecture}" >&2

if xcrun --find vtool >/dev/null 2>&1; then
  build_version="$(xcrun vtool -show-build "${output_binary}")"
  platform="$(awk '$1 == "platform" { print $2 }' <<<"${build_version}" | sort -u)"
  minos="$(awk '$1 == "minos" { print $2 }' <<<"${build_version}" | sort -u)"
  if [[ "${platform}" != "MACOS" || "${minos}" != "${deployment_target}" ]]; then
    printf '%s\n' "${build_version}" >&2
    echo "Swift Probe must be platform macOS with minos ${deployment_target}." >&2
    exit 1
  fi
else
  build_version="$(xcrun otool -l "${output_binary}")"
  platform="$(awk '/LC_BUILD_VERSION/ { in_build = 1; next } in_build && $1 == "platform" { print $2; in_build = 0 }' <<<"${build_version}" | sort -u)"
  minos="$(awk '/LC_BUILD_VERSION/ { in_build = 1; next } in_build && $1 == "minos" { print $2; in_build = 0 }' <<<"${build_version}" | sort -u)"
  if [[ "${platform}" != "1" || "${minos}" != "${deployment_target}" ]]; then
    printf '%s\n' "${build_version}" >&2
    echo "Swift Probe must be platform macOS with minos ${deployment_target}." >&2
    exit 1
  fi
fi
printf 'Swift Probe platform/minos: macOS %s\n' "${minos}" >&2

set +e
xcrun nm -gU "${output_binary}" >"${binary_nm_out}" 2>"${binary_nm_err}"
binary_nm_status=$?
set -e
if [[ "${binary_nm_status}" -ne 0 || -s "${binary_nm_err}" ]]; then
  cat "${binary_nm_err}" >&2
  echo "Swift Probe symbol inspection failed with status ${binary_nm_status}." >&2
  exit 1
fi

awk '{ print $NF }' "${binary_nm_out}" | sort -u >"${diagnostics_dir}/probe-symbols.txt"
for symbol in "${probe_required_symbols[@]}"; do
  if ! grep -Fxq "${symbol}" "${diagnostics_dir}/probe-symbols.txt"; then
    echo "Missing linked FFI symbol in Swift Probe: ${symbol}" >&2
    exit 1
  fi
done

printf '%s\n' "${output_binary}"
