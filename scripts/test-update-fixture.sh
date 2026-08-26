#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
cd "${repo_root}"

run_tests=true
if [[ "${1:-}" == "--contract-only" ]]; then
  run_tests=false
elif [[ -n "${1:-}" ]]; then
  echo "usage: $0 [--contract-only]" >&2
  exit 2
fi

version="$(awk '/^\[workspace.package\]/{seen=1; next} seen && /^version = /{gsub(/[\" ]/, "", $3); print $3; exit}' Cargo.toml)"
base="Umark-v${version}-arm64-unnotarized"

for forbidden in reqwest tokio async-std ureq openssl; do
  if grep -En "${forbidden}" apps/umark-app/Cargo.toml crates/umark-macos/Cargo.toml >/dev/null; then
    echo "Umark update checker introduced forbidden direct dependency ${forbidden}." >&2
    exit 1
  fi
done

for contract in \
  "${base}.dmg" \
  "${base}.dmg.sha256" \
  "${base}.json"; do
  if ! grep -RFn -- "${contract}" scripts .github/workflows >/dev/null; then
    echo "Umark update contract is missing exact asset name ${contract}." >&2
    exit 1
  fi
done

for header in \
  'application/vnd.github+json' \
  'X-GitHub-Api-Version' \
  '2026-03-10'; do
  if ! grep -RFn -- "${header}" apps/umark-app/src/update >/dev/null; then
    echo "Umark update request contract is missing ${header}." >&2
    exit 1
  fi
done

if grep -En 'com\.apple\.security\.network\.client|com\.apple\.security\.network\.server' \
  macos/Config/UmarkQuickLook.entitlements >/dev/null; then
  echo "Umark Quick Look Extension must remain network-disabled." >&2
  exit 1
fi

if [[ "${run_tests}" == true ]]; then
  export PATH="$HOME/.cargo/bin:$PATH"
  rustup run 1.97.1 cargo test -p umark-app update:: --locked
  rustup run 1.97.1 cargo test -p umark-ui update_dialog --locked
  rustup run 1.97.1 cargo test -p umark-macos update --locked
fi

printf 'UpdateFixtureF1 version=%s tests=%s endpoint=fixed assets=exact sha=three-way quicklook-network=disabled\n' \
  "${version}" "${run_tests}"
