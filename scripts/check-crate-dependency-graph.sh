#!/usr/bin/env bash
set -euo pipefail

toolchain="1.97.1"
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
rustup_binary="${HOME}/.cargo/bin/rustup"

if [[ ! -x "${rustup_binary}" ]]; then
  echo "The crate dependency graph check requires rustup at ${rustup_binary}." >&2
  exit 1
fi

assert_internal_dependencies() {
  local package="$1"
  shift

  local actual
  actual="$(
    "${rustup_binary}" run "${toolchain}" cargo tree \
      -p "${package}" \
      --depth 1 \
      --edges normal \
      --all-features \
      --target all \
      --prefix none \
      --charset ascii \
      --manifest-path "${repo_root}/Cargo.toml" \
      --locked |
      awk -v root="${package}" '$1 ~ /^umark-/ && $1 != root { print $1 }' |
      sort -u
  )"

  local expected
  expected="$(printf '%s\n' "$@" | awk 'NF' | sort -u)"

  if [[ "${actual}" != "${expected}" ]]; then
    printf 'Internal dependency mismatch for %s.\nExpected:\n%s\nActual:\n%s\n' \
      "${package}" "${expected:-<none>}" "${actual:-<none>}" >&2
    exit 1
  fi
}

assert_workspace_members() {
  local actual
  actual="$(
    "${rustup_binary}" run "${toolchain}" cargo tree \
      --workspace \
      --depth 0 \
      --edges normal \
      --prefix none \
      --charset ascii \
      --manifest-path "${repo_root}/Cargo.toml" \
      --locked |
      awk 'NF { print $1 }' |
      sort -u
  )"

  local expected
  expected="$(printf '%s\n' "$@" | sort -u)"

  if [[ "${actual}" != "${expected}" ]]; then
    printf 'Workspace package mismatch.\nExpected:\n%s\nActual:\n%s\n' \
      "${expected}" "${actual}" >&2
    exit 1
  fi
}

"${rustup_binary}" run "${toolchain}" cargo metadata \
  --format-version 1 \
  --manifest-path "${repo_root}/Cargo.toml" \
  --locked \
  >/dev/null

assert_workspace_members \
  umark-app \
  umark-assets \
  umark-document \
  umark-ffi \
  umark-macos \
  umark-markdown \
  umark-preview \
  umark-render-html \
  umark-render-model \
  umark-rich-editor \
  umark-source-editor \
  umark-test-support \
  umark-theme \
  umark-ui \
  umark-workspace

assert_internal_dependencies umark-app \
  umark-macos \
  umark-ui
assert_internal_dependencies umark-assets
assert_internal_dependencies umark-document
assert_internal_dependencies umark-ffi \
  umark-markdown \
  umark-render-html
assert_internal_dependencies umark-macos
assert_internal_dependencies umark-markdown \
  umark-document \
  umark-render-model
assert_internal_dependencies umark-preview \
  umark-render-model \
  umark-theme
assert_internal_dependencies umark-render-html \
  umark-render-model \
  umark-theme
assert_internal_dependencies umark-render-model
assert_internal_dependencies umark-rich-editor \
  umark-document \
  umark-markdown \
  umark-render-model \
  umark-theme
assert_internal_dependencies umark-source-editor \
  umark-document \
  umark-theme
assert_internal_dependencies umark-test-support
assert_internal_dependencies umark-theme
assert_internal_dependencies umark-ui \
  umark-assets \
  umark-document \
  umark-macos \
  umark-preview \
  umark-rich-editor \
  umark-source-editor \
  umark-theme \
  umark-workspace
assert_internal_dependencies umark-workspace \
  umark-assets \
  umark-document \
  umark-markdown \
  umark-render-model

echo "Umark internal dependency graph: passed"
