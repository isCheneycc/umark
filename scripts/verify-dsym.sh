#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
app_binary="${1:-${repo_root}/target/distribution/Umark.app/Contents/MacOS/Umark}"
dsym_bundle="${2:-${repo_root}/target/distribution/Umark.app.dSYM}"
dwarf_dir="${dsym_bundle}/Contents/Resources/DWARF"

for tool in dwarfdump file xcrun; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark dSYM verification requires ${tool}." >&2
    exit 1
  fi
done
for required in "${app_binary}" "${dwarf_dir}"; do
  if [[ ! -e "${required}" ]]; then
    echo "Umark dSYM verification is missing ${required}." >&2
    exit 1
  fi
done
if [[ "$(find "${dwarf_dir}" -maxdepth 1 -type f | wc -l | tr -d ' ')" != "1" ]]; then
  find "${dwarf_dir}" -maxdepth 1 -type f -print >&2
  echo "Umark dSYM must contain exactly one DWARF executable." >&2
  exit 1
fi
dsym_binary="$(find "${dwarf_dir}" -maxdepth 1 -type f -print)"
if [[ "$(xcrun lipo -archs "${app_binary}")" != "arm64" || \
      "$(xcrun lipo -archs "${dsym_binary}")" != "arm64" ]]; then
  file "${app_binary}" "${dsym_binary}" >&2
  echo "Umark executable and dSYM must both be arm64-only." >&2
  exit 1
fi

app_uuid="$(dwarfdump --uuid "${app_binary}" | awk '$3 == "(arm64)" { print toupper($2) }')"
dsym_uuid="$(dwarfdump --uuid "${dsym_bundle}" | awk '$3 == "(arm64)" { print toupper($2) }')"
if [[ ! "${app_uuid}" =~ ^[0-9A-F-]{36}$ || "${app_uuid}" != "${dsym_uuid}" ]]; then
  dwarfdump --uuid "${app_binary}" "${dsym_bundle}" >&2
  echo "Umark dSYM UUID does not match the App executable." >&2
  exit 1
fi

statistics="$(dwarfdump --statistics "${dsym_bundle}")"
/usr/bin/python3 - "${statistics}" <<'PY'
import json
import sys

statistics = json.loads(sys.argv[1])
debug_line_bytes = statistics.get("#bytes in __debug_line", 0)
functions_with_location = statistics.get("#functions with location", 0)
if not isinstance(debug_line_bytes, int) or debug_line_bytes <= 0:
    raise SystemExit("Umark dSYM has no DWARF line table")
if not isinstance(functions_with_location, int) or functions_with_location <= 0:
    raise SystemExit("Umark dSYM has no functions with source locations")
PY
if grep -aFq "${repo_root}" "${dsym_binary}"; then
  echo "Umark dSYM exposes the repository absolute path." >&2
  exit 1
fi

printf '%s\n' \
  "UmarkDSYMF1 uuid=${app_uuid} arch=arm64 lineTables=present private=true"
