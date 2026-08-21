# Umark Implementation Status

## Current milestone

M0 — Step 4A: formal crate dependency graph normalization — **accepted**

## Outcome

> **Step 4A passed: all 15 Workspace packages match the accepted direct
> internal dependency graph, and the graph is acyclic.**

The two Editor crates no longer depend on `umark-workspace`. Preview also no
longer carries its obsolete Workspace edge. The change is limited to three
manifests, their local dependency arrays in `Cargo.lock`, an executable graph
check, and documentation. No Rust source or third-party dependency changed.

The prior milestone results remain accepted:

> **B1 — under the locked GPUI revisions, macOS 26.6.2, and the verified
> Simplified Pinyin environment, the low-level input foundation passed.**

> **F1 — official rustup Rust 1.97.1 produced an arm64 static library that
> links into Swift with a strict macOS 14 target and passes the complete ABI
> Probe.**

## Baseline and locked environment

- Step 4A baseline: `a11b42ac164764da4fadabc06e6c5430f6057838`.
- Step 3D completion / Step 4A baseline commit subject:
  `feat(ffi): add Rust Swift staticlib probe`.
- Workspace: 15 Cargo packages.
- Rust: official rustup 1.97.1.
- Rust commit:
  `8bab26f4f68e0e26f0bb7960be334d5b520ea452`.
- Rust host / target: `aarch64-apple-darwin`.
- Rust default deployment target: 11.0.
- Umark build deployment target: 14.0.
- Host: macOS 26.6.2 (build 25G83), arm64.
- Xcode: 26.6 (build 17F113).
- Swift: 6.3.3, driver 1.148.6.
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.
- The known transitive `block v0.1.6` future-incompatibility notice remains;
  no dependency was moved to suppress it.

Homebrew Rust remains installed at `/opt/homebrew/bin/rustc`, with its old
sysroot at `/opt/homebrew/Cellar/rust/1.97.1`. Release-sensitive Umark builds
resolve instead through `/Users/cheney/.cargo/bin/rustc` to:

```text
/Users/cheney/.rustup/toolchains/1.97.1-aarch64-apple-darwin/bin/rustc
```

## Normalized Step 4A internal graph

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

External GPUI infrastructure is intentionally outside this internal business
graph. `umark-source-editor` still depends on `gpui` and `gpui-component`; the
locked revisions did not move.

Step 4A made these manifest-only changes:

- `umark-source-editor` replaced `umark-workspace` with `umark-document` and
  `umark-theme`;
- `umark-rich-editor` replaced `umark-workspace` with `umark-document`,
  `umark-markdown`, `umark-render-model`, and `umark-theme`; and
- `umark-preview` removed `umark-workspace`, retaining `umark-render-model` and
  `umark-theme`.

The other 12 package manifests already matched the final graph.
`umark-test-support` remains independent with no internal dependency. All
repository `.rs` files already contained no `umark_workspace` reference, so
this step required no Rust source edit. `Cargo.lock` changed only the three
affected packages' local dependency arrays.

Future Editors will receive document capability through a constructor, narrow
trait, or `Entity<DocumentBuffer>` rather than reading Workspace global state.
This is an architectural constraint, not a claim that `DocumentBuffer`, Rope
storage, or the formal Editors have been implemented.

ADR 006 records the complete graph, topological layers, and ownership
invariants. `scripts/check-crate-dependency-graph.sh` first resolves locked
metadata and then enforces the exact Workspace member set and exact direct
internal dependency set across all features and targets using the pinned
rustup/Cargo toolchain and AWK.

## Accepted prior Step 3D boundary

The accepted implementation provides:

- `rlib` plus `staticlib` output;
- ABI version 1;
- `#[repr(C)] UmarkBuffer` pointer/length layout;
- exact `umark_ffi_version`, `umark_ffi_probe_roundtrip`, and
  `umark_buffer_free` exports;
- UTF-8 validation and byte-exact ASCII/Chinese/Emoji/NUL roundtrip;
- stable null, length, UTF-8, output, alias, and panic statuses;
- Rust allocation and Rust free, including clear-on-free and repeat-free;
- explicit input/output non-overlap and empty-output initialization contracts;
- fail-fast abort for dirty output slots, shape-invalid free buffers, or an
  internal free-path unwind;
