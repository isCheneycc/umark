#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
source_app="${repo_root}/target/distribution/Umark.app"
expected_commit="HEAD"
test_open_folder=false
while [[ $# -gt 0 ]]; do
  case "$1" in
    --source-app)
      source_app="${2:-}"
      shift 2
      ;;
    --expected-commit)
      expected_commit="${2:-}"
      shift 2
      ;;
    --open-folder)
      test_open_folder=true
      shift
      ;;
    *)
      echo "usage: $0 [--source-app APP] [--expected-commit SHA] [--open-folder]" >&2
      exit 2
      ;;
  esac
done
app_bundle_id="io.github.ischeneycc.umark"
extension_bundle_id="io.github.ischeneycc.umark.quicklook"
lsregister="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
diagnostics_dir="${repo_root}/target/distribution/verification"

for tool in codesign ditto jq open osascript pgrep pluginkit plutil qlmanage xcrun; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark installation test requires ${tool}." >&2
    exit 1
  fi
done
if [[ ! -x "${lsregister}" || ! -d "${source_app}" || -z "${expected_commit}" ]]; then
  echo "Umark installation test requires lsregister and the signed staging App." >&2
  exit 1
fi
if [[ "${source_app}" == "${repo_root}/target/distribution/Umark.app" && \
      "${expected_commit}" == "HEAD" ]]; then
  "${script_dir}/verify-app.sh" "${source_app}" >&2
else
  "${script_dir}/inspect-app.sh" "${source_app}" "${expected_commit}" >&2
  codesign --verify --deep --strict --verbose=4 "${source_app}" >&2
fi
if pgrep -x Umark >/dev/null 2>&1; then
  echo "Umark installation test refuses to interrupt an already-running Umark process." >&2
  exit 1
fi
pluginkit -r "${source_app}/Contents/PlugIns/UmarkQuickLook.appex" >/dev/null 2>&1 || true
"${lsregister}" -u "${source_app}" >/dev/null 2>&1 || true
local_staging_app="${repo_root}/target/distribution/Umark.app"
if [[ "${source_app}" != "${local_staging_app}" && -d "${local_staging_app}" ]]; then
  pluginkit -r "${local_staging_app}/Contents/PlugIns/UmarkQuickLook.appex" >/dev/null 2>&1 || true
  "${lsregister}" -u "${local_staging_app}" >/dev/null 2>&1 || true
fi

# LaunchServices records applications below /private/tmp but does not return
# them from bundle-ID lookup on the tested macOS release. Keep the disposable
# install below the ignored target tree so cold `open -b` exercises the real
# Bundle identity without touching /Applications or user application state.
mkdir -p "${repo_root}/target"
install_root="$(mktemp -d "${repo_root}/target/umark-install-test.XXXXXX")"
install_app="${install_root}/Applications/Umark.app"
app_binary="${install_app}/Contents/MacOS/Umark"
test_support="${install_root}/Application Support/Umark"
stdout_log="${install_root}/umark-stdout.log"
stderr_log="${install_root}/umark-stderr.log"
open_wait_log="${install_root}/open-wait.log"
mkdir -p "${install_root}/Applications"

cleanup_install_test() {
  if [[ -n "${install_app:-}" && -d "${install_app}" ]]; then
    pluginkit -r "${install_app}/Contents/PlugIns/UmarkQuickLook.appex" >/dev/null 2>&1 || true
    pluginkit -r "${install_app}" >/dev/null 2>&1 || true
    "${lsregister}" -u "${install_app}" >/dev/null 2>&1 || true
  fi
  if pgrep -x Umark >/dev/null 2>&1; then
    osascript -e "tell application id \"${app_bundle_id}\" to quit" >/dev/null 2>&1 || true
  fi
  mkdir -p "${diagnostics_dir}"
  for diagnostic in "${stdout_log:-}" "${stderr_log:-}" "${open_wait_log:-}" \
    "${install_root:-}/lsregister.txt" "${install_root:-}/pluginkit.txt"; do
    if [[ -n "${diagnostic}" && -f "${diagnostic}" ]]; then
      cp "${diagnostic}" "${diagnostics_dir}/installation-$(basename "${diagnostic}")"
    fi
  done
  if [[ -n "${install_root:-}" && \
        "${install_root}" == "${repo_root}"/target/umark-install-test.* && \
        -d "${install_root}" ]]; then
    rm -r "${install_root}"
  fi
}
trap cleanup_install_test EXIT

