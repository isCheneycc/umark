#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
cd "${repo_root}"

export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
version="$(awk '/^\[workspace.package\]/{seen=1; next} seen && /^version = /{gsub(/[" ]/, "", $3); print $3; exit}' Cargo.toml)"
artifact_name="Umark-v${version}-arm64-unnotarized.dmg"
distribution_dir="${repo_root}/target/distribution"
tag_fingerprint_before="$(git for-each-ref --format='%(objectname) %(refname)' refs/tags | shasum -a 256 | awk '{print $1}')"

if [[ "$(uname -m)" != arm64 ]]; then
  echo "Umark release dry run requires an arm64 host." >&2
  exit 1
fi
if [[ "$(rustup run 1.97.1 rustc --version | awk '{print $2}')" != "1.97.1" ]]; then
  echo "Umark release dry run requires Rust 1.97.1." >&2
  exit 1
fi

"${script_dir}/check-github-workflows.sh"
"${script_dir}/validate-release-context.sh" --tag "v${version}"
"${script_dir}/check-gpui-revision.sh"
"${script_dir}/check-crate-dependency-graph.sh"
mkdir -p "${repo_root}/target"
rustup run 1.97.1 cargo metadata --locked --format-version 1 \
  >"${repo_root}/target/release-dry-run-cargo-metadata.json"
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all -- --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test --workspace --locked
rustup run 1.97.1 cargo test --workspace --release --locked

"${script_dir}/test-update-fixture.sh" --contract-only
"${script_dir}/test-ffi-spike.sh"
"${script_dir}/test-quicklook-payload.sh"
"${script_dir}/test-quicklook-core-probe.sh"
"${script_dir}/test-quicklook.sh"

make app
make inspect-app
make sign-app
make verify-app
"${script_dir}/test-installation.sh"
"${script_dir}/build-dmg.sh" --force
make verify-dmg
"${script_dir}/test-startup-test-identity.sh"
"${script_dir}/quarantine-release-smoke.sh"

checksum_path="${distribution_dir}/${artifact_name}.sha256"
manifest_path="${distribution_dir}/Umark-v${version}-arm64-unnotarized.json"
notes_path="${repo_root}/docs/RELEASE_NOTES_0.1.0.md"
for artifact in "${distribution_dir}/${artifact_name}" "${checksum_path}" "${manifest_path}" "${notes_path}"; do
  if [[ ! -f "${artifact}" ]]; then
    echo "Umark release dry run is missing ${artifact}." >&2
    exit 1
  fi
done
if ! grep -F 'ad-hoc-signed, unnotarized Apple Silicon application' "${notes_path}" >/dev/null || \
   ! grep -F 'macOS may block the first launch.' "${notes_path}" >/dev/null; then
  echo "Umark release notes do not contain the required unnotarized warning." >&2
  exit 1
fi
if [[ "$(plutil -extract commit raw -o - "${manifest_path}")" != "$(git rev-parse HEAD)" ]]; then
  echo "Umark dry-run manifest does not identify the source commit." >&2
  exit 1
fi
(cd "${distribution_dir}" && shasum -a 256 -c "$(basename "${checksum_path}")")

tag_fingerprint_after="$(git for-each-ref --format='%(objectname) %(refname)' refs/tags | shasum -a 256 | awk '{print $1}')"
if [[ "${tag_fingerprint_before}" != "${tag_fingerprint_after}" ]]; then
  echo "Umark release dry run changed Git tags." >&2
  exit 1
fi

sha256="$(awk '{print $1}' "${checksum_path}")"
printf 'ReleaseDryRunF1 version=%s tag=simulated api=not-called published=false artifact=%s sha256=%s\n' \
  "${version}" "${artifact_name}" "${sha256}"
