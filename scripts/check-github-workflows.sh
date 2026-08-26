#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
ci_path="${repo_root}/.github/workflows/ci.yml"
release_path="${repo_root}/.github/workflows/release.yml"

for tool in python3 ruby; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "Umark workflow checks require ${tool}." >&2
    exit 1
  fi
done
for workflow in "${ci_path}" "${release_path}"; do
  if [[ ! -f "${workflow}" ]]; then
    echo "Umark workflow check is missing ${workflow}." >&2
    exit 1
  fi
done

ruby -e 'require "yaml"; ARGV.each { |path| abort("empty YAML: #{path}") unless YAML.parse_file(path) }' \
  "${ci_path}" "${release_path}"

/usr/bin/python3 - "${ci_path}" "${release_path}" <<'PY'
import pathlib
import re
import sys

ci_path, release_path = map(pathlib.Path, sys.argv[1:])
ci = ci_path.read_text(encoding="utf-8")
release = release_path.read_text(encoding="utf-8")
combined = ci + "\n" + release

def require(condition: bool, message: str) -> None:
    if not condition:
        raise SystemExit(message)

require(re.search(r"(?m)^\s*runs-on: macos-15\s*$", ci) is not None,
        "CI must run on macos-15")
require(re.search(r"(?m)^\s*runs-on: macos-15\s*$", release) is not None,
        "release must run on macos-15")
require(re.search(r"(?ms)^permissions:\s*\n\s+contents: read\s*$", ci) is not None,
        "CI permissions must be contents: read")
require(re.search(r"(?ms)^permissions:\s*\n\s+contents: write\s*$", release) is not None,
        "release permissions must be contents: write")
require("pull_request_target" not in combined,
        "pull_request_target is forbidden")

expected = {
    "actions/checkout": ("de0fac2e4500dabe0009e67214ff5f5447ce83dd", "v6.0.2"),
    "actions/upload-artifact": ("043fb46d1a93c77aae656e7c1c64a875d1fc6a0a", "v7.0.1"),
}
uses = re.findall(r"(?m)^\s*-?\s*uses:\s*([^@\s]+)@([0-9a-f]+)\s+#\s+(\S+)\s*$", combined)
require(len(uses) == 4, f"expected four pinned official Action uses, found {len(uses)}")
for action, sha, tag in uses:
    require(action in expected, f"non-official or unapproved Action: {action}")
    expected_sha, expected_tag = expected[action]
    require(len(sha) == 40 and sha == expected_sha,
            f"{action} is not pinned to the approved full SHA")
    require(tag == expected_tag,
            f"{action} SHA comment must be {expected_tag}")

for forbidden in (
    "notarytool",
    "stapler",
    "pull_request_target",
    "com.apple.security.network.client",
    "APPLE_DEVELOPER",
    "DEVELOPER_ID",
    "MACOS_CERTIFICATE",
):
    require(forbidden not in combined, f"forbidden release surface: {forbidden}")

require(re.search(r"(?m)^\s+branches: \[main\]\s*$", ci) is not None,
        "CI main push trigger is missing")
require(re.search(r"(?m)^\s+pull_request:\s*$", ci) is not None,
        "CI pull_request trigger is missing")
require(re.search(r"(?m)^\s+workflow_dispatch:\s*$", ci) is not None,
        "CI workflow_dispatch trigger is missing")
require(re.search(r"(?m)^\s+tags:\s*\n\s+- [\"']v\*[\"']\s*$", release) is not None,
        "release v* tag trigger is missing")
require(re.search(r"(?ms)workflow_dispatch:\s*\n\s+inputs:\s*\n\s+publish:.*?default: false", release) is not None,
        "release publish=false input is missing")
require("--verify-tag" in release and "gh release create" in release,
        "release must use gh release create with --verify-tag")
require(re.search(r"(?m)^\s*git\s+(tag|push)\b", combined) is None,
        "workflows must not create or push tags")
require("unnotarized.dmg" in combined and "unnotarized.json" in combined,
        "unnotarized release artifacts are incomplete")
PY

printf '%s\n' \
  'UmarkWorkflowPolicyF1 runner=macos-15 actions=official-full-sha node=24 permissions=bounded publish=verified-existing-tag'
