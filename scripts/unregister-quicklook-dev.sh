#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
output_app="${repo_root}/target/quicklook-dev/UmarkQuickLookDevHost.app"
bundle_id="io.umark.quicklook.devhost.preview"

if [[ ! -d "${output_app}" ]]; then
  echo "Quick Look Development Host is not built: ${output_app}" >&2
  exit 1
fi

pluginkit -r "${output_app}"
registration="$(pluginkit -m -A -D -i "${bundle_id}")"
if [[ -n "${registration}" ]]; then
  echo "Quick Look Extension remains registered after removing the Development Host." >&2
  exit 1
fi
qlmanage -r >&2

printf '%s\n' "Umark Quick Look development registration removed."
