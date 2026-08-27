#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
candidate_dir="${1:-}"
tested_app="${2:-}"
expected_commit="${3:-}"
version="0.1.0"
base="Umark-v${version}-arm64-unnotarized"

if [[ ! -d "${candidate_dir}" || ! -d "${tested_app}" || \
      ! "${expected_commit}" =~ ^[0-9a-f]{40}$ ]] || \
   ! git -C "${repo_root}" cat-file -e "${expected_commit}^{commit}" 2>/dev/null; then
  echo "usage: $0 CANDIDATE_DIR TESTED_UMARK_APP EXPECTED_COMMIT" >&2
  exit 2
fi
for tool in codesign dwarfdump hdiutil plutil shasum; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark startup identity verification requires ${tool}." >&2
    exit 1
  fi
done

dmg_path="${candidate_dir}/${base}.dmg"
checksum_path="${dmg_path}.sha256"
manifest_path="${candidate_dir}/${base}.json"
for required in "${dmg_path}" "${checksum_path}" "${manifest_path}" \
  "${tested_app}/Contents/MacOS/Umark"; do
  if [[ ! -e "${required}" ]]; then
    echo "Umark startup identity verification is missing ${required}." >&2
    exit 1
  fi
done

dmg_sha="$(shasum -a 256 "${dmg_path}" | awk '{ print $1 }')"
if [[ "$(awk 'NF == 2 { print $1 }' "${checksum_path}")" != "${dmg_sha}" || \
      "$(plutil -extract commit raw -o - "${manifest_path}")" != "${expected_commit}" || \
      "$(plutil -extract sha256 raw -o - "${manifest_path}")" != "${dmg_sha}" ]]; then
  echo "Umark startup candidate checksum or manifest identity mismatch." >&2
  exit 1
fi

mountpoint="$(mktemp -d /tmp/umark-startup-identity.XXXXXX)"
mounted=false
cleanup_startup_identity() {
  if [[ "${mounted:-false}" == true ]]; then
    hdiutil detach "${mountpoint}" >/dev/null || \
      echo "Umark startup identity cleanup could not detach ${mountpoint}." >&2
  fi
  if [[ -n "${mountpoint:-}" && "${mountpoint}" == /tmp/umark-startup-identity.* && -d "${mountpoint}" ]]; then
    rmdir "${mountpoint}" 2>/dev/null || true
  fi
}
trap cleanup_startup_identity EXIT
hdiutil attach -readonly -nobrowse -mountpoint "${mountpoint}" "${dmg_path}" >/dev/null
mounted=true

candidate_app="${mountpoint}/Umark.app"
candidate_binary="${candidate_app}/Contents/MacOS/Umark"
tested_binary="${tested_app}/Contents/MacOS/Umark"
for app in "${candidate_app}" "${tested_app}"; do
  codesign --verify --deep --strict --verbose=4 "${app}" >&2
  "${script_dir}/inspect-app.sh" "${app}" "${expected_commit}" >&2
done

candidate_uuid="$(dwarfdump --uuid "${candidate_binary}" | awk '$3 == "(arm64)" { print toupper($2) }')"
tested_uuid="$(dwarfdump --uuid "${tested_binary}" | awk '$3 == "(arm64)" { print toupper($2) }')"
candidate_sha="$(shasum -a 256 "${candidate_binary}" | awk '{ print $1 }')"
tested_sha="$(shasum -a 256 "${tested_binary}" | awk '{ print $1 }')"
if [[ ! "${candidate_uuid}" =~ ^[0-9A-F-]{36}$ || \
      "${candidate_uuid}" != "${tested_uuid}" || \
      "${candidate_sha}" != "${tested_sha}" ]]; then
  printf '%s\n' \
    "Hosted candidate UUID: ${candidate_uuid}" \
    "Tested App UUID: ${tested_uuid}" \
    "Hosted candidate executable SHA-256: ${candidate_sha}" \
    "Tested App executable SHA-256: ${tested_sha}" >&2
  echo "Umark startup test App is not the exact App from the Hosted candidate DMG." >&2
  exit 1
fi

hdiutil detach "${mountpoint}" >/dev/null
mounted=false
rmdir "${mountpoint}"
trap - EXIT

build="$(plutil -extract CFBundleVersion raw -o - "${tested_app}/Contents/Info.plist")"
printf '%s\n' \
  "UmarkRCStartupIdentityF1 commit=${expected_commit} dmgSha256=${dmg_sha} build=${build} uuid=${tested_uuid} executableSha256=${tested_sha}"
