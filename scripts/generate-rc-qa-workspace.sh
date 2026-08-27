#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"
output="${1:-${repo_root}/target/release-candidate/qa-workspace}"
expected_output="${repo_root}/target/release-candidate/qa-workspace"

if [[ "${output}" != "${expected_output}" ]]; then
  echo "Umark RC QA generator refuses output outside ${expected_output}." >&2
  exit 1
fi
if [[ -e "${output}" ]]; then
  echo "Umark RC QA workspace already exists; preserve or move it before regenerating." >&2
  exit 1
fi
mkdir -p "$(dirname "${output}")"
stage="${output}.stage.$$"
cleanup_stage() {
  if [[ -n "${stage:-}" && "${stage}" == "${expected_output}.stage."* && -d "${stage}" ]]; then
    rm -r "${stage}"
  fi
}
trap cleanup_stage EXIT
mkdir -p "${stage}/assets" "${stage}/nested"

cat >"${stage}/01-basic.md" <<'EOF'
# Umark RC1 Basic

Plain LF paragraph.

Second paragraph with [a relative document](./nested/linked.md).
EOF
cat >"${stage}/02-cjk-emoji.md" <<'EOF'
# 中文、Emoji 与 Grapheme

你好，Umark。文件名与正文：编辑器 📝，家庭 ZWJ 👨‍👩‍👧‍👦，组合字符 é。
EOF
cat >"${stage}/03-gfm.md" <<'EOF'
# GFM

- [x] completed
- [ ] pending

~~strike~~ and https://example.invalid/inert

| Name | State |
|---|---:|
| RC1 | Pending |
EOF
cat >"${stage}/04-heading-outline.md" <<'EOF'
# One
## Two
#### Four after Two
## Two Again
### Three
# Last
EOF
cat >"${stage}/05-inline-formatting.md" <<'EOF'
# Inline

**bold**, *italic*, ~~strike~~, `inline code`, and [relative](./nested/linked.md).
EOF
cat >"${stage}/06-lists-tasks.md" <<'EOF'
# Lists

1. First
   1. Nested ordered
      - [ ] Deep task
        - Fourth level
2. Second
EOF
cat >"${stage}/07-quote-code.md" <<'EOF'
# Quote and Code

> quoted
> continuation

```rust
fn main() {
    println!("Umark");
}
```

```text
Unclosed fence intentionally continues to EOF.
EOF
cat >"${stage}/08-table-raw.md" <<'EOF'
---
title: Hidden Front Matter
emoji: "✨"
---

# Table, Raw HTML, Mermaid

| A | B |
|---|---|
| `<b>literal</b>` | safe |

<script>window.__umark_must_not_run = true</script>

```mermaid
graph TD
  A --> B
```
EOF
cat >"${stage}/09-relative-links.md" <<'EOF'
# Relative Links

[Nested document](./nested/linked.md)

[Heading fragment](./04-heading-outline.md#two)
EOF
cat >"${stage}/10-images.md" <<'EOF'
# Local and Remote Images

![PNG 中文](./assets/ordinary.png)
![JPEG space](./assets/ordinary.jpg)
![WebP ✨](./assets/ordinary.webp)
![Missing image](./assets/missing.png)
![Remote must not download](https://example.invalid/remote.png)
EOF
cat >"${stage}/11-conflict.md" <<'EOF'
# Conflict QA

Use only a disposable copy. Edit this paragraph in Umark, then change the same
file externally to exercise the explicit conflict choices.
EOF
cat >"${stage}/12-recovery.md" <<'EOF'
# Recovery QA

Use only a disposable copy. Make an unsaved edit before the documented forced
termination and Recovery roundtrip.
EOF
printf '# CRLF and long Source fallback\r\n\r\n' >"${stage}/13-long-line.md"
perl -e 'print "x" x (2 * 1024 * 1024 + 4096), "\r\n"' >>"${stage}/13-long-line.md"
perl -e '$size = 10 * 1024 * 1024; $head = "# Exact 10 MiB\n\n"; print $head; print "a" x ($size - length($head))' \
  >"${stage}/14-10mib.md"
cat >"${stage}/nested/linked.md" <<'EOF'
# Nested Linked Document

Relative navigation target.
EOF
cp "${repo_root}/resources/quicklook/assets/ordinary.png" "${stage}/assets/ordinary.png"
cp "${repo_root}/resources/quicklook/assets/ordinary.jpg" "${stage}/assets/ordinary.jpg"
cp "${repo_root}/resources/quicklook/assets/ordinary.webp" "${stage}/assets/ordinary.webp"

if [[ "$(find "${stage}" -maxdepth 1 -type f -name '*.md' | wc -l | tr -d ' ')" != "14" || \
      "$(stat -f '%z' "${stage}/14-10mib.md")" != "10485760" || \
      "$(stat -f '%z' "${stage}/13-long-line.md")" -le "2097152" ]]; then
  echo "Umark RC QA workspace failed its file-count or size contract." >&2
  exit 1
fi
mv "${stage}" "${output}"
trap - EXIT

printf '%s\n' \
  "UmarkRCQAWorkspaceF1 markdown=14 assets=png+jpeg+webp lineEndings=lf+crlf sourceFallback=over2MiB exact10MiB=passed root=${output}"
