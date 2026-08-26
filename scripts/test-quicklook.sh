#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
project="${repo_root}/macos/UmarkQuickLook.xcodeproj"
derived_data="${repo_root}/target/quicklook-derived"
products_dir="${repo_root}/target/quicklook-dev"
diagnostics_dir="${repo_root}/target/quicklook-diagnostics"
bundle_id="io.umark.quicklook.devhost.preview"
expected_uti="net.daringfireball.markdown"
deployment_target="14.0"

if ! command -v grep >/dev/null 2>&1; then
  echo "Quick Look policy scan requires grep." >&2
  exit 1
fi

output_app="$(${script_dir}/build-quicklook.sh)"
output_extension="${output_app}/Contents/PlugIns/UmarkQuickLook.appex"
host_binary="${output_app}/Contents/MacOS/UmarkQuickLookDevHost"
extension_binary="${output_extension}/Contents/MacOS/UmarkQuickLook"
host_info="${output_app}/Contents/Info.plist"
extension_info="${output_extension}/Contents/Info.plist"

export MACOSX_DEPLOYMENT_TARGET="${deployment_target}"
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
unset RUSTC CARGO_BUILD_RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER \
  CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER RUSTC_BOOTSTRAP
mkdir -p "${diagnostics_dir}"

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
  test >&2

restored_app="$(${script_dir}/build-quicklook.sh)"
if [[ "${restored_app}" != "${output_app}" ]]; then
  echo "Post-test Quick Look build returned a different Development Host path." >&2
  exit 1
fi

for plist in "${host_info}" "${extension_info}"; do
  plutil -lint "${plist}" >&2
done
plutil -p "${extension_info}" >"${diagnostics_dir}/extension-info.txt"

extension_point="$(plutil -extract NSExtension.NSExtensionPointIdentifier raw -o - "${extension_info}")"
principal_class="$(plutil -extract NSExtension.NSExtensionPrincipalClass raw -o - "${extension_info}")"
data_based="$(plutil -extract NSExtension.NSExtensionAttributes.QLIsDataBasedPreview raw -o - "${extension_info}")"
supported_uti="$(plutil -extract NSExtension.NSExtensionAttributes.QLSupportedContentTypes.0 raw -o - "${extension_info}")"
if [[ "${extension_point}" != "com.apple.quicklook.preview" ||
      "${principal_class}" != "UmarkQuickLook.PreviewProvider" ||
      "${data_based}" != "true" ||
      "${supported_uti}" != "${expected_uti}" ]]; then
  cat "${diagnostics_dir}/extension-info.txt" >&2
  echo "Built Quick Look Extension Info.plist does not match the data-based contract." >&2
  exit 1
fi
if plutil -convert xml1 -o - "${extension_info}" | grep -Fq '<string>public.text</string>'; then
  echo "Quick Look Extension must not register public.text." >&2
  exit 1
fi

actual_uti="$(xcrun swift -e 'import UniformTypeIdentifiers; print(UTType(filenameExtension: "md", conformingTo: .plainText)?.identifier ?? "nil")')"
if [[ "${actual_uti}" != "${expected_uti}" ]]; then
  echo "UniformTypeIdentifiers resolved Markdown as ${actual_uti}, expected ${expected_uti}." >&2
  exit 1
fi
set +e
spotlight_uti="$(mdls -raw -name kMDItemContentType "${repo_root}/resources/fixtures/gfm.md")"
spotlight_status=$?
set -e
if [[ "${spotlight_status}" -ne 0 || -z "${spotlight_uti}" ||
      "${spotlight_uti}" == "(null)" ]]; then
  spotlight_state="unavailable"
  printf 'Spotlight metadata unavailable for the checkout fixture: status=%s value=%s\n' \
    "${spotlight_status}" "${spotlight_uti:-empty}" >&2
elif [[ "${spotlight_uti}" != "${expected_uti}" ]]; then
  echo "Spotlight resolved Markdown as ${spotlight_uti}, expected ${expected_uti}." >&2
  exit 1
else
  spotlight_state="verified"
fi

codesign --verify --deep --strict "${output_app}" >&2
codesign -d --entitlements :- "${output_extension}" \
  >"${diagnostics_dir}/extension-entitlements.plist" 2>"${diagnostics_dir}/codesign-entitlements.err"
plutil -lint "${diagnostics_dir}/extension-entitlements.plist" >&2
if [[ "$(plutil -extract 'com\.apple\.security\.app-sandbox' raw -o - "${diagnostics_dir}/extension-entitlements.plist")" != "true" ||
      "$(plutil -extract 'com\.apple\.security\.files\.user-selected\.read-only' raw -o - "${diagnostics_dir}/extension-entitlements.plist")" != "true" ]]; then
  echo "Quick Look Extension is missing its minimal read-only sandbox entitlements." >&2
  exit 1