ditto "${source_app}" "${install_app}"
codesign --verify --deep --strict --verbose=4 "${install_app}" >&2
"${lsregister}" -f "${install_app}"
pluginkit -a "${install_app}"
pluginkit -a "${install_app}/Contents/PlugIns/UmarkQuickLook.appex"
qlmanage -r >&2
"${lsregister}" -dump >"${install_root}/lsregister.txt"
pluginkit -m -A -D -v -i "${extension_bundle_id}" \
  >"${install_root}/pluginkit.txt"
canonical_install_app="$(cd "${install_app}/.." && pwd -P)/Umark.app"
if ! grep -Fq "${app_bundle_id}" "${install_root}/lsregister.txt" || \
   ! grep -Fq "${install_app}" "${install_root}/lsregister.txt" || \
   ! grep -Fq 'net.daringfireball.markdown' "${install_root}/lsregister.txt" || \
   grep -Fq 'public.text' < <(plutil -convert xml1 -o - "${install_app}/Contents/Info.plist"); then
  echo "LaunchServices did not register the exact production Markdown App contract." >&2
  exit 1
fi
if ! grep -Fq "${extension_bundle_id}" "${install_root}/pluginkit.txt" || \
   ! grep -Fq "${canonical_install_app}/Contents/PlugIns/UmarkQuickLook.appex" \
     "${install_root}/pluginkit.txt"; then
  cat "${install_root}/pluginkit.txt" >&2
  echo "Quick Look did not register from the temporary production App." >&2
  exit 1
fi

attempts=0
while (( attempts < 20 )); do
  registered_app="$(xcrun swift -e 'import AppKit; print(NSWorkspace.shared.urlForApplication(withBundleIdentifier: "io.github.ischeneycc.umark")?.path ?? "nil")')"
  if [[ "${registered_app}" == "${canonical_install_app}" ]]; then
    break
  fi
  sleep 0.5
  attempts=$((attempts + 1))
done
if [[ "${registered_app:-nil}" != "${canonical_install_app}" ]]; then
  echo "LaunchServices bundle-ID lookup returned ${registered_app:-nil}, expected ${canonical_install_app}." >&2
  exit 1
fi

cold_fixture="${install_root}/Cold 中文 ✨.md"
warm_fixture="${install_root}/Warm GFM.markdown"
cp "${repo_root}/resources/fixtures/gfm.md" "${cold_fixture}"
cp "${repo_root}/resources/fixtures/commonmark.md" "${warm_fixture}"

wait_for_pattern() {
  local log_file="$1"
  local pattern="$2"
  local attempts=0
  while (( attempts < 100 )); do
    if [[ -f "${log_file}" ]] && grep -Fq "${pattern}" "${log_file}"; then
      return 0
    fi
    sleep 0.2
    attempts=$((attempts + 1))
  done
  echo "Timed out waiting for ${pattern} in ${log_file}." >&2
  return 1
}

open -W -b "${app_bundle_id}" \
  --env "UMARK_APPLICATION_SUPPORT_DIRECTORY=${test_support}" \
  --stdout "${stdout_log}" \
  --stderr "${stderr_log}" \
  "${cold_fixture}" >"${open_wait_log}" 2>&1 &
open_wait_pid=$!
wait_for_pattern "${stderr_log}" 'Umark termination: application coordinator attached'
wait_for_pattern "${stderr_log}" 'Umark document open: attempted=1 accepted=1 rejected=0'
if [[ "$(pgrep -x Umark | wc -l | tr -d ' ')" != "1" ]]; then
  echo "Cold launch did not create exactly one Umark process." >&2
  exit 1
fi
if ! grep -Fq "${test_support}" "${stderr_log}"; then
  cat "${stderr_log}" >&2
  echo "Umark did not isolate Application Support beneath the temporary test home." >&2
  exit 1
fi

open -b "${app_bundle_id}" "${warm_fixture}"
attempts=0
while (( attempts < 100 )); do
  if [[ "$(grep -Fc 'Umark document open: attempted=1 accepted=1 rejected=0' "${stderr_log}")" -ge 2 ]]; then
    break
  fi
  sleep 0.2
  attempts=$((attempts + 1))
done
if (( attempts == 100 )); then
  echo "Warm Markdown open did not reach the running Umark instance." >&2
  exit 1
