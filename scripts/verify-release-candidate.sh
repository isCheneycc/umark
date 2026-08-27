#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
candidate_dir="${1:-${repo_root}/target/release-candidate/rc1}"
expected_commit="${2:-}"
version="0.1.0"
base="Umark-v${version}-arm64-unnotarized"
dmg_path="${candidate_dir}/${base}.dmg"
checksum_path="${dmg_path}.sha256"
manifest_path="${candidate_dir}/${base}.json"
dsym_bundle="${candidate_dir}/Umark.app.dSYM"
diagnostics_dir="${candidate_dir}/verification"

if [[ ! "${expected_commit}" =~ ^[0-9a-f]{40}$ ]] || \
   ! git -C "${repo_root}" cat-file -e "${expected_commit}^{commit}" 2>/dev/null; then
  echo "usage: $0 [CANDIDATE_DIR] EXPECTED_COMMIT" >&2
  exit 2
fi
for tool in codesign diskutil hdiutil jq plutil readlink shasum xcrun; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark RC verification requires ${tool}." >&2
    exit 1
  fi
done
for artifact in "${dmg_path}" "${checksum_path}" "${manifest_path}"; do
  if [[ ! -f "${artifact}" ]]; then
    echo "Umark RC verification is missing ${artifact}." >&2
    exit 1
  fi
done
if [[ ! -d "${dsym_bundle}" ]]; then
  echo "Umark RC verification is missing ${dsym_bundle}." >&2
  exit 1
fi
mkdir -p "${diagnostics_dir}"

sha256="$(shasum -a 256 "${dmg_path}" | awk '{print $1}')"
if [[ "$(awk 'NF == 2 {print $1}' "${checksum_path}")" != "${sha256}" || \
      "$(awk 'NF == 2 {print $2}' "${checksum_path}")" != "${base}.dmg" ]]; then
  cat "${checksum_path}" >&2
  echo "Umark RC checksum record does not match the exact hosted DMG." >&2
  exit 1
fi
(cd "${candidate_dir}" && shasum -a 256 -c "$(basename "${checksum_path}")") \
  >"${diagnostics_dir}/sha256.txt"

expected_keys='["architecture","bundleIdentifier","commit","dmg","minimumMacOS","notarized","product","quickLookExtensionIdentifier","quickLookUTI","sha256","signing","version"]'
if [[ "$(jq -c 'keys' "${manifest_path}")" != "${expected_keys}" ]]; then
  jq -c 'keys' "${manifest_path}" >&2
  echo "Umark RC manifest has an unexpected schema." >&2
  exit 1
fi
for pair in \
  'product:Umark' \
  'version:0.1.0' \
  "commit:${expected_commit}" \
  'architecture:arm64' \
  'minimumMacOS:14.0' \
  'signing:ad-hoc' \
  'bundleIdentifier:io.github.ischeneycc.umark' \
  'quickLookExtensionIdentifier:io.github.ischeneycc.umark.quicklook' \
  'quickLookUTI:net.daringfireball.markdown' \
  "dmg:${base}.dmg" \
  "sha256:${sha256}"; do
  key="${pair%%:*}"
  expected="${pair#*:}"
  observed="$(plutil -extract "${key}" raw -o - "${manifest_path}")"
  if [[ "${observed}" != "${expected}" ]]; then
    echo "Umark RC manifest ${key} is ${observed}, expected ${expected}." >&2
    exit 1
  fi
done
if [[ "$(plutil -extract notarized raw -o - "${manifest_path}")" != "false" ]] || \
   grep -E '/Users/|/home/|/private/|BuildMachine|HostName|hostname' "${manifest_path}" >/dev/null; then
  echo "Umark RC manifest has incorrect trust state or host identity." >&2
  exit 1
fi

hdiutil verify "${dmg_path}" >"${diagnostics_dir}/dmg-verify.txt"
hdiutil imageinfo "${dmg_path}" >"${diagnostics_dir}/dmg-imageinfo.txt"
if ! grep -Eq 'Format:[[:space:]]+UDZO|Format Description:[[:space:]]+UDIF read-only compressed' \
  "${diagnostics_dir}/dmg-imageinfo.txt"; then
  echo "Umark RC DMG is not compressed read-only UDZO." >&2
  exit 1
fi

mountpoint="$(mktemp -d /tmp/umark-rc-verify.XXXXXX)"
mounted=false
cleanup_rc_verify() {
  if [[ "${mounted:-false}" == true ]]; then
    hdiutil detach "${mountpoint}" >/dev/null || \
      echo "Umark RC cleanup could not detach ${mountpoint}." >&2
  fi
  if [[ -n "${mountpoint:-}" && "${mountpoint}" == /tmp/umark-rc-verify.* && -d "${mountpoint}" ]]; then
    rmdir "${mountpoint}" 2>/dev/null || true
  fi
}
trap cleanup_rc_verify EXIT
hdiutil attach -readonly -nobrowse -mountpoint "${mountpoint}" "${dmg_path}" \
  >"${diagnostics_dir}/dmg-attach.txt"
mounted=true
diskutil info "${mountpoint}" >"${diagnostics_dir}/dmg-filesystem.txt"
if ! grep -Eq 'File System Personality:[[:space:]]+(Journaled )?HFS\+|Type \(Bundle\):[[:space:]]+hfs' \
  "${diagnostics_dir}/dmg-filesystem.txt"; then
  echo "Umark RC mounted filesystem is not HFS+." >&2
  exit 1
