#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
app_bundle="${1:-${repo_root}/target/distribution/Umark.app}"
expected_commit="${2:-HEAD}"
contents_dir="${app_bundle}/Contents"
app_binary="${contents_dir}/MacOS/Umark"
app_info="${contents_dir}/Info.plist"
extension="${contents_dir}/PlugIns/UmarkQuickLook.appex"
extension_binary="${extension}/Contents/MacOS/UmarkQuickLook"
extension_info="${extension}/Contents/Info.plist"
entitlements_source="${repo_root}/macos/Config/UmarkQuickLook.entitlements"
expected_app_id="io.github.ischeneycc.umark"
expected_extension_id="io.github.ischeneycc.umark.quicklook"
expected_version="0.1.0"
expected_minos="14.0"
expected_uti="net.daringfireball.markdown"

for tool in plutil xcrun lipo otool strings iconutil grep git; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark App inspection requires ${tool}." >&2
    exit 1
  fi
done
for required in "${app_binary}" "${app_info}" \
  "${contents_dir}/Resources/Umark.icns" \
  "${contents_dir}/Resources/THIRD_PARTY_NOTICES.md" \
  "${extension_binary}" "${extension_info}" "${entitlements_source}"; do
  if [[ ! -e "${required}" ]]; then
    echo "Umark App Bundle is missing ${required}." >&2
    exit 1
  fi
done
if [[ "$(find "${contents_dir}/PlugIns" -type d -name '*.appex' -maxdepth 1 | wc -l | tr -d ' ')" != "1" ]]; then
  echo "Umark App must embed exactly one App Extension." >&2
  exit 1
fi
if find "${app_bundle}" -name 'UmarkQuickLookDevHost*' -print -quit | grep -q .; then
  echo "Umark App must not embed the Quick Look Development Host." >&2
  exit 1
fi

plutil -lint "${app_info}" >&2
plutil -lint "${extension_info}" >&2
app_id="$(plutil -extract CFBundleIdentifier raw -o - "${app_info}")"
extension_id="$(plutil -extract CFBundleIdentifier raw -o - "${extension_info}")"
version="$(plutil -extract CFBundleShortVersionString raw -o - "${app_info}")"
build_number="$(plutil -extract CFBundleVersion raw -o - "${app_info}")"
if ! git -C "${repo_root}" cat-file -e "${expected_commit}^{commit}" 2>/dev/null; then
  echo "Umark App inspection requires an existing expected commit: ${expected_commit}." >&2
  exit 1
fi
expected_build_number="$(git -C "${repo_root}" rev-list --count "${expected_commit}")"
if [[ "${app_id}" != "${expected_app_id}" || \
      "${extension_id}" != "${expected_extension_id}" || \
      "${version}" != "${expected_version}" || \
      "${build_number}" != "${expected_build_number}" ]]; then
  echo "Umark App identity/version mismatch: app=${app_id} extension=${extension_id} version=${version} build=${build_number}." >&2
  exit 1
fi
if [[ "$(plutil -extract CFBundleExecutable raw -o - "${app_info}")" != "Umark" || \
      "$(plutil -extract CFBundlePackageType raw -o - "${app_info}")" != "APPL" || \
      "$(plutil -extract LSMinimumSystemVersion raw -o - "${app_info}")" != "${expected_minos}" || \
      "$(plutil -extract CFBundleDocumentTypes.0.CFBundleTypeRole raw -o - "${app_info}")" != "Editor" || \
      "$(plutil -extract CFBundleDocumentTypes.0.LSHandlerRank raw -o - "${app_info}")" != "Alternate" || \
      "$(plutil -extract CFBundleDocumentTypes.0.LSItemContentTypes.0 raw -o - "${app_info}")" != "${expected_uti}" ]]; then
  echo "Umark App Info.plist does not match the formal application/document contract." >&2
  exit 1
fi
extensions_json="$(plutil -extract CFBundleDocumentTypes.0.CFBundleTypeExtensions json -o - "${app_info}")"
for markdown_extension in md markdown mdown mkd mkdn; do
  if ! grep -Eq "\"${markdown_extension}\"" <<<"${extensions_json}"; then
    echo "Umark App is missing Markdown extension ${markdown_extension}." >&2
    exit 1
  fi
done
if grep -Fq 'public.text' < <(plutil -convert xml1 -o - "${app_info}"); then
  echo "Umark App must not claim public.text." >&2
  exit 1
fi

