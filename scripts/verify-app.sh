#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
app_bundle="${1:-${repo_root}/target/distribution/Umark.app}"
expected_app="${repo_root}/target/distribution/Umark.app"
extension="${app_bundle}/Contents/PlugIns/UmarkQuickLook.appex"
diagnostics_dir="${repo_root}/target/distribution/verification"
dsym_bundle="${repo_root}/target/distribution/Umark.app.dSYM"

for tool in codesign plutil spctl ditto xattr; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark signed-App verification requires ${tool}." >&2
    exit 1
  fi
done
if [[ "${app_bundle}" != "${expected_app}" || ! -d "${extension}" ]]; then
  echo "Umark signed-App verification refused unexpected Bundle ${app_bundle}." >&2
  exit 1
fi
mkdir -p "${diagnostics_dir}"
"${script_dir}/inspect-app.sh" "${app_bundle}" >&2
"${script_dir}/verify-dsym.sh" \
  "${app_bundle}/Contents/MacOS/Umark" "${dsym_bundle}" >&2

codesign --verify --deep --strict --verbose=4 "${app_bundle}" \
  >"${diagnostics_dir}/codesign-verify.out" \
  2>"${diagnostics_dir}/codesign-verify.err"
codesign -dv --verbose=4 "${app_bundle}" \
  >"${diagnostics_dir}/app-signature.out" \
  2>"${diagnostics_dir}/app-signature.txt"
codesign -dv --verbose=4 "${extension}" \
  >"${diagnostics_dir}/extension-signature.out" \
  2>"${diagnostics_dir}/extension-signature.txt"
for signature_report in "${diagnostics_dir}/app-signature.txt" \
  "${diagnostics_dir}/extension-signature.txt"; do
  if ! grep -Fq 'Signature=adhoc' "${signature_report}" || \
     grep -Eq '^Authority=|flags=.*runtime' "${signature_report}"; then
    cat "${signature_report}" >&2
    echo "Umark product is not a plain ad-hoc signature." >&2
    exit 1
  fi
done

codesign -d --entitlements :- "${app_bundle}" \
  >"${diagnostics_dir}/app-entitlements.plist" \
  2>"${diagnostics_dir}/app-entitlements.err"
codesign -d --entitlements :- "${extension}" \
  >"${diagnostics_dir}/extension-entitlements.plist" \
  2>"${diagnostics_dir}/extension-entitlements.err"
plutil -lint "${diagnostics_dir}/extension-entitlements.plist" >&2
if [[ -s "${diagnostics_dir}/app-entitlements.plist" ]]; then
  plutil -lint "${diagnostics_dir}/app-entitlements.plist" >&2
  app_entitlements_json="$(plutil -convert json -o - "${diagnostics_dir}/app-entitlements.plist" | tr -d '[:space:]')"
  if [[ "${app_entitlements_json}" != "{}" ]]; then
    plutil -p "${diagnostics_dir}/app-entitlements.plist" >&2
    echo "Umark main App contains unexpected entitlements." >&2
    exit 1
  fi
fi
if [[ "$(plutil -extract 'com\.apple\.security\.app-sandbox' raw -o - "${diagnostics_dir}/extension-entitlements.plist")" != "true" || \
      "$(plutil -extract 'com\.apple\.security\.files\.user-selected\.read-only' raw -o - "${diagnostics_dir}/extension-entitlements.plist")" != "true" ]]; then
  echo "Umark Quick Look Extension is missing its minimal sandbox entitlements." >&2
  exit 1
fi
if [[ "$(grep -Ec '^    [^ ]+ = ' < <(/usr/libexec/PlistBuddy -c Print "${diagnostics_dir}/extension-entitlements.plist"))" != "2" ]]; then
  plutil -p "${diagnostics_dir}/extension-entitlements.plist" >&2
  echo "Umark Quick Look Extension contains an unexpected entitlement key." >&2
  exit 1
fi
for forbidden_entitlement in com.apple.security.network.client com.apple.security.network.server \
  com.apple.security.application-groups com.apple.security.files.downloads.read-only \
  com.apple.security.files.user-selected.read-write com.apple.security.get-task-allow; do
  escaped_entitlement="${forbidden_entitlement//./\.}"
  if plutil -extract "${escaped_entitlement}" raw -o - \
    "${diagnostics_dir}/extension-entitlements.plist" >/dev/null 2>&1; then
    echo "Umark Quick Look Extension contains forbidden ${forbidden_entitlement}." >&2
    exit 1
  fi
done

set +e
spctl --assess --type execute --verbose=4 "${app_bundle}" \
  >"${diagnostics_dir}/spctl.out" 2>"${diagnostics_dir}/spctl.txt"
spctl_status=$?
set -e
if [[ ${spctl_status} -eq 0 ]]; then
  cat "${diagnostics_dir}/spctl.out" "${diagnostics_dir}/spctl.txt" >&2
  echo "Gatekeeper unexpectedly accepted the ad-hoc unnotarized Umark App." >&2
  exit 1
fi
printf '%s\n' \
  "Expected Gatekeeper rejection for ad-hoc unnotarized build" \
  >"${diagnostics_dir}/spctl-classification.txt"

quarantine_root="$(mktemp -d /tmp/umark-quarantine-test.XXXXXX)"
cleanup_quarantine() {
  if [[ -n "${quarantine_root:-}" && "${quarantine_root}" == /tmp/umark-quarantine-test.* && -d "${quarantine_root}" ]]; then
    rm -r "${quarantine_root}"
  fi
}
trap cleanup_quarantine EXIT
quarantine_app="${quarantine_root}/Umark.app"
ditto "${app_bundle}" "${quarantine_app}"
xattr -w com.apple.quarantine '0081;00000000;Umark Step 15B;' "${quarantine_app}"
quarantine_value="$(xattr -p com.apple.quarantine "${quarantine_app}")"
if [[ "${quarantine_value}" != '0081;00000000;Umark Step 15B;' ]]; then
  echo "Umark quarantine simulation did not retain the exact test attribute." >&2
  exit 1
fi
set +e
spctl --assess --type execute --verbose=4 "${quarantine_app}" \
  >"${diagnostics_dir}/quarantine-spctl.out" \
  2>"${diagnostics_dir}/quarantine-spctl.txt"
quarantine_status=$?
set -e
if [[ ${quarantine_status} -eq 0 ]]; then
  cat "${diagnostics_dir}/quarantine-spctl.out" \
    "${diagnostics_dir}/quarantine-spctl.txt" >&2
  echo "Gatekeeper unexpectedly accepted the quarantined ad-hoc App copy." >&2
  exit 1
fi

printf '%s\n' \
  "UmarkSignedAppF1 signature=adhoc notarized=false appEntitlements=none extensionEntitlements=sandbox+user-selected-read-only gatekeeper=expected-rejection quarantine=preserved"