fi

app="${mountpoint}/Umark.app"
extension="${app}/Contents/PlugIns/UmarkQuickLook.appex"
if [[ ! -d "${app}" || ! -L "${mountpoint}/Applications" || \
      "$(readlink "${mountpoint}/Applications")" != "/Applications" ]]; then
  echo "Umark RC DMG root is missing the exact App and Applications link." >&2
  exit 1
fi
root_entries="$(find "${mountpoint}" -mindepth 1 -maxdepth 1 ! -name '.Trashes' ! -name '.fseventsd' | wc -l | tr -d ' ')"
if [[ "${root_entries}" != "2" ]]; then
  find "${mountpoint}" -mindepth 1 -maxdepth 1 -print >&2
  echo "Umark RC DMG has unexpected root entries." >&2
  exit 1
fi
codesign --verify --deep --strict --verbose=4 "${app}" >&2
"${script_dir}/inspect-app.sh" "${app}" "${expected_commit}" >&2

codesign -dv --verbose=4 "${app}" 2>"${diagnostics_dir}/app-signature.txt"
codesign -dv --verbose=4 "${extension}" 2>"${diagnostics_dir}/extension-signature.txt"
for report in "${diagnostics_dir}/app-signature.txt" "${diagnostics_dir}/extension-signature.txt"; do
  if ! grep -Fq 'Signature=adhoc' "${report}" || grep -Eq '^Authority=|flags=.*runtime' "${report}"; then
    cat "${report}" >&2
    echo "Umark RC product is not plain ad-hoc signed." >&2
    exit 1
  fi
done
codesign -d --entitlements :- "${app}" >"${diagnostics_dir}/app-entitlements.plist" 2>/dev/null || true
codesign -d --entitlements :- "${extension}" >"${diagnostics_dir}/extension-entitlements.plist" 2>/dev/null
plutil -lint "${diagnostics_dir}/extension-entitlements.plist" >&2
if [[ "$(plutil -extract 'com\.apple\.security\.app-sandbox' raw -o - "${diagnostics_dir}/extension-entitlements.plist")" != "true" || \
      "$(plutil -extract 'com\.apple\.security\.files\.user-selected\.read-only' raw -o - "${diagnostics_dir}/extension-entitlements.plist")" != "true" ]]; then
  echo "Umark RC Extension is missing its exact read-only Sandbox contract." >&2
  exit 1
fi
if [[ "$(grep -Ec '^    [^ ]+ = ' < <(/usr/libexec/PlistBuddy -c Print "${diagnostics_dir}/extension-entitlements.plist"))" != "2" ]]; then
  echo "Umark RC Extension contains unexpected entitlements." >&2
  exit 1
fi
for forbidden in com.apple.security.network.client com.apple.security.network.server \
  com.apple.security.application-groups com.apple.security.files.downloads.read-only \
  com.apple.security.files.user-selected.read-write com.apple.security.get-task-allow; do
  escaped="${forbidden//./\.}"
  if plutil -extract "${escaped}" raw -o - "${diagnostics_dir}/extension-entitlements.plist" >/dev/null 2>&1; then
    echo "Umark RC Extension contains forbidden entitlement ${forbidden}." >&2
    exit 1
  fi
done
if [[ -s "${diagnostics_dir}/app-entitlements.plist" ]]; then
  app_entitlements="$(plutil -convert json -o - "${diagnostics_dir}/app-entitlements.plist" | tr -d '[:space:]')"
  if [[ "${app_entitlements}" != '{}' ]]; then
    echo "Umark RC main App contains unexpected entitlements." >&2
    exit 1
  fi
fi
if find "${mountpoint}" \( -name '*.rs' -o -name '*.swift' -o -name Cargo.toml \
  -o -name UmarkQuickLookDevHost.app \) -print -quit | grep -q .; then
  echo "Umark RC contains source or the Quick Look Development Host." >&2
  exit 1
fi
app_binary="${app}/Contents/MacOS/Umark"
"${script_dir}/verify-dsym.sh" "${app_binary}" "${dsym_bundle}" >&2
app_uuid="$(dwarfdump --uuid "${app_binary}" | awk '$3 == "(arm64)" { print toupper($2) }')"
if ! grep -aFq 'https://api.github.com/repos/isCheneycc/umark/releases/latest' "${app_binary}" || \
   grep -aFq 'Update Checker Fixtures' "${app_binary}"; then
  echo "Umark RC updater is not the production-only fixed endpoint build." >&2
  exit 1
fi
for required_note in \
  'ad-hoc-signed, unnotarized Apple Silicon application' \
  'macOS may block the first launch.'; do
  if ! grep -Fq "${required_note}" "${repo_root}/docs/RELEASE_NOTES_0.1.0.md"; then
    echo "Umark RC release notes are missing: ${required_note}" >&2
    exit 1
  fi
done

hdiutil detach "${mountpoint}" >"${diagnostics_dir}/dmg-detach.txt"
mounted=false
rmdir "${mountpoint}"
trap - EXIT

printf '%s\n' \
  "UmarkRCVerifyF1 commit=${expected_commit} sha256=${sha256} uuid=${app_uuid} app=arm64/minos14.0 extension=arm64/minos14.0 signature=adhoc notarized=false uti=net.daringfireball.markdown entitlements=minimal root=exact updater=production dsym=private-matched"
