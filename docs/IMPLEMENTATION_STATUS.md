# Umark Implementation Status

## Current milestone

M0 — Step 3D: Rust staticlib ↔ Swift FFI Probe — **F1 accepted**

## Outcome

> **F1 — official rustup Rust 1.97.1 produced an arm64 static library that
> links into Swift with a strict macOS 14 target and passes the complete ABI
> Probe.**

The original Homebrew-toolchain blocker is resolved without uninstalling
Homebrew Rust, changing Rust versions, moving the locked GPUI revisions,
raising the deployment target, using nightly/build-std, weakening the strict
link, or suppressing symbol-inspection failures.

The completed Step 3C-2D result remains:

> **B1 — under the locked GPUI revisions, macOS 26.6.2, and the verified
> Simplified Pinyin environment, the low-level input foundation passed.**

Step 4A is the next plan step after the Step 3D commit. It was not part of the
FFI acceptance documented here.

## Baseline and locked environment

- Step 3D baseline: `7026e64cf5ac052e0b4097c0f54161e2f23a18b5`.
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

## Implemented Step 3D boundary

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

## Toolchain and artifact evidence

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

Every final command below ran through the official rustup toolchain where
applicable and returned exit code 0. No result is inferred from the earlier
Homebrew run.

| Command | Final result |
|---|---|
| `rustup run 1.97.1 rustc --version --verbose` | Passed, exit 0; pinned release/commit/host confirmed |
| `rustup run 1.97.1 cargo --version` | Passed, exit 0; Cargo 1.97.1 |
| `./scripts/check-gpui-revision.sh` | Passed, exit 0; locked revisions unchanged |
| `rustup run 1.97.1 cargo metadata --format-version 1 --locked` | Passed, exit 0 |
| `rustup run 1.97.1 cargo tree -p umark-ffi --locked` | Passed, exit 0; renderer-neutral graph |
| FFI forbidden-dependency assertion | Passed, exit 0; no GPUI/UI/source-editor/AppKit boundary violation |
| `rustup run 1.97.1 cargo check --workspace --locked` | Passed, exit 0 |
| `rustup run 1.97.1 cargo fmt --all --check` | Passed, exit 0 |
| `rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, exit 0 |
| `rustup run 1.97.1 cargo test -p umark-ffi --locked` | Passed, exit 0: 17 passed, 0 failed |
| `rustup run 1.97.1 cargo test --workspace --locked` | Passed, exit 0: 60 unit tests passed, 0 failed; doc tests passed with 0 tests |
| `./scripts/build-ffi-spike.sh` | Passed, exit 0; isolated archive and strict Swift link verified |
| `./scripts/test-ffi-spike.sh` | Passed, exit 0; output exactly `F1` |
| `xcodebuild` | Not applicable; Step 3D contains no Xcode project or scheme |

The 60 workspace unit tests are 17 `umark-ffi` tests plus 43
`umark-source-editor` tests; the remaining crates and doc-test targets report
zero tests. Cargo check, Clippy, and test still report the known locked
`block v0.1.6` future-incompatibility notice. The dependency was not moved to
hide that warning.

## Documentation

- Toolchain source of truth: `docs/TOOLCHAIN.md`.
- ABI contract and Probe: `docs/FFI_SPIKE.md`.
- Accepted decision: `docs/adr/005-rust-swift-ffi-boundary.md`.
- Resolved failure history: `docs/BLOCKED_3D.md`.
- Compact continuation record: `docs/STEP_3D_HANDOFF.md`.

## Remaining scope boundary

F1 validates ABI mechanics and macOS 14 link compatibility. It does not yet
implement Quick Look HTML rendering, extension lifecycle, sandbox attachment
mapping, signing, app packaging, DMG creation, or a macOS 14 runtime device
matrix. Those remain in later plan steps.
