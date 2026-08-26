#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
project="${repo_root}/macos/UmarkQuickLook.xcodeproj"
derived_data="${repo_root}/target/quicklook-derived"
products_dir="${repo_root}/target/quicklook-dev"
output_app="${products_dir}/UmarkQuickLookDevHost.app"
output_extension="${output_app}/Contents/PlugIns/UmarkQuickLook.appex"
extension_entitlements="${repo_root}/macos/Config/UmarkQuickLook.entitlements"
deployment_target="14.0"

for tool in xcodebuild xcrun codesign plutil; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Quick Look build requires ${tool}." >&2
    exit 1
  fi
done
if [[ ! -d "${project}" ]]; then
  echo "Missing Quick Look Xcode project: ${project}" >&2
  exit 1
fi
if [[ "$(uname -s)" != "Darwin" || "$(uname -m)" != "arm64" ]]; then
  echo "Quick Look build requires Apple Silicon macOS." >&2
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET="${deployment_target}"
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
if [[ ! -d "${SDKROOT}" ]]; then
  echo "xcrun returned a missing macOS SDK." >&2
  exit 1
fi
unset RUSTC CARGO_BUILD_RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER \
  CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER RUSTC_BOOTSTRAP

static_library="$(${script_dir}/build-quicklook-rust.sh)"
if [[ ! -f "${static_library}" ]]; then
  echo "Quick Look Rust build returned a missing static library." >&2
  exit 1
fi

mkdir -p "${derived_data}" "${products_dir}"
xcodebuild \
  -quiet \
  -project "${project}" \
  -scheme UmarkQuickLook \
  -configuration Debug \
  -sdk "${SDKROOT}" \
  -derivedDataPath "${derived_data}" \
  -destination "platform=macOS,arch=arm64" \
  ARCHS=arm64 \
  ONLY_ACTIVE_ARCH=YES \
  MACOSX_DEPLOYMENT_TARGET="${deployment_target}" \
  CONFIGURATION_BUILD_DIR="${products_dir}" \
  CODE_SIGN_STYLE=Manual \
  CODE_SIGN_IDENTITY=- \
  DEVELOPMENT_TEAM= \
  build >&2

if [[ ! -d "${output_app}" || ! -d "${output_extension}" ]]; then
  echo "Quick Look build did not produce the Host and embedded Extension." >&2
  exit 1
fi

codesign --force --sign - --timestamp=none \
  --entitlements "${extension_entitlements}" \
  --generate-entitlement-der \
  "${output_extension}" >&2
codesign --force --sign - --timestamp=none "${output_app}" >&2
codesign --verify --deep --strict "${output_app}" >&2

printf '%s\n' "${output_app}"
