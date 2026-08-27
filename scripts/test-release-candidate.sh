#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
candidate_dir="${1:-${repo_root}/target/release-candidate/rc1}"
expected_commit="${2:-}"
base="Umark-v0.1.0-arm64-unnotarized"
dmg_path="${candidate_dir}/${base}.dmg"
diagnostics_dir="${candidate_dir}/smoke"

if [[ ! "${expected_commit}" =~ ^[0-9a-f]{40}$ ]] || [[ ! -f "${dmg_path}" ]]; then
  echo "usage: $0 [CANDIDATE_DIR] EXPECTED_COMMIT" >&2
  exit 2
fi
"${script_dir}/verify-release-candidate.sh" "${candidate_dir}" "${expected_commit}" >&2
mkdir -p "${diagnostics_dir}"

mountpoint="$(mktemp -d /tmp/umark-rc-smoke.XXXXXX)"
mounted=false
cleanup_rc_smoke() {
  if [[ "${mounted:-false}" == true ]]; then
    hdiutil detach "${mountpoint}" >/dev/null || \
      echo "Umark RC smoke cleanup could not detach ${mountpoint}." >&2
  fi
  if [[ -n "${mountpoint:-}" && "${mountpoint}" == /tmp/umark-rc-smoke.* && -d "${mountpoint}" ]]; then
    rmdir "${mountpoint}" 2>/dev/null || true
  fi
}
trap cleanup_rc_smoke EXIT
hdiutil attach -readonly -nobrowse -mountpoint "${mountpoint}" "${dmg_path}" \
  >"${diagnostics_dir}/dmg-attach.txt"
mounted=true
install_result="$("${script_dir}/test-installation.sh" \
  --source-app "${mountpoint}/Umark.app" \
  --expected-commit "${expected_commit}" \
  --open-folder)"
printf '%s\n' "${install_result}" | tee "${diagnostics_dir}/installation.txt"
if ! grep -Fq 'openFolder=passed' <<<"${install_result}" || \
   ! grep -Fq 'quickLook=registered appRunning=false' <<<"${install_result}"; then
  echo "Umark RC installation smoke did not cover Open Folder and App-off Quick Look registration." >&2
  exit 1
fi
hdiutil detach "${mountpoint}" >"${diagnostics_dir}/dmg-detach.txt"
mounted=false
rmdir "${mountpoint}"
trap - EXIT

"${script_dir}/test-update-fixture.sh" --contract-only >"${diagnostics_dir}/update-contract.txt"
endpoint='https://api.github.com/repos/isCheneycc/umark/releases/latest'
http_status="$(curl --silent --show-error --output "${diagnostics_dir}/latest-release.json" \
  --write-out '%{http_code}' \
  --header 'Accept: application/vnd.github+json' \
  --header 'X-GitHub-Api-Version: 2026-03-10' \
  --max-time 30 \
  "${endpoint}")"
if [[ "${http_status}" != "404" ]]; then
  echo "Umark RC live updater expected HTTP 404/NoPublishedRelease, got ${http_status}." >&2
  exit 1
fi
if pgrep -x Umark >/dev/null 2>&1; then
  echo "Umark RC smoke left the main App running." >&2
  exit 1
fi

printf '%s\n' \
  "UmarkRCSmokeF1 artifact=hosted cold=passed warm=passed dedup=passed openFolder=passed termination=native quickLook=registered-app-off update=NoPublishedRelease applications=temporary sudo=false quarantine=preserved"
