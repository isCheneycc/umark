#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
version="0.1.0"
expected_name="Umark-v${version}-arm64-unnotarized.dmg"
dmg_path="${1:-${repo_root}/target/distribution/${expected_name}}"
manifest_path="${2:-${repo_root}/target/distribution/Umark-v${version}-arm64-unnotarized.json}"

for tool in git plutil shasum; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark release manifest generation requires ${tool}." >&2
    exit 1
  fi
done
if [[ ! -f "${dmg_path}" || "$(basename "${dmg_path}")" != "${expected_name}" ]]; then
  echo "Umark release manifest requires ${expected_name}." >&2
  exit 1
fi
expected_manifest="${repo_root}/target/distribution/Umark-v${version}-arm64-unnotarized.json"
if [[ "${manifest_path}" != "${expected_manifest}" ]]; then
  echo "Umark release manifest refused unexpected output ${manifest_path}." >&2
  exit 1
fi

manifest_temp="$(mktemp /tmp/umark-release-manifest.XXXXXX)"
cleanup_manifest_temp() {
  if [[ -n "${manifest_temp:-}" && "${manifest_temp}" == /tmp/umark-release-manifest.* && -f "${manifest_temp}" ]]; then
    rm -f "${manifest_temp}"
  fi
}
trap cleanup_manifest_temp EXIT
sha256="$(shasum -a 256 "${dmg_path}" | awk '{ print $1 }')"
commit="$(git -C "${repo_root}" rev-parse HEAD)"

plutil -create xml1 "${manifest_temp}"
plutil -insert product -string Umark "${manifest_temp}"
plutil -insert version -string "${version}" "${manifest_temp}"
plutil -insert commit -string "${commit}" "${manifest_temp}"
plutil -insert architecture -string arm64 "${manifest_temp}"
plutil -insert minimumMacOS -string 14.0 "${manifest_temp}"
plutil -insert signing -string ad-hoc "${manifest_temp}"
plutil -insert notarized -bool false "${manifest_temp}"
plutil -insert bundleIdentifier -string io.github.ischeneycc.umark "${manifest_temp}"
plutil -insert quickLookExtensionIdentifier -string io.github.ischeneycc.umark.quicklook "${manifest_temp}"
plutil -insert quickLookUTI -string net.daringfireball.markdown "${manifest_temp}"
plutil -insert dmg -string "${expected_name}" "${manifest_temp}"
plutil -insert sha256 -string "${sha256}" "${manifest_temp}"
plutil -convert json -o "${manifest_path}" "${manifest_temp}"

printf '%s\n' "${manifest_path}"
