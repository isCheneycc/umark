#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
toolchain="1.97.1"
target_triple="aarch64-apple-darwin"
deployment_target="14.0"
version="0.1.0"
app_bundle_id="io.github.ischeneycc.umark"
extension_bundle_id="io.github.ischeneycc.umark.quicklook"
rustup_binary="${HOME}/.cargo/bin/rustup"
cargo_target_dir="${repo_root}/target/app-rustup-${toolchain}"
rust_binary="${cargo_target_dir}/${target_triple}/release/umark-app"
distribution_dir="${repo_root}/target/distribution"
app_bundle="${distribution_dir}/Umark.app"
dsym_bundle="${distribution_dir}/Umark.app.dSYM"
contents_dir="${app_bundle}/Contents"
quicklook_products="${repo_root}/target/app-quicklook-products"
quicklook_derived="${repo_root}/target/app-quicklook-derived"
quicklook_extension="${quicklook_products}/UmarkQuickLook.appex"
plist_template="${repo_root}/macos/UmarkApp/Info.plist.in"
icon_source="${repo_root}/resources/icons/umark/umark.icns"
notices_source="${repo_root}/THIRD_PARTY_NOTICES.md"
entitlements_source="${repo_root}/macos/Config/UmarkQuickLook.entitlements"
project="${repo_root}/macos/UmarkQuickLook.xcodeproj"

for tool in dsymutil dwarfdump git xcodebuild xcrun plutil iconutil strip xattr; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark App build requires ${tool}." >&2
    exit 1
  fi
done
if [[ "$(uname -s)" != "Darwin" || "$(uname -m)" != "arm64" ]]; then
  echo "Umark App build requires Apple Silicon macOS." >&2
  exit 1
fi
if [[ ! -x "${rustup_binary}" ]]; then
  echo "Umark App build requires the rustup shim at ${rustup_binary}." >&2
  exit 1
fi
for required in "${plist_template}" "${icon_source}" "${notices_source}" \
  "${entitlements_source}" "${project}"; do
  if [[ ! -e "${required}" ]]; then
    echo "Umark App build is missing required input ${required}." >&2
    exit 1
  fi
done
for override in RUSTC CARGO_BUILD_RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER \
  CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER RUSTFLAGS \
  CARGO_ENCODED_RUSTFLAGS RUSTC_BOOTSTRAP; do
  if [[ -n "${!override:-}" ]]; then
    echo "Umark App build rejects compiler override ${override}." >&2
    exit 1
  fi
done

export MACOSX_DEPLOYMENT_TARGET="${deployment_target}"
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
if [[ ! -d "${SDKROOT}" ]]; then
  echo "xcrun returned a missing macOS SDK." >&2
  exit 1