extension_point="$(plutil -extract NSExtension.NSExtensionPointIdentifier raw -o - "${extension_info}")"
data_based="$(plutil -extract NSExtension.NSExtensionAttributes.QLIsDataBasedPreview raw -o - "${extension_info}")"
extension_uti="$(plutil -extract NSExtension.NSExtensionAttributes.QLSupportedContentTypes.0 raw -o - "${extension_info}")"
if [[ "${extension_point}" != "com.apple.quicklook.preview" || \
      "${data_based}" != "true" || "${extension_uti}" != "${expected_uti}" ]]; then
  echo "Embedded Quick Look Extension does not match its data-based Markdown contract." >&2
  exit 1
fi
if grep -Fq 'public.text' < <(plutil -convert xml1 -o - "${extension_info}"); then
  echo "Quick Look Extension must not claim public.text." >&2
  exit 1
fi

for binary in "${app_binary}" "${extension_binary}"; do
  if [[ "$(xcrun lipo -archs "${binary}")" != "arm64" ]]; then
    file "${binary}" >&2
    echo "Umark product is not arm64-only: ${binary}." >&2
    exit 1
  fi
  build_version="$(xcrun vtool -show-build "${binary}")"
  platform="$(awk '$1 == "platform" { print $2 }' <<<"${build_version}" | sort -u)"
  minos="$(awk '$1 == "minos" { print $2 }' <<<"${build_version}" | sort -u)"
  if [[ "${platform}" != "MACOS" || "${minos}" != "${expected_minos}" ]]; then
    printf '%s\n' "${build_version}" >&2
    echo "Umark product must be macOS with minos ${expected_minos}: ${binary}." >&2
    exit 1
  fi
  linked="$(otool -L "${binary}" | tail -n +2)"
  if grep -Eq '/opt/homebrew|/usr/local|/Users/|target/debug' <<<"${linked}"; then
    printf '%s\n' "${linked}" >&2
    echo "Umark product links a forbidden development or user-path dependency: ${binary}." >&2
    exit 1
  fi
done
if otool -L "${extension_binary}" | grep -Fq '/WebKit.framework/'; then
  echo "Quick Look Extension must not link WebKit." >&2
  exit 1
fi
if grep -nE 'WKWebView|WebView|URLSession|dataTask' \
  "${repo_root}/macos/UmarkQuickLook/"*.swift \
  "${repo_root}/macos/UmarkQuickLookCore/"*.swift >/dev/null; then
  echo "Quick Look production sources contain a forbidden WebView or network surface." >&2
  exit 1
fi

if [[ "$(plutil -extract 'com\.apple\.security\.app-sandbox' raw -o - "${entitlements_source}")" != "true" || \
      "$(plutil -extract 'com\.apple\.security\.files\.user-selected\.read-only' raw -o - "${entitlements_source}")" != "true" ]]; then
  echo "Quick Look entitlement source is missing its minimal sandbox contract." >&2
  exit 1
fi
for forbidden_entitlement in com.apple.security.network.client com.apple.security.network.server \
  com.apple.security.application-groups com.apple.security.files.downloads.read-only \
  com.apple.security.files.user-selected.read-write; do
  escaped_entitlement="${forbidden_entitlement//./\.}"
  if plutil -extract "${escaped_entitlement}" raw -o - "${entitlements_source}" >/dev/null 2>&1; then
    echo "Quick Look entitlement source contains forbidden ${forbidden_entitlement}." >&2
    exit 1
  fi
done

icon_probe="$(mktemp -d /tmp/umark-inspect-icon.XXXXXX)"
cleanup_icon_probe() {
  if [[ -n "${icon_probe:-}" && "${icon_probe}" == /tmp/umark-inspect-icon.* && -d "${icon_probe}" ]]; then
    rm -r "${icon_probe}"
  fi
}
trap cleanup_icon_probe EXIT
iconutil --convert iconset --output "${icon_probe}/Umark.iconset" \
  "${contents_dir}/Resources/Umark.icns"
if [[ "$(find "${icon_probe}/Umark.iconset" -type f -name '*.png' | wc -l | tr -d ' ')" != "10" ]]; then
  echo "Bundled Umark icon does not contain the ten required representations." >&2
  exit 1
fi

while IFS= read -r bundled_file; do
  if strings "${bundled_file}" 2>/dev/null | grep -Fq "${repo_root}"; then
    echo "Umark App Bundle contains the repository absolute path in ${bundled_file}." >&2
    exit 1
  fi
done < <(find "${app_bundle}" -type f -print)
if grep -aRFq 'io.umark.quicklook.devhost' "${app_bundle}" || \
   grep -aRFq 'UmarkQuickLookDevHost' "${app_bundle}"; then
  echo "Umark App Bundle contains a Development Host identity." >&2
  exit 1
fi

printf '%s\n' \
  "UmarkAppInspectF1 app=${app_id} extension=${extension_id} version=${version} build=${build_number} arch=arm64 minos=${expected_minos} uti=${expected_uti}"
