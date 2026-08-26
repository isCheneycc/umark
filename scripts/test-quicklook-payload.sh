#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
toolchain="1.97.1"
target_triple="aarch64-apple-darwin"
deployment_target="14.0"
target_dir="${repo_root}/target/ffi-rustup-${toolchain}"
static_library="${target_dir}/${target_triple}/debug/libumark_ffi.a"
output_binary="/tmp/umark-quicklook-payload-probe"
module_cache="${target_dir}/quicklook-payload-probe/module-cache"

ffi_probe="$(${script_dir}/build-ffi-spike.sh)"
if [[ "${ffi_probe}" != "/tmp/umark-ffi-spike" || ! -x "${ffi_probe}" ]]; then
  echo "Existing FFI build did not produce the expected Probe." >&2
  exit 1
fi
if [[ ! -f "${static_library}" ]]; then
  echo "Missing Rust static library: ${static_library}" >&2
  exit 1
fi

mkdir -p "${module_cache}"
xcrun swiftc \
  -swift-version 6 \
  -warnings-as-errors \
  -target arm64-apple-macosx14.0 \
  -sdk "${SDKROOT}" \
  -module-cache-path "${module_cache}" \
  -I "${repo_root}/macos/UmarkBridge" \
  -Xcc "-fmodule-map-file=${repo_root}/macos/UmarkBridge/module.modulemap" \
  "${repo_root}/macos/QuickLookPayloadProbe/main.swift" \
  "${static_library}" \
  -Xlinker -deployment_target_mismatches \
  -Xlinker error \
  -o "${output_binary}"

architecture="$(xcrun lipo -archs "${output_binary}")"
if [[ "${architecture}" != "arm64" ]]; then
  echo "Quick Look Payload Probe must be arm64, found: ${architecture}" >&2
  exit 1
fi

if xcrun --find vtool >/dev/null 2>&1; then
  build_version="$(xcrun vtool -show-build "${output_binary}")"
  platform="$(awk '$1 == "platform" { print $2 }' <<<"${build_version}" | sort -u)"
  minos="$(awk '$1 == "minos" { print $2 }' <<<"${build_version}" | sort -u)"
  if [[ "${platform}" != "MACOS" || "${minos}" != "${deployment_target}" ]]; then
    printf '%s\n' "${build_version}" >&2
    echo "Quick Look Payload Probe must target macOS ${deployment_target}." >&2
    exit 1
  fi
else
  build_version="$(xcrun otool -l "${output_binary}")"
  platform="$(awk '/LC_BUILD_VERSION/ { in_build = 1; next } in_build && $1 == "platform" { print $2; in_build = 0 }' <<<"${build_version}" | sort -u)"
  minos="$(awk '/LC_BUILD_VERSION/ { in_build = 1; next } in_build && $1 == "minos" { print $2; in_build = 0 }' <<<"${build_version}" | sort -u)"
  if [[ "${platform}" != "1" || "${minos}" != "${deployment_target}" ]]; then
    printf '%s\n' "${build_version}" >&2
    echo "Quick Look Payload Probe must target macOS ${deployment_target}." >&2
    exit 1
  fi
fi

symbols="$(xcrun nm -gU "${output_binary}" | awk '{ print $NF }' | sort -u)"
for symbol in _umark_quicklook_schema_version _umark_render_quicklook _umark_buffer_free; do
  if ! grep -Fxq "${symbol}" <<<"${symbols}"; then
    echo "Quick Look Payload Probe is missing linked symbol: ${symbol}" >&2
    exit 1
  fi
done

probe_output="$("${output_binary}")"
if [[ "${probe_output}" != "QLPayloadF1" ]]; then
  echo "Quick Look Payload Probe expected QLPayloadF1, received: ${probe_output}" >&2
  exit 1
fi

printf 'QLPayloadF1\n'