fi
actual_rustc="$(${rustup_binary} which --toolchain "${toolchain}" rustc)"
actual_cargo="$(${rustup_binary} which --toolchain "${toolchain}" cargo)"
toolchain_root="${HOME}/.rustup/toolchains/${toolchain}-${target_triple}/bin/"
if [[ "${actual_rustc}" != "${toolchain_root}"* || \
      "${actual_cargo}" != "${toolchain_root}"* || \
      "${actual_rustc}" == /opt/homebrew/* || \
      "${actual_cargo}" == /opt/homebrew/* ]]; then
  echo "Umark App build rejected a non-rustup compiler provenance." >&2
  exit 1
fi
rustc_version="$(${rustup_binary} run "${toolchain}" rustc --version --verbose)"
rust_release="$(awk '$1 == "release:" { print $2 }' <<<"${rustc_version}")"
rust_host="$(awk '$1 == "host:" { print $2 }' <<<"${rustc_version}")"
if [[ "${rust_release}" != "${toolchain}" || "${rust_host}" != "${target_triple}" ]]; then
  echo "Umark App build requires Rust ${toolchain} for ${target_triple}." >&2
  exit 1
fi

icon_probe="$(mktemp -d /tmp/umark-icon-probe.XXXXXX)"
cleanup_icon_probe() {
  if [[ -n "${icon_probe:-}" && "${icon_probe}" == /tmp/umark-icon-probe.* && -d "${icon_probe}" ]]; then
    rm -r "${icon_probe}"
  fi
}
trap cleanup_icon_probe EXIT
iconutil --convert iconset --output "${icon_probe}/Umark.iconset" "${icon_source}"
for icon_member in icon_16x16.png icon_16x16@2x.png icon_32x32.png \
  icon_32x32@2x.png icon_128x128.png icon_128x128@2x.png icon_256x256.png \
  icon_256x256@2x.png icon_512x512.png icon_512x512@2x.png; do
  if [[ ! -f "${icon_probe}/Umark.iconset/${icon_member}" ]]; then
    echo "Umark icon is missing ${icon_member}." >&2
    exit 1
  fi
done

export CARGO_TARGET_DIR="${cargo_target_dir}"
RUSTC="${actual_rustc}" \
RUSTC_WRAPPER="" \
RUSTC_WORKSPACE_WRAPPER="" \
RUSTFLAGS="--remap-path-prefix=${repo_root}=. -C debuginfo=1 -C split-debuginfo=off -C strip=none -C save-temps" \
"${rustup_binary}" run "${toolchain}" cargo build \
  --manifest-path "${repo_root}/Cargo.toml" \
  -p umark-app \
  --release \
  --target "${target_triple}" \
  --locked >&2
if [[ ! -x "${rust_binary}" ]]; then
  echo "Rust Release build did not produce ${rust_binary}." >&2
  exit 1
fi

export UMARK_QUICKLOOK_RUST_PROFILE="release"
mkdir -p "${quicklook_products}" "${quicklook_derived}"
xcodebuild \
  -quiet \
  -project "${project}" \
  -target UmarkQuickLook \
  -configuration Release \
  -sdk "${SDKROOT}" \
  OBJROOT="${quicklook_derived}/Build/Intermediates.noindex" \
  SYMROOT="${quicklook_products}" \
  ARCHS=arm64 \
  ONLY_ACTIVE_ARCH=YES \
  MACOSX_DEPLOYMENT_TARGET="${deployment_target}" \
  CONFIGURATION_BUILD_DIR="${quicklook_products}" \
  LIBRARY_SEARCH_PATHS="${repo_root}/target/quicklook-rustup-${toolchain}/${target_triple}/release" \
  PRODUCT_BUNDLE_IDENTIFIER="${extension_bundle_id}" \
  MARKETING_VERSION="${version}" \
  CURRENT_PROJECT_VERSION="$(git -C "${repo_root}" rev-list --count HEAD)" \
  CODE_SIGNING_ALLOWED=NO \
  CODE_SIGNING_REQUIRED=NO \
  DEVELOPMENT_TEAM= \
  build >&2
if [[ ! -d "${quicklook_extension}" ]]; then
  echo "Quick Look build did not produce ${quicklook_extension}." >&2
  exit 1
fi

if [[ -e "${app_bundle}" ]]; then
  if [[ "${app_bundle}" != "${repo_root}/target/distribution/Umark.app" ]]; then
    echo "Refusing to replace unexpected App Bundle path ${app_bundle}." >&2
    exit 1
  fi
  rm -r "${app_bundle}"
fi
if [[ -e "${dsym_bundle}" ]]; then
  if [[ "${dsym_bundle}" != "${repo_root}/target/distribution/Umark.app.dSYM" ]]; then
    echo "Refusing to replace unexpected dSYM path ${dsym_bundle}." >&2
    exit 1
  fi
  rm -r "${dsym_bundle}"
fi
mkdir -p "${contents_dir}/MacOS" "${contents_dir}/Resources" "${contents_dir}/PlugIns"
cp "${rust_binary}" "${contents_dir}/MacOS/Umark"
chmod 755 "${contents_dir}/MacOS/Umark"
if ! dsym_diagnostics="$(dsymutil "${contents_dir}/MacOS/Umark" -o "${dsym_bundle}" 2>&1)"; then
  printf '%s\n' "${dsym_diagnostics}" >&2
  echo "Umark dSYM generation failed." >&2
  exit 1
fi
if [[ -n "${dsym_diagnostics}" ]]; then
  printf '%s\n' "${dsym_diagnostics}" >&2
  if grep -Fq 'warning:' <<<"${dsym_diagnostics}"; then
    echo "Umark dSYM generation produced incomplete-symbol warnings." >&2
    exit 1
  fi
fi
strip -S "${contents_dir}/MacOS/Umark"
"${script_dir}/verify-dsym.sh" "${contents_dir}/MacOS/Umark" "${dsym_bundle}" >&2
cp "${icon_source}" "${contents_dir}/Resources/Umark.icns"
cp "${notices_source}" "${contents_dir}/Resources/THIRD_PARTY_NOTICES.md"
cp -R "${quicklook_extension}" "${contents_dir}/PlugIns/UmarkQuickLook.appex"
cp "${plist_template}" "${contents_dir}/Info.plist"
plutil -replace CFBundleIdentifier -string "${app_bundle_id}" "${contents_dir}/Info.plist"
plutil -replace CFBundleShortVersionString -string "${version}" "${contents_dir}/Info.plist"
plutil -replace CFBundleVersion -string "$(git -C "${repo_root}" rev-list --count HEAD)" \
  "${contents_dir}/Info.plist"
plutil -lint "${contents_dir}/Info.plist" >&2
xattr -cr "${app_bundle}"

printf '%s\n' "${app_bundle}"
