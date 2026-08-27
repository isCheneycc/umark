#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
tag=""
verify_tag=false
verify_remote_tag=false
require_clean=false
reject_existing_release=false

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
    --verify-remote-tag)
      verify_remote_tag=true
      shift
      ;;
    --reject-existing-release)
      reject_existing_release=true
      shift
      ;;
    *)
      echo "Usage: scripts/validate-release-context.sh --tag <vX.Y.Z> [--verify-tag] [--verify-remote-tag] [--require-clean] [--reject-existing-release]" >&2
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

if [[ "${verify_remote_tag}" == true ]]; then
  if [[ "${verify_tag}" != true ]]; then
    echo "Remote Tag verification requires local Tag verification." >&2
    exit 1
  fi
  remote_refs="$(git -C "${repo_root}" ls-remote --exit-code origin \
    "refs/tags/${tag}" "refs/tags/${tag}^{}")" || {
    echo "Release tag ${tag} does not exist on origin." >&2
    exit 1
  }
  source_commit="$(git -C "${repo_root}" rev-parse HEAD)"
  if ! awk -v expected="${source_commit}" '$1 == expected { found = 1 } END { exit(found ? 0 : 1) }' \
    <<<"${remote_refs}"; then
    echo "Remote release tag ${tag} does not resolve to source commit ${source_commit}." >&2
    exit 1
  fi
fi

if [[ "${reject_existing_release}" == true ]]; then
  if ! command -v gh >/dev/null 2>&1; then
    echo "Release existence verification requires GitHub CLI." >&2
    exit 1
  fi
  set +e
  release_probe="$(gh release view "${tag}" --repo "${GITHUB_REPOSITORY:-isCheneycc/umark}" 2>&1)"
  release_status=$?
  set -e
  if [[ ${release_status} -eq 0 ]]; then
    echo "GitHub Release ${tag} already exists; refusing to overwrite or append assets." >&2
    exit 1
  fi
  if [[ "${release_probe}" != *"release not found"* ]]; then
    printf '%s\n' "${release_probe}" >&2
    echo "Could not prove that GitHub Release ${tag} is absent." >&2
    exit 1
  fi
fi

printf 'UmarkReleaseContextF1 version=%s tag=%s tagVerified=%s remoteTagVerified=%s cleanRequired=%s releaseAbsentRequired=%s commit=%s\n' \
  "${version}" \
  "${tag}" \
  "${verify_tag}" \
  "${verify_remote_tag}" \
  "${require_clean}" \
  "${reject_existing_release}" \
  "$(git -C "${repo_root}" rev-parse HEAD)"