- a `catch_unwind` boundary for the status-returning Probe;
- success-with-empty-error and failure-with-empty-payload invariants;
- C header, Clang module map, Swift 6 wrapper, and build/test scripts; and
- 17 Rust ABI tests plus eight Swift runtime cases.

`umark-ffi` adds no external crate and has no dependency on GPUI,
gpui-component, gpui-base, umark-ui, umark-source-editor, or AppKit.

## Step 3D toolchain and artifact evidence

| Check | Result |
|---|---|
| Homebrew staticlib before | Failed strict macOS 14 link; 390 sysroot objects were minos 26.0 |
| rustup staticlib after | Passed; 390 sysroot objects minos 11.0 and 42 Umark objects minos 14.0 |
| Isolated target | `target/ffi-rustup-1.97.1` |
| Static library | arm64; 433 archive entries / 432 Mach-O objects |
| Homebrew path contamination | None found in the accepted archive |
| Apple `xcrun nm -gU` diagnostic | Exit 1: LLVM 21 reader cannot decode LLVM 22 attribute 105 |
| Native archive export audit | `xcrun nm --no-llvm-bc -gU`: exit 0, empty stderr, 3,299 output lines |
| Exact archive symbols | All three `_umark_*` exports present exactly once |
| Strict Swift link | Passed with `-target arm64-apple-macosx14.0` and deployment mismatches as errors |
| Final Probe | `/tmp/umark-ffi-spike`: arm64, platform macOS, minos 14.0 |
| Final binary symbol audit | `xcrun nm -gU`: exit 0, empty stderr; all three exports present |
| Swift runtime | Eight cases passed; output exactly `F1` |
| Rust ABI suite | 17 passed, 0 failed |

The build saves and classifies the raw Apple `nm` status and complete stderr;
it is not hidden with `|| true` or a downstream `grep`. The accepted native
command disables only the incompatible embedded-bitcode reader, requires
status 0 and empty stderr while enumerating native globally-defined symbols
across the archive, and does not claim to validate embedded bitcode. The linked
executable is checked independently.

## Final quality gate

Every Step 4A validation below ran through the official rustup toolchain where
applicable and returned exit code 0.

| Command | Final result |
|---|---|
| `bash -n scripts/check-crate-dependency-graph.sh` | Passed, exit 0 |
| `./scripts/check-gpui-revision.sh` | Passed, exit 0; locked revisions unchanged |
| `rustup run 1.97.1 cargo metadata --format-version 1 --locked` | Passed, exit 0 |
| Exact 15-package metadata/JQ direct-internal-graph assertion | Passed, exit 0 |
| `./scripts/check-crate-dependency-graph.sh` | Passed, exit 0; `Umark internal dependency graph: passed` |
| `rustup run 1.97.1 cargo tree --workspace` | Passed, exit 0; no cycle |
| `rustup run 1.97.1 cargo check --workspace --locked` | Passed, exit 0 |
| `rustup run 1.97.1 cargo fmt --all --check` | Passed, exit 0 |
| `rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, exit 0 |
| `rustup run 1.97.1 cargo test --workspace --locked` | Passed, exit 0: 60 unit tests passed, 0 failed; doc tests passed with 0 tests |

The 60 workspace unit tests are 17 `umark-ffi` tests plus 43
`umark-source-editor` tests; the remaining crates and doc-test targets report
zero tests. Cargo check, Clippy, and test still report the known locked
`block v0.1.6` future-incompatibility notice. The dependency was not moved to
hide that warning.

## Documentation

- Dependency-graph decision: `docs/adr/006-crate-dependency-graph.md`.
- Step 4A continuation record: `docs/STEP_4A_HANDOFF.md`.
- Toolchain source of truth: `docs/TOOLCHAIN.md`.
- FFI contract and accepted Probe: `docs/FFI_SPIKE.md`,
  `docs/adr/005-rust-swift-ffi-boundary.md`, and
  `docs/STEP_3D_HANDOFF.md`.

## Remaining scope boundary

Step 4A normalizes manifests only. It does not implement `DocumentBuffer`, a
Rope, indexed offsets, the formal Source/Rich Editors, Markdown rendering,
Quick Look, packaging, or release validation.

The next plan step is **Step 4B: Rope-backed `DocumentBuffer`** in
`umark-document`.