fi
for forbidden_entitlement in \
  com.apple.security.network.client \
  com.apple.security.network.server \
  com.apple.security.files.downloads.read-only \
  com.apple.security.files.downloads.read-write \
  com.apple.security.files.user-selected.read-write \
  com.apple.security.application-groups \
  com.apple.security.get-task-allow \
  com.apple.security.temporary-exception.files.absolute-path.read-only \
  com.apple.security.temporary-exception.mach-lookup.global-name; do
  escaped_entitlement="${forbidden_entitlement//./\\.}"
  if plutil -extract "${escaped_entitlement}" raw -o - \
    "${diagnostics_dir}/extension-entitlements.plist" >/dev/null 2>&1; then
    echo "Quick Look Extension contains forbidden entitlement ${forbidden_entitlement}." >&2
    exit 1
  fi
done

for binary in "${host_binary}" "${extension_binary}"; do
  if [[ "$(xcrun lipo -archs "${binary}")" != "arm64" ]]; then
    file "${binary}" >&2
    echo "Quick Look product is not arm64-only: ${binary}" >&2
    exit 1
  fi
  build_version="$(xcrun vtool -show-build "${binary}")"
  platform="$(awk '$1 == "platform" { print $2 }' <<<"${build_version}" | sort -u)"
  minos="$(awk '$1 == "minos" { print $2 }' <<<"${build_version}" | sort -u)"
  if [[ "${platform}" != "MACOS" || "${minos}" != "${deployment_target}" ]]; then
    printf '%s\n' "${build_version}" >&2
    echo "Quick Look product must be macOS with minos ${deployment_target}." >&2
    exit 1
  fi
done

linked_frameworks="$(xcrun otool -L "${extension_binary}")"
for framework in QuickLookUI UniformTypeIdentifiers ImageIO; do
  if ! grep -Fq "/${framework}.framework/" <<<"${linked_frameworks}"; then
    printf '%s\n' "${linked_frameworks}" >&2
    echo "Quick Look Extension is missing ${framework}.framework." >&2
    exit 1
  fi
done
if grep -Fq '/WebKit.framework/' <<<"${linked_frameworks}"; then
  echo "Quick Look Extension must not link WebKit." >&2
  exit 1
fi

for fixture in ordinary.png ordinary.jpg ordinary.webp; do
  if [[ ! -f "${output_extension}/Contents/Resources/${fixture}" ]]; then
    echo "Quick Look Extension is missing bundled CID fixture ${fixture}." >&2
    exit 1
  fi
done

linked_symbols="$(xcrun nm -gU "${extension_binary}")"
for symbol in \
  _umark_ffi_version \
  _umark_quicklook_schema_version \
  _umark_render_quicklook \
  _umark_buffer_free; do
  if ! grep -Eq "[[:space:]]${symbol}$" <<<"${linked_symbols}"; then
    echo "Quick Look Extension is missing linked Rust symbol ${symbol}." >&2
    exit 1
  fi
done

if grep -nE 'WKWebView|WebView|URLSession|dataTask' \
  "${repo_root}/macos/UmarkQuickLook/"*.swift \
  "${repo_root}/macos/UmarkQuickLookCore/"*.swift >/dev/null; then
  echo "Quick Look production sources contain a forbidden WebView or network surface." >&2
  exit 1
fi
if grep -nE 'https?://' "${repo_root}/macos/UmarkQuickLook/"*.swift \
  "${repo_root}/macos/UmarkQuickLookCore/"*.swift >/dev/null; then
  echo "Quick Look production sources contain a remote URL." >&2
  exit 1
fi
if grep -nE 'startAccessingSecurityScopedResource|NSFilePresenter|NSIsRelatedItemType' \
  "${repo_root}/macos/UmarkQuickLook/PreviewProvider.swift" >/dev/null; then
  echo "Quick Look Extension must not attempt to expand Finder file authorization." >&2
  exit 1
fi
for placeholder_text in \
  'Local image unavailable in Finder Quick Look' \
  'Open in Umark to view this image'; do
  if ! grep -Fq "${placeholder_text}" \
    "${repo_root}/macos/UmarkQuickLookCore/QuickLookReplyFactory.swift"; then
    echo "Quick Look safe local-image placeholder contract is missing." >&2
    exit 1
  fi
done

registration="$(pluginkit -m -A -D -i "${bundle_id}")"
registration_state="not-registered"
if [[ -n "${registration}" ]]; then
  registration_state="registered"
fi

printf '%s\n' \
  "QLFinderAutoF1 body=passed localImages=placeholder network=disabled uti=${actual_uti} spotlight=${spotlight_state} hostArch=arm64 extensionArch=arm64 minos=${deployment_target} registration=${registration_state}"
