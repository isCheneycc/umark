#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
candidate_dir="${1:-${repo_root}/target/distribution}"
expected_ref="${2:-HEAD}"
expected_commit="$(git -C "${repo_root}" rev-parse --verify "${expected_ref}^{commit}")"
source_app="${candidate_dir}/Umark.app"
fixture_root="$(mktemp -d /tmp/umark-startup-identity-test.XXXXXX)"

cleanup_startup_identity_test() {
  if [[ -n "${fixture_root:-}" && "${fixture_root}" == /tmp/umark-startup-identity-test.* && -d "${fixture_root}" ]]; then
    rm -r "${fixture_root}"
  fi
}
trap cleanup_startup_identity_test EXIT

"${script_dir}/verify-startup-test-identity.sh" \
  "${candidate_dir}" "${source_app}" "${expected_commit}" >/dev/null

altered_app="${fixture_root}/Umark.app"
ditto "${source_app}" "${altered_app}"
strip -x "${altered_app}/Contents/MacOS/Umark" 2>/dev/null
codesign --force --sign - --timestamp=none "${altered_app}" >/dev/null 2>&1

set +e
"${script_dir}/verify-startup-test-identity.sh" \
  "${candidate_dir}" "${altered_app}" "${expected_commit}" \
  >"${fixture_root}/altered.out" 2>"${fixture_root}/altered.err"
altered_status=$?
set -e
if [[ ${altered_status} -eq 0 ]] || \
   ! grep -Fq 'Umark startup test App is not the exact App from the Hosted candidate DMG.' \
     "${fixture_root}/altered.err"; then
  cat "${fixture_root}/altered.out" "${fixture_root}/altered.err" >&2
  echo "Umark startup identity test did not reject an altered executable." >&2
  exit 1
fi

printf '%s\n' \
  'UmarkRCStartupIdentityTestsF1 exact=accepted alteredExecutable=rejected versionBuildInsufficient=true'
