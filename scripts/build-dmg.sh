#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
version="0.1.0"
artifact_name="Umark-v${version}-arm64-unnotarized.dmg"
distribution_dir="${repo_root}/target/distribution"
source_app="${distribution_dir}/Umark.app"
staging_dir="${repo_root}/target/dmg-staging"
dmg_path="${distribution_dir}/${artifact_name}"
checksum_path="${dmg_path}.sha256"
manifest_path="${distribution_dir}/Umark-v${version}-arm64-unnotarized.json"
force=false

if [[ ${1:-} == "--force" ]]; then
  force=true
  shift
fi
if [[ $# -ne 0 ]]; then
  echo "Usage: scripts/build-dmg.sh [--force]" >&2
  exit 1
fi
for tool in codesign ditto hdiutil shasum; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark DMG build requires ${tool}." >&2
    exit 1
  fi
done
if [[ ! -d "${source_app}" ]]; then
  echo "Umark DMG build requires the signed staging App at ${source_app}." >&2
  exit 1
fi
"${script_dir}/verify-app.sh" "${source_app}" >&2

for artifact in "${dmg_path}" "${checksum_path}" "${manifest_path}"; do
  if [[ -e "${artifact}" && "${force}" != true ]]; then
    echo "Refusing to overwrite existing release artifact ${artifact}; pass --force explicitly." >&2
    exit 1
  fi
done
if [[ "${force}" == true ]]; then
  for artifact in "${dmg_path}" "${checksum_path}" "${manifest_path}"; do
    if [[ "${artifact}" != "${distribution_dir}/"* ]]; then
      echo "Refusing to replace release artifact outside ${distribution_dir}." >&2
      exit 1
    fi
    if [[ -f "${artifact}" ]]; then
      rm -f "${artifact}"
    fi
  done
fi
if [[ -e "${staging_dir}" ]]; then
  if [[ "${staging_dir}" != "${repo_root}/target/dmg-staging" ]]; then
    echo "Refusing to replace unexpected DMG staging path ${staging_dir}." >&2
    exit 1
  fi
  rm -r "${staging_dir}"
fi
mkdir -p "${staging_dir}"
completed=false
cleanup_dmg_build() {
  if [[ -n "${staging_dir:-}" && "${staging_dir}" == "${repo_root}/target/dmg-staging" && -d "${staging_dir}" ]]; then
    rm -r "${staging_dir}"
  fi
  if [[ "${completed:-false}" != true && -n "${dmg_path:-}" && \
        "${dmg_path}" == "${distribution_dir}/${artifact_name}" && -f "${dmg_path}" ]]; then
    rm -f "${dmg_path}"
  fi
}
trap cleanup_dmg_build EXIT

ditto "${source_app}" "${staging_dir}/Umark.app"
ln -s /Applications "${staging_dir}/Applications"
codesign --verify --deep --strict --verbose=4 "${staging_dir}/Umark.app" >&2
hdiutil create \
  -volname "Umark ${version}" \
  -srcfolder "${staging_dir}" \
  -format UDZO \
  -fs HFS+ \
  "${dmg_path}" >&2

(cd "${distribution_dir}" && shasum -a 256 "${artifact_name}" >"${artifact_name}.sha256")
"${script_dir}/generate-release-manifest.sh" "${dmg_path}" "${manifest_path}" >/dev/null
completed=true
sha256="$(awk '{ print $1 }' "${checksum_path}")"
printf '%s\n' "${dmg_path}" "${checksum_path}" "${manifest_path}" "sha256=${sha256}"