fi
open -b "${app_bundle_id}" "${cold_fixture}"
attempts=0
while (( attempts < 100 )); do
  if [[ "$(grep -Fc 'Umark document open: attempted=1 accepted=1 rejected=0' "${stderr_log}")" -ge 3 ]]; then
    break
  fi
  sleep 0.2
  attempts=$((attempts + 1))
done
if (( attempts == 100 )); then
  echo "Repeated Markdown open did not reach Umark." >&2
  exit 1
fi
tab_counts=($(sed -nE 's/.*accepted=1 rejected=0 tabs=([0-9]+).*/\1/p' "${stderr_log}"))
if [[ ${#tab_counts[@]} -lt 3 ]]; then
  echo "Umark did not emit three document-open completion diagnostics." >&2
  exit 1
fi
first_tabs="${tab_counts[0]}"
warm_tabs="${tab_counts[1]}"
repeat_tabs="${tab_counts[2]}"
if [[ "${warm_tabs}" -ne $((first_tabs + 1)) || "${repeat_tabs}" -ne "${warm_tabs}" ]]; then
  printf 'tab counts: cold=%s warm=%s repeat=%s\n' \
    "${first_tabs}" "${warm_tabs}" "${repeat_tabs}" >&2
  echo "Umark cold/warm open or same-file tab deduplication failed." >&2
  exit 1
fi
if [[ "$(pgrep -x Umark | wc -l | tr -d ' ')" != "1" ]]; then
  echo "Warm open created a second Umark process." >&2
  exit 1
fi

open_folder_state="not-requested"
if [[ "${test_open_folder}" == true ]]; then
  if [[ "$(osascript -e 'tell application "System Events" to UI elements enabled')" != "true" ]]; then
    echo "Umark Open Folder smoke requires macOS Accessibility UI scripting." >&2
    exit 1
  fi
  workspace_fixture="${install_root}/QA Workspace"
  mkdir -p "${workspace_fixture}"
  cp "${repo_root}/resources/fixtures/commonmark.md" "${workspace_fixture}/Workspace.md"
  osascript - "${workspace_fixture}" <<'APPLESCRIPT'
on run argv
  set workspacePath to item 1 of argv
  tell application "System Events"
    tell process "Umark"
      set frontmost to true
      click menu item "Open Folder…" of menu "File" of menu bar 1
    end tell
    delay 0.5
    keystroke "G" using {command down, shift down}
    delay 0.3
    tell process "Umark"
      set value of text field 1 of sheet 1 of window "Open" to workspacePath
    end tell
    key code 36
    delay 0.5
    tell process "Umark"
      set openButton to button "Open Workspace Folder" of splitter group 1 of window "Open"
      if enabled of openButton is false then error "Open Workspace Folder remained disabled"
      click openButton
    end tell
  end tell
end run
APPLESCRIPT
  open_folder_state="passed"
fi

osascript -e "tell application id \"${app_bundle_id}\" to quit"
set +e
wait "${open_wait_pid}"
open_status=$?
set -e
if [[ ${open_status} -ne 0 ]]; then
  echo "Umark normal LaunchServices wait returned ${open_status}." >&2
  exit 1
fi
attempts=0
while pgrep -x Umark >/dev/null 2>&1 && (( attempts < 100 )); do
  sleep 0.2
  attempts=$((attempts + 1))
done
if pgrep -x Umark >/dev/null 2>&1; then
  echo "Umark did not terminate through its native termination bridge." >&2
  exit 1
fi
if ! grep -Fq 'Umark termination: final application state committed' "${stderr_log}"; then
  cat "${stderr_log}" >&2
  echo "Umark did not record the guarded final application-state commit." >&2
  exit 1
fi
if [[ "${test_open_folder}" == true ]]; then
  state_path="${test_support}/state.json"
  if [[ ! -f "${state_path}" ]] || \
     [[ "$(jq -r '.workspace.root' "${state_path}")" != "${workspace_fixture}" ]]; then
    echo "Open Folder did not persist the exact disposable Workspace identity." >&2
    exit 1
  fi
fi
if [[ -n "$(pluginkit -m -A -D -v -i "${extension_bundle_id}")" ]]; then
  registration_state="registered"
else
  echo "Production Quick Look registration disappeared while the App was not running." >&2
  exit 1
fi

printf '%s\n' \
  "UmarkInstallF1 launchServices=registered coldOpen=passed warmOpen=passed dedup=passed openFolder=${open_folder_state} instances=1 safeTermination=passed quickLook=${registration_state} appRunning=false"
