#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
expected_binary="/tmp/umark-ffi-spike"
probe_binary="$("${script_dir}/build-ffi-spike.sh")"

if [[ "${probe_binary}" != "${expected_binary}" || ! -x "${probe_binary}" ]]; then
  echo "FFI build returned an unexpected or non-executable Probe path: ${probe_binary}" >&2
  exit 1
fi

probe_output="$("${probe_binary}")"
if [[ "${probe_output}" != "F1" ]]; then
  echo "Swift FFI Probe expected exactly F1, received: ${probe_output}" >&2
  exit 1
fi

printf 'F1\n'
