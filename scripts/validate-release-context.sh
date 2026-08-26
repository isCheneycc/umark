#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
tag=""
verify_tag=false
require_clean=false

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag)
      if [[ $# -lt 2 ]]; then
        echo "--tag requires a value." >&2
        exit 2
      fi
      tag="$2"
      shift 2
      ;;
    --verify-tag)
      verify_tag=true
      shift
      ;;
    --require-clean)
      require_clean=true
      shift
      ;;
    *)
      echo "Usage: scripts/validate-release-context.sh --tag <vX.Y.Z> [--verify-tag] [--require-clean]" >&2
      exit 2
      ;;
  esac
done

version="$(awk '/^\[workspace.package\]/{seen=1; next} seen && /^version = /{gsub(/[" ]/, "", $3); print $3; exit}' "${repo_root}/Cargo.toml")"
if [[ -z "${version}" || ! "${version}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Umark Workspace version is missing or unsupported." >&2
  exit 1
fi
expected_tag="v${version}"
if [[ "${tag}" != "${expected_tag}" ]]; then
  echo "Release tag ${tag:-<empty>} does not match Workspace version ${version}." >&2
  exit 1
fi
if [[ "${require_clean}" == true && -n "$(git -C "${repo_root}" status --porcelain --untracked-files=all)" ]]; then
  echo "Release source worktree is not clean." >&2
  exit 1
fi
if [[ "${verify_tag}" == true ]]; then
  if ! git -C "${repo_root}" show-ref --verify --quiet "refs/tags/${tag}"; then
    echo "Release tag ${tag} does not exist; Umark will not create it automatically." >&2
    exit 1
  fi
  tag_commit="$(git -C "${repo_root}" rev-list -n 1 "refs/tags/${tag}")"
  source_commit="$(git -C "${repo_root}" rev-parse HEAD)"
  if [[ "${tag_commit}" != "${source_commit}" ]]; then
    echo "Release tag ${tag} points to ${tag_commit}, not source commit ${source_commit}." >&2
    exit 1
  fi
fi

printf 'UmarkReleaseContextF1 version=%s tag=%s tagVerified=%s cleanRequired=%s commit=%s\n' \
  "${version}" \
  "${tag}" \
  "${verify_tag}" \
  "${require_clean}" \
  "$(git -C "${repo_root}" rev-parse HEAD)"
