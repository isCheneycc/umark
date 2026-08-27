#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
source_document="${repo_root}/docs/STEP_16_MANUAL_QA.md"
fixture_root="$(mktemp -d /tmp/umark-manual-qa.XXXXXX)"

cleanup_manual_qa_fixtures() {
  if [[ -n "${fixture_root:-}" && "${fixture_root}" == /tmp/umark-manual-qa.* && -d "${fixture_root}" ]]; then
    rm -r "${fixture_root}"
  fi
}
trap cleanup_manual_qa_fixtures EXIT

expect_rejected() {
  local fixture="$1"
  shift
  if "${script_dir}/check-manual-qa.sh" --document "${fixture}" "$@" >/dev/null 2>&1; then
    echo "Umark manual QA fixture was unexpectedly accepted: ${fixture}" >&2
    exit 1
  fi
}

good_result="$("${script_dir}/check-manual-qa.sh" --expect-startup-passed)"
if [[ "${good_result}" != \
      'UmarkManualQAF1 total=150 pending=149 passed=1 failed=0 notApplicable=0' ]]; then
  echo "Umark manual QA success result changed: ${good_result}" >&2
  exit 1
fi

duplicate_fixture="${fixture_root}/duplicate.md"
cp "${source_document}" "${duplicate_fixture}"
perl -0pi -e 's/^\| 1 \|/| 2 |/m' "${duplicate_fixture}"
expect_rejected "${duplicate_fixture}"

invalid_status_fixture="${fixture_root}/invalid-status.md"
cp "${source_document}" "${invalid_status_fixture}"
perl -0pi -e 's/\| Pending \| \|/| Waiting | |/' "${invalid_status_fixture}"
expect_rejected "${invalid_status_fixture}"

non_pending_fixture="${fixture_root}/non-pending.md"
cp "${source_document}" "${non_pending_fixture}"
perl -0pi -e 's/\| Pending \| \|/| Passed | |/' "${non_pending_fixture}"
"${script_dir}/check-manual-qa.sh" --document "${non_pending_fixture}" >/dev/null
expect_rejected "${non_pending_fixture}" --expect-startup-passed

printf '%s\n' \
  'UmarkManualQATestsF1 exactItems=150 startupPassed=8 otherPending=149 duplicate=rejected invalidStatus=rejected laterProgress=allowed'
