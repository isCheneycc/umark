# Umark Step 4A Handoff

## 1. Scope and commit boundary

This handoff covers the formal normalization and enforcement of Umark's
15-package internal crate dependency graph.

- Baseline SHA: `a11b42ac164764da4fadabc06e6c5430f6057838`.
- Completion commit: `refactor: normalize Umark crate dependency graph`
  (the commit containing this handoff).
- Completion SHA authoritative lookup:
  `git log -1 --format=%H -- docs/STEP_4A_HANDOFF.md`.
- Acceptance date: 2026-08-21.
- Result: **accepted; exact graph matched and no cycle was found**.

A Git commit cannot embed its own content-addressed SHA. The path-specific Git
lookup above is the canonical completion record; the next handoff should use
its resolved value as the exact baseline.

Step 4A changes manifest architecture only. It does not implement a formal
Editor, `DocumentBuffer`, Rope storage, or a document-injection API.

## 2. Dependency changes

Three direct internal dependency sets changed:

| Package | Before | After |
|---|---|---|
| `umark-source-editor` | `umark-workspace` | `umark-document`, `umark-theme` |
| `umark-rich-editor` | `umark-workspace` | `umark-document`, `umark-markdown`, `umark-render-model`, `umark-theme` |
| `umark-preview` | `umark-render-model`, `umark-theme`, `umark-workspace` | `umark-render-model`, `umark-theme` |

`umark-source-editor` retains its external `gpui` and `gpui-component`
dependencies. The other 12 package manifests already matched the accepted
graph. `umark-test-support` remains independent and has no internal dependency.

The resulting direct internal graph is:

| Package | Direct Umark dependencies |
|---|---|
| `umark-document` | None |
| `umark-render-model` | None |
| `umark-theme` | None |
| `umark-assets` | None |
| `umark-macos` | None |
| `umark-test-support` | None |
| `umark-markdown` | `umark-document`, `umark-render-model` |
| `umark-source-editor` | `umark-document`, `umark-theme` |
| `umark-preview` | `umark-render-model`, `umark-theme` |
| `umark-render-html` | `umark-render-model`, `umark-theme` |
| `umark-rich-editor` | `umark-document`, `umark-markdown`, `umark-render-model`, `umark-theme` |
| `umark-workspace` | `umark-assets`, `umark-document`, `umark-markdown` |
| `umark-ffi` | `umark-markdown`, `umark-render-html` |
| `umark-ui` | `umark-macos`, `umark-preview`, `umark-rich-editor`, `umark-source-editor`, `umark-theme`, `umark-workspace` |
| `umark-app` | `umark-macos`, `umark-ui` |

External GPUI and utility crates are outside the internal business graph. The
GPUI pins and every third-party dependency remain unchanged.

## 3. Architecture rule

Workspace is an application coordination layer, not a service locator for an
Editor. Future Source and Rich Editors must receive the document explicitly
through a constructor, a narrow trait, or an `Entity<DocumentBuffer>`. They
must not read document state through a Workspace global.

The concrete injection API is intentionally deferred until the relevant types
exist. Step 4A does not claim that `DocumentBuffer`, Rope storage, or either
formal Editor is implemented.

ADR 006 records the complete graph, its topological layers, and the ownership
invariants. `scripts/check-crate-dependency-graph.sh` first resolves locked
metadata and then asserts both the exact Workspace member set and every
member's exact direct-internal-dependency set across all features and targets,
so a future package or unintended edge fails explicitly even when it would not
create a Cargo cycle.

## 4. Source and lockfile impact

Repository-wide inspection found no `umark_workspace` reference in any `.rs`
file before this change. Step 4A therefore changes no Rust source.

`Cargo.lock` changes only the local dependency arrays for
`umark-source-editor`, `umark-rich-editor`, and `umark-preview`. There is no new
crate version, downloaded dependency, GPUI revision, or toolchain change.

## 5. Validation

All final commands returned exit code 0.

| Command | Result |
|---|---|
| `bash -n scripts/check-crate-dependency-graph.sh` | Passed, exit 0 |
| `./scripts/check-gpui-revision.sh` | Passed, exit 0; GPUI revisions unchanged |
| `rustup run 1.97.1 cargo metadata --format-version 1 --locked` | Passed, exit 0 |
| Exact metadata/JQ assertion for all 15 packages' direct internal graph | Passed, exit 0 |
| `./scripts/check-crate-dependency-graph.sh` | Passed, exit 0; output `Umark internal dependency graph: passed` |
| `rustup run 1.97.1 cargo tree --workspace` | Passed, exit 0; no cycle |
| `rustup run 1.97.1 cargo check --workspace --locked` | Passed, exit 0 |
| `rustup run 1.97.1 cargo fmt --all --check` | Passed, exit 0 |
| `rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, exit 0 |
| `rustup run 1.97.1 cargo test --workspace --locked` | Passed, exit 0; 60 unit tests passed, 0 failed |

The unit-test total is 17 `umark-ffi` tests plus 43
`umark-source-editor` tests. All other crate targets and doc tests report zero
tests. Cargo check, Clippy, and test retain the known locked `block v0.1.6`
future-incompatibility notice; no dependency was moved to hide it.

## 6. Files in the Step 4A commit

Manifests and lockfile:

- `crates/umark-source-editor/Cargo.toml`
- `crates/umark-rich-editor/Cargo.toml`
- `crates/umark-preview/Cargo.toml`
- `Cargo.lock`

Enforcement and documentation:

- `scripts/check-crate-dependency-graph.sh`
- `docs/adr/006-crate-dependency-graph.md`
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/STEP_4A_HANDOFF.md`

No `.rs` file, third-party dependency, GPUI revision, or other document is
part of Step 4A.

## 7. Next step

Proceed to **Step 4B: Rope-backed `DocumentBuffer`** in `umark-document`.
Keep the document as the unique source of truth and preserve ADR 006's graph;
do not move document ownership into Workspace or either Editor.
