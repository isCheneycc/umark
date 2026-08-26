#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bundle_id="io.umark.quicklook.devhost.preview"
output_app="$(${script_dir}/build-quicklook.sh)"

pluginkit -a "${output_app}"
registration="$(pluginkit -m -A -D -i "${bundle_id}")"
if [[ -z "${registration}" || "${registration}" != *"${bundle_id}"* ]]; then
  echo "Quick Look Extension did not register from the Development Host." >&2
  exit 1
fi
qlmanage -r >&2

printf '%s\n' "${registration}"
