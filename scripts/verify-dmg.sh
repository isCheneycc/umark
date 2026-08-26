#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
version="0.1.0"
artifact_name="Umark-v${version}-arm64-unnotarized.dmg"
distribution_dir="${repo_root}/target/distribution"
dmg_path="${distribution_dir}/${artifact_name}"
checksum_path="${dmg_path}.sha256"
manifest_path="${distribution_dir}/Umark-v${version}-arm64-unnotarized.json"
diagnostics_dir="${distribution_dir}/verification"

for tool in codesign diskutil hdiutil plutil readlink shasum; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark DMG verification requires ${tool}." >&2
    exit 1
  fi
done
for artifact in "${dmg_path}" "${checksum_path}" "${manifest_path}"; do
  if [[ ! -f "${artifact}" ]]; then
    echo "Umark DMG verification is missing ${artifact}." >&2
    exit 1
  fi
done
mkdir -p "${diagnostics_dir}"
hdiutil verify "${dmg_path}" >"${diagnostics_dir}/dmg-verify.txt"
hdiutil imageinfo "${dmg_path}" >"${diagnostics_dir}/dmg-imageinfo.txt"
if ! grep -Eq 'Format:[[:space:]]+UDZO|Format Description:[[:space:]]+UDIF read-only compressed' \
  "${diagnostics_dir}/dmg-imageinfo.txt"; then
  cat "${diagnostics_dir}/dmg-imageinfo.txt" >&2
  echo "Umark DMG is not a compressed read-only UDZO image." >&2
  exit 1
fi
(cd "${distribution_dir}" && shasum -a 256 -c "$(basename "${checksum_path}")") \
  >"${diagnostics_dir}/dmg-sha-check.txt"
sha256="$(awk '{ print $1 }' "${checksum_path}")"
if [[ "$(awk '{ print $2 }' "${checksum_path}")" != "${artifact_name}" ]]; then
  cat "${checksum_path}" >&2
  echo "Umark checksum file does not use the fixed artifact basename." >&2
  exit 1
fi

for key_value in \
  'product:Umark' \
  'version:0.1.0' \
  'architecture:arm64' \
  'minimumMacOS:14.0' \
  'signing:ad-hoc' \
  'bundleIdentifier:io.github.ischeneycc.umark' \
  'quickLookExtensionIdentifier:io.github.ischeneycc.umark.quicklook' \
  'quickLookUTI:net.daringfireball.markdown' \
  "dmg:${artifact_name}" \
  "sha256:${sha256}"; do
  manifest_key="${key_value%%:*}"
  expected_value="${key_value#*:}"
  observed_value="$(plutil -extract "${manifest_key}" raw -o - "${manifest_path}")"
  if [[ "${observed_value}" != "${expected_value}" ]]; then
    echo "Umark manifest ${manifest_key} is ${observed_value}, expected ${expected_value}." >&2
    exit 1
  fi
done
if [[ "$(plutil -extract notarized raw -o - "${manifest_path}")" != "false" || \
      "$(plutil -extract commit raw -o - "${manifest_path}")" != "$(git -C "${repo_root}" rev-parse HEAD)" ]]; then
  echo "Umark manifest notarization or commit identity is incorrect." >&2
  exit 1
fi
if grep -E '/Users/|/home/|/private/|BuildMachine|HostName|hostname' "${manifest_path}" >/dev/null; then
  echo "Umark release manifest contains a user path or build-machine identity." >&2
  exit 1
fi

mountpoint="$(mktemp -d /tmp/umark-dmg-mount.XXXXXX)"
mounted=false
cleanup_mount() {
  if [[ "${mounted:-false}" == true ]]; then
    if ! hdiutil detach "${mountpoint}" >/dev/null; then
      echo "Umark DMG cleanup could not detach ${mountpoint}." >&2
    fi
  fi
  if [[ -n "${mountpoint:-}" && "${mountpoint}" == /tmp/umark-dmg-mount.* && -d "${mountpoint}" ]]; then
    rmdir "${mountpoint}" 2>/dev/null || true
  fi
}
trap cleanup_mount EXIT
hdiutil attach -readonly -nobrowse -mountpoint "${mountpoint}" "${dmg_path}" \
  >"${diagnostics_dir}/dmg-attach.txt"
mounted=true
diskutil info "${mountpoint}" >"${diagnostics_dir}/dmg-filesystem.txt"
if ! grep -Eq 'File System Personality:[[:space:]]+(Journaled )?HFS\+|Type \(Bundle\):[[:space:]]+hfs' \
  "${diagnostics_dir}/dmg-filesystem.txt"; then
  cat "${diagnostics_dir}/dmg-filesystem.txt" >&2
  echo "Mounted Umark DMG is not HFS+." >&2
  exit 1
fi

mounted_app="${mountpoint}/Umark.app"
if [[ ! -d "${mounted_app}" || ! -L "${mountpoint}/Applications" || \
      "$(readlink "${mountpoint}/Applications")" != "/Applications" ]]; then
  echo "Mounted Umark DMG does not contain the exact App and Applications link." >&2
  exit 1
fi
root_entries="$(find "${mountpoint}" -mindepth 1 -maxdepth 1 ! -name '.Trashes' ! -name '.fseventsd' | wc -l | tr -d ' ')"
if [[ "${root_entries}" != "2" ]]; then
  find "${mountpoint}" -mindepth 1 -maxdepth 1 -print >&2
  echo "Mounted Umark DMG contains unexpected root entries." >&2
  exit 1
fi
codesign --verify --deep --strict --verbose=4 "${mounted_app}" >&2
"${script_dir}/inspect-app.sh" "${mounted_app}" >&2
if find "${mountpoint}" \( -name '*.rs' -o -name '*.swift' -o -name Cargo.toml \
  -o -name UmarkQuickLookDevHost.app \) -print -quit | grep -q .; then
  echo "Mounted Umark DMG contains source or the Development Host." >&2
  exit 1
fi
hdiutil detach "${mountpoint}" >"${diagnostics_dir}/dmg-detach.txt"
mounted=false
rmdir "${mountpoint}"
trap - EXIT

size_bytes="$(stat -f '%z' "${dmg_path}")"
printf '%s\n' \
  "UmarkDMGVerifyF1 format=UDZO filesystem=HFS+ contents=app+applications-link signature=valid arch=arm64 minos=14.0 size=${size_bytes} sha256=${sha256}"
