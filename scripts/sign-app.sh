#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
expected_app="${repo_root}/target/distribution/Umark.app"
entitlements="${repo_root}/macos/Config/UmarkQuickLook.entitlements"

for tool in codesign xattr; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark ad-hoc signing requires ${tool}." >&2
    exit 1
  fi
done
app_bundle="$(${script_dir}/build-app.sh)"
if [[ "${app_bundle}" != "${expected_app}" || ! -d "${app_bundle}" ]]; then
  echo "Umark signing refused unexpected App Bundle ${app_bundle}." >&2
  exit 1
fi
extension="${app_bundle}/Contents/PlugIns/UmarkQuickLook.appex"
if [[ ! -d "${extension}" || ! -f "${entitlements}" ]]; then
  echo "Umark signing requires the embedded Extension and canonical entitlements." >&2
  exit 1
fi

xattr -cr "${app_bundle}"
codesign \
  --force \
  --sign - \
  --timestamp=none \
  --entitlements "${entitlements}" \
  --generate-entitlement-der \
  "${extension}" >&2
codesign \
  --force \
  --sign - \
  --timestamp=none \
  "${app_bundle}" >&2
codesign --verify --deep --strict --verbose=4 "${app_bundle}" >&2

printf '%s\n' "${app_bundle}"
