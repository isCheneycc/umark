#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fixture_root="$(mktemp -d /tmp/umark-release-policy.XXXXXX)"
fixture_repo="${fixture_root}/repo"
fixture_remote="${fixture_root}/origin.git"
stub_bin="${fixture_root}/bin"

cleanup_fixture() {
  if [[ -n "${fixture_root:-}" && "${fixture_root}" == /tmp/umark-release-policy.* && -d "${fixture_root}" ]]; then
    rm -r "${fixture_root}"
  fi
}
trap cleanup_fixture EXIT

mkdir -p "${fixture_repo}/scripts" "${stub_bin}"
cp "${script_dir}/validate-release-context.sh" \
  "${script_dir}/validate-release-publication.sh" \
  "${fixture_repo}/scripts/"
chmod 755 "${fixture_repo}/scripts/validate-release-context.sh" \
  "${fixture_repo}/scripts/validate-release-publication.sh"

printf '%s\n' \
  '[workspace]' \
  'members = []' \
  '' \
  '[workspace.package]' \
  'version = "0.1.0"' \
  >"${fixture_repo}/Cargo.toml"

cat >"${stub_bin}/gh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
case "${GH_RELEASE_MODE:-absent}" in
  absent)
    echo 'release not found' >&2
    exit 1
    ;;
  exists)
    echo '{"tagName":"v0.1.0"}'
    exit 0
    ;;
  error)
    echo 'simulated GitHub API transport failure' >&2
    exit 1
    ;;
  *)
    echo 'unknown GH_RELEASE_MODE' >&2
    exit 2
    ;;
esac
STUB
chmod 755 "${stub_bin}/gh"

git -C "${fixture_repo}" init -q
git -C "${fixture_repo}" config user.name 'Umark Policy Test'
git -C "${fixture_repo}" config user.email 'umark-policy@example.invalid'
git -C "${fixture_repo}" add Cargo.toml scripts
git -C "${fixture_repo}" commit -qm 'policy fixture'
git -C "${fixture_repo}" branch -M main
git -C "${fixture_repo}" tag v0.1.0
git init -q --bare "${fixture_remote}"
git -C "${fixture_repo}" remote add origin "${fixture_remote}"
git -C "${fixture_repo}" push -q origin main refs/tags/v0.1.0

publication=("${fixture_repo}/scripts/validate-release-publication.sh")
base_env=(env "PATH=${stub_bin}:${PATH}" GITHUB_REPOSITORY=isCheneycc/umark)

expect_failure() {
  local label="$1"
  shift
  if "$@" >"${fixture_root}/${label}.out" 2>"${fixture_root}/${label}.err"; then
    echo "Release policy test ${label} unexpectedly succeeded." >&2
    exit 1
  fi
}

"${base_env[@]}" GH_RELEASE_MODE=absent "${publication[@]}" \
  --event-name workflow_dispatch --ref-type tag --ref-name v0.1.0 --publish true \
  >"${fixture_root}/exact-tag.out"
grep -Fq 'UmarkReleasePublicationContextF1' "${fixture_root}/exact-tag.out"

expect_failure tag-push "${base_env[@]}" GH_RELEASE_MODE=absent "${publication[@]}" \
  --event-name push --ref-type tag --ref-name v0.1.0 --publish true
expect_failure publish-false "${base_env[@]}" GH_RELEASE_MODE=absent "${publication[@]}" \
  --event-name workflow_dispatch --ref-type tag --ref-name v0.1.0 --publish false
expect_failure branch-publish "${base_env[@]}" GH_RELEASE_MODE=absent "${publication[@]}" \
  --event-name workflow_dispatch --ref-type branch --ref-name main --publish true
expect_failure foreign-tag "${base_env[@]}" GH_RELEASE_MODE=absent "${publication[@]}" \
  --event-name workflow_dispatch --ref-type tag --ref-name candidate --publish true
expect_failure existing-release "${base_env[@]}" GH_RELEASE_MODE=exists "${publication[@]}" \
  --event-name workflow_dispatch --ref-type tag --ref-name v0.1.0 --publish true
expect_failure release-probe-error "${base_env[@]}" GH_RELEASE_MODE=error "${publication[@]}" \
  --event-name workflow_dispatch --ref-type tag --ref-name v0.1.0 --publish true

git -C "${fixture_repo}" push -q origin :refs/tags/v0.1.0
expect_failure missing-remote-tag "${base_env[@]}" GH_RELEASE_MODE=absent "${publication[@]}" \
  --event-name workflow_dispatch --ref-type tag --ref-name v0.1.0 --publish true

git -C "${fixture_repo}" tag -d v0.1.0 >/dev/null
expect_failure missing-local-tag "${base_env[@]}" GH_RELEASE_MODE=absent "${publication[@]}" \
  --event-name workflow_dispatch --ref-type tag --ref-name v0.1.0 --publish true

printf '%s\n' \
  '[workspace]' \
  'members = []' \
  '' \
  '[workspace.package]' \
  'version = "0.2.0"' \
  >"${fixture_repo}/Cargo.toml"
expect_failure version-tag-mismatch "${base_env[@]}" GH_RELEASE_MODE=absent "${publication[@]}" \
  --event-name workflow_dispatch --ref-type tag --ref-name v0.1.0 --publish true

printf '%s\n' \
  'UmarkReleaseWorkflowPolicyTestsF1 tagPush=build-only dispatchFalse=build-only branchPublish=rejected foreignTag=rejected missingTag=rejected versionMismatch=rejected existingRelease=rejected exactTag=allowed'
