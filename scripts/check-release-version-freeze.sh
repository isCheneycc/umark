#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
expected_version="0.1.0"

require_equal() {
  local label="$1"
  local observed="$2"
  local expected="$3"
  if [[ "${observed}" != "${expected}" ]]; then
    echo "Umark release version freeze mismatch for ${label}: ${observed:-<empty>} != ${expected}." >&2
    exit 1
  fi
}

workspace_version="$(awk '/^\[workspace.package\]/{seen=1; next} seen && /^version = /{gsub(/[" ]/, "", $3); print $3; exit}' "${repo_root}/Cargo.toml")"
plist_version="$(plutil -extract CFBundleShortVersionString raw -o - "${repo_root}/macos/UmarkApp/Info.plist.in")"
xcconfig_version="$(awk -F ' = ' '$1 == "MARKETING_VERSION" { print $2 }' "${repo_root}/macos/Config/Shared.xcconfig")"

require_equal 'Cargo workspace' "${workspace_version}" "${expected_version}"
require_equal 'App Info.plist' "${plist_version}" "${expected_version}"
require_equal 'Quick Look MARKETING_VERSION' "${xcconfig_version}" "${expected_version}"

for script in build-app.sh build-dmg.sh generate-release-manifest.sh verify-dmg.sh; do
  script_version="$(awk -F '[="]' '$1 == "version" { print $3; exit }' "${script_dir}/${script}")"
  require_equal "scripts/${script}" "${script_version}" "${expected_version}"
done

if ! grep -Fqx '# Umark 0.1.0' "${repo_root}/docs/RELEASE_NOTES_0.1.0.md"; then
  echo "Umark Release Notes version is not frozen to 0.1.0." >&2
  exit 1
fi
if ! grep -Fq 'tag="v${version}"' "${repo_root}/.github/workflows/release.yml"; then
  echo "Umark Release workflow does not derive the exact Tag from Cargo version." >&2
  exit 1
fi
for artifact in \
  Umark-v0.1.0-arm64-unnotarized.dmg \
  Umark-v0.1.0-arm64-unnotarized.dmg.sha256 \
  Umark-v0.1.0-arm64-unnotarized.json; do
  if ! grep -Fq "${artifact}" "${repo_root}/.github/workflows/release.yml"; then
    echo "Umark Release workflow is missing frozen artifact ${artifact}." >&2
    exit 1
  fi
done
if ! grep -Fq 'CURRENT_PROJECT_VERSION="$(git -C "${repo_root}" rev-list --count HEAD)"' \
  "${script_dir}/build-app.sh" || \
   ! grep -Fq 'CFBundleVersion -string "$(git -C "${repo_root}" rev-list --count HEAD)"' \
  "${script_dir}/build-app.sh"; then
  echo "Umark CFBundleVersion must remain derived from the commit count." >&2
  exit 1
fi
if grep -Eq 'CFBundleVersion[^\n]*55|CURRENT_PROJECT_VERSION[^\n]*55' \
  "${script_dir}/build-app.sh" "${repo_root}/.github/workflows/release.yml"; then
  echo "Umark release build number must not be hard-coded to Build 55." >&2
  exit 1
fi
if ! grep -Fq 'umark_macos::update::main_bundle_app_identity()' \
  "${repo_root}/apps/umark-app/src/update/runtime.rs"; then
  echo "Umark production update identity must continue to come from NSBundle." >&2
  exit 1
fi

printf 'UmarkReleaseVersionFreezeF1 version=%s tag=v%s architecture=arm64 minos=14.0 build=commit-count updater=NSBundle\n' \
  "${expected_version}" "${expected_version}"
