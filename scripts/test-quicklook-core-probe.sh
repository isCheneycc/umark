#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
expected_binary="/tmp/umark-quicklook-core-probe"
expected_output="QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4 bridgeCalls=101"

if ! command -v rg >/dev/null 2>&1; then
  echo "Quick Look Core policy scan requires ripgrep (rg)." >&2
  exit 1
fi

probe_binary="$(${script_dir}/build-quicklook-core-probe.sh)"
if [[ "${probe_binary}" != "${expected_binary}" || ! -x "${probe_binary}" ]]; then
  echo "Quick Look Core build returned an unexpected Probe path." >&2
  exit 1
fi

probe_output="$("${probe_binary}" "${repo_root}")"
if [[ "${probe_output}" != "${expected_output}" ]]; then
  echo "Quick Look Core Probe returned an unexpected bounded summary." >&2
  exit 1
fi

if rg -n 'WKWebView|WebView|URLSession|dataTask' \
  "${repo_root}/macos/UmarkQuickLookCore" \
  "${repo_root}/macos/QuickLookCoreProbe" >/dev/null; then
  echo "Quick Look Swift Core contains a forbidden WebView or network surface." >&2
  exit 1
fi
if rg -n 'https?://' "${repo_root}/macos/UmarkQuickLookCore" >/dev/null; then
  echo "Quick Look Swift Core contains a remote URL." >&2
  exit 1
fi

printf '%s\n' "${probe_output}"
