#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
event_name=""
ref_type=""
ref_name=""
publish=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --event-name)
      event_name="${2:-}"
      shift 2
      ;;
    --ref-type)
      ref_type="${2:-}"
      shift 2
      ;;
    --ref-name)
      ref_name="${2:-}"
      shift 2
      ;;
    --publish)
      publish="${2:-}"
      shift 2
      ;;
    *)
      echo "Usage: scripts/validate-release-publication.sh --event-name <name> --ref-type <type> --ref-name <name> --publish <true|false>" >&2
      exit 2
      ;;
  esac
done

version="$(awk '/^\[workspace.package\]/{seen=1; next} seen && /^version = /{gsub(/[" ]/, "", $3); print $3; exit}' "${repo_root}/Cargo.toml")"
expected_tag="v${version}"

if [[ "${event_name}" != workflow_dispatch || "${publish}" != true ]]; then
  echo "Public Release requires an explicit workflow_dispatch with publish=true." >&2
  exit 1
fi
if [[ "${ref_type}" != tag || "${ref_name}" != "${expected_tag}" ]]; then
  echo "Public Release requires exact Tag ${expected_tag}; received ${ref_type:-<empty>}/${ref_name:-<empty>}." >&2
  exit 1
fi

"${script_dir}/validate-release-context.sh" \
  --tag "${expected_tag}" \
  --verify-tag \
  --verify-remote-tag \
  --require-clean \
  --reject-existing-release

printf 'UmarkReleasePublicationContextF1 event=workflow_dispatch publish=true tag=%s commit=%s remoteTag=verified release=absent\n' \
  "${expected_tag}" \
  "$(git -C "${repo_root}" rev-parse HEAD)"
