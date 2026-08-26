#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
artifact_name="Umark-v0.1.0-arm64-unnotarized.dmg"
source_dmg="${repo_root}/target/distribution/${artifact_name}"
diagnostics_dir="${repo_root}/target/distribution/verification"

for tool in codesign ditto hdiutil spctl xattr; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark quarantine smoke test requires ${tool}." >&2
    exit 1
  fi
done
if [[ ! -f "${source_dmg}" ]]; then
  echo "Umark quarantine smoke test requires ${source_dmg}." >&2
  exit 1
fi
smoke_root="$(mktemp -d /tmp/umark-release-quarantine.XXXXXX)"
quarantine_dmg="${smoke_root}/${artifact_name}"
mountpoint="${smoke_root}/Mount"
installed_app="${smoke_root}/Applications/Umark.app"
mkdir -p "${mountpoint}" "${smoke_root}/Applications"
mounted=false
cleanup_smoke() {
  if [[ "${mounted:-false}" == true ]]; then
    if ! hdiutil detach "${mountpoint}" >/dev/null; then
      echo "Umark quarantine cleanup could not detach ${mountpoint}." >&2
    fi
  fi
  if [[ -n "${smoke_root:-}" && "${smoke_root}" == /tmp/umark-release-quarantine.* && -d "${smoke_root}" ]]; then
    rm -r "${smoke_root}"
  fi
}
trap cleanup_smoke EXIT

ditto "${source_dmg}" "${quarantine_dmg}"
xattr -w com.apple.quarantine '0081;00000000;Umark Step 15C;' "${quarantine_dmg}"
if [[ "$(xattr -p com.apple.quarantine "${quarantine_dmg}")" != '0081;00000000;Umark Step 15C;' ]]; then
  echo "Umark DMG quarantine attribute was not retained." >&2
  exit 1
fi
hdiutil attach -readonly -nobrowse -mountpoint "${mountpoint}" "${quarantine_dmg}" \
  >"${diagnostics_dir}/quarantine-dmg-attach.txt"
mounted=true
ditto "${mountpoint}/Umark.app" "${installed_app}"
quarantine_value="$(xattr -p com.apple.quarantine "${installed_app}" 2>/dev/null || true)"
if [[ -z "${quarantine_value}" ]]; then
  echo "Quarantine did not propagate from the test DMG to its copied App." >&2
  exit 1
fi
codesign --verify --deep --strict --verbose=4 "${installed_app}" >&2
set +e
spctl --assess --type execute --verbose=4 "${installed_app}" \
  >"${diagnostics_dir}/quarantine-release-spctl.out" \
  2>"${diagnostics_dir}/quarantine-release-spctl.txt"
spctl_status=$?
set -e
if [[ ${spctl_status} -eq 0 ]]; then
  echo "Gatekeeper unexpectedly accepted the quarantined unnotarized App." >&2
  exit 1
fi
hdiutil detach "${mountpoint}" >"${diagnostics_dir}/quarantine-dmg-detach.txt"
mounted=false

printf '%s\n' \
  "UmarkQuarantineF1 dmg=quarantined propagation=passed gatekeeper=expected-rejection override=not-attempted"
