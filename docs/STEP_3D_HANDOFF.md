# Umark Step 3D Handoff

## 1. Scope and commit boundary

This handoff covers the Rust staticlib ↔ Swift C ABI Probe required before
Quick Look integration.

- Baseline SHA: `7026e64cf5ac052e0b4097c0f54161e2f23a18b5`.
- Completion commit: `feat(ffi): add Rust Swift staticlib probe`
  (the commit containing this handoff).
- Completion SHA authoritative lookup:
  `git log -1 --format=%H -- docs/STEP_3D_HANDOFF.md`.
- Acceptance date: 2026-08-21.
- Result: **F1**.

A Git commit cannot embed its own content-addressed SHA. The path-specific Git
lookup above is the canonical record; the next handoff should record its
resolved value as the exact baseline.

Step 3D does not implement Quick Look rendering, an Xcode target, an extension,
signing, an App bundle, or packaging.

## 2. Locked environment

| Item | Value |
|---|---|
| Host | macOS 26.6.2 (build 25G83), arm64 |
| Xcode | 26.6 (build 17F113) |
| Swift | 6.3.3, driver 1.148.6 |
| Rust | official rustup 1.97.1 |
| Rust commit | `8bab26f4f68e0e26f0bb7960be334d5b520ea452` |
| Rust host / target | `aarch64-apple-darwin` |
| Rust default deployment target | 11.0 |
| Umark product target | macOS 14.0 |
| `gpui-component` / `gpui-base` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| Zed GPUI | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

The official rustup compiler resolves as:

```text
/Users/cheney/.cargo/bin/rustc
  -> /Users/cheney/.rustup/toolchains/1.97.1-aarch64-apple-darwin/bin/rustc
```

Homebrew Rust remains installed at `/opt/homebrew/bin/rustc` but is not used
for release-sensitive Umark artifacts.

## 3. ABI boundary

The v1 boundary is a synchronous pointer-and-length C ABI:

```text
Swift-owned bytes
  -> Rust validation and UTF-8 decoding
  -> Rust-owned payload or error UmarkBuffer
  -> Swift byte copy
  -> Rust umark_buffer_free
```

Exports:

- `umark_ffi_version`;
- `umark_ffi_probe_roundtrip`; and
- `umark_buffer_free`.

The contract supports Chinese, Emoji, embedded NUL, empty input, stable error
statuses, Rust allocation/free, safe repeat-free after clearing, and a
`catch_unwind` barrier for status-returning work. Input storage cannot overlap
the output objects, every output starts as `{NULL, 0}`, and any other initial
output state aborts rather than losing an allocation. A shape-invalid free
buffer or internal unwind in the void free path also aborts rather than hiding
ownership failure.

The FFI dependency tree remains renderer-neutral and contains no GPUI,
gpui-component, gpui-base, umark-ui, umark-source-editor, or AppKit.

## 4. Original blocker and root cause

The first attempt used Homebrew Rust 1.97.1:

```text
rustc:  /opt/homebrew/bin/rustc
sysroot: /opt/homebrew/Cellar/rust/1.97.1
```

Its precompiled standard-library objects were minos 26.0. Umark's own objects
were minos 14.0, but a strict Swift link correctly rejected the combined
archive for an `arm64-apple-macosx14.0` target.

Apple LLVM 21's default `nm` reader also exited 1 on LLVM 22 metadata with
`Unknown attribute kind (105)`. The symbols were present; the reader could not
decode the embedded metadata. `docs/BLOCKED_3D.md` retains the exact history,
including the rejected `RUSTC_BOOTSTRAP=1 -Z build-std` experiment.

## 5. Accepted toolchain and artifact

Official rustup was installed while preserving Homebrew Rust. The static
library was rebuilt in the isolated target directory:

```text
/Users/cheney/Documents/ai/umark/target/ffi-rustup-1.97.1/
  aarch64-apple-darwin/debug/libumark_ffi.a
```

The archive is non-fat arm64. Its 433 entries include 432 Mach-O objects:

| Object group | Count | minos |
|---|---:|---:|
| Official Rust sysroot | 390 | 11.0 |
| Umark | 42 | 14.0 |

There are zero minos 26 objects and no `/opt/homebrew` or `Cellar/rust` path
references. The product build still explicitly sets
`MACOSX_DEPLOYMENT_TARGET=14.0`; it does not rely on Rust's default 11.0.

## 6. Symbol acceptance

The raw `xcrun nm -gU` command remains a recorded diagnostic and still exits 1
when its LLVM 21 bitcode reader encounters LLVM 22 attribute 105. That status
is not ignored: every build saves its stdout/stderr, requires the three raw
exports, emits the stderr, and accepts only the exact pinned LLVM-reader and
symbol-free-member diagnostics. Any unclassified line or status fails.

The build performs a complete native Mach-O symbol-table audit with:

```bash
xcrun nm --no-llvm-bc -gU libumark_ffi.a
```

This command disables the embedded-bitcode reader and enumerates native Mach-O
globally-defined symbols across the archive; it is not a bitcode-integrity
check. It exits 0 with empty stderr and 3,299 output lines, and reports each of
the three exact exports once:

```text
_umark_ffi_version
_umark_ffi_probe_roundtrip
_umark_buffer_free
```

After linking, `xcrun nm -gU /tmp/umark-ffi-spike` independently exits 0 with
empty stderr and confirms the same three symbols in the final executable.

## 7. Strict Swift result

Swift links with warnings as errors and:

```text
-target arm64-apple-macosx14.0
-Xlinker -deployment_target_mismatches
-Xlinker error
```

Final executable:

```text
/tmp/umark-ffi-spike
architecture: arm64
platform: MACOS
minos: 14.0
```

All runtime cases passed on the current host:

| Scenario | Result |
|---|---|
| ABI version | Passed |
| ASCII | Passed |
| Chinese | Passed |
| Emoji | Passed |
| Embedded NUL (`a\0b`) | Passed |
| Empty input | Passed |
| Invalid UTF-8 with readable Rust error | Passed |
| Null pointer + nonzero length with readable Rust error | Passed |
| Repeated Rust buffer free | Passed |

The Probe printed exactly `F1`. The focused Rust ABI suite passed 17 tests,
including null output, output aliasing, panic barrier, and payload/error
emptiness invariants not all repeated by the Swift CLI.

## 8. Fail-fast build policy

`scripts/build-ffi-spike.sh` rejects:

- missing rustup;
- any Rust release other than 1.97.1;
- a non-`aarch64-apple-darwin` host;
- resolved compilers outside `$HOME/.rustup/toolchains`;
- Homebrew or Cellar Rust binaries;
- compiler and wrapper overrides that could bypass the verified rustc;
- `RUSTC_BOOTSTRAP`/nightly build-std workarounds;
- a deployment target other than 14.0;
- a missing SDK;
- a Cargo target directory other than the isolated rustup directory;
- non-arm64 archives or executables;
- any archive/binary symbol command failure or stderr;
- a missing exact ABI symbol; and
- a final platform/minos other than macOS 14.0.

This strict policy applies first to FFI and future Quick Look, app, DMG, and
release CI artifacts. It does not uninstall or globally prohibit Homebrew Rust
for unrelated local commands.

## 9. Validation

Every listed final command returned exit code 0. Rust commands used the
official rustup 1.97.1 toolchain; values from the former Homebrew run are not
substitutes.

| Command | Result |
|---|---|
| `rustup run 1.97.1 rustc --version --verbose` | Passed, exit 0; pinned release/commit/host confirmed |
| `rustup run 1.97.1 cargo --version` | Passed, exit 0; Cargo 1.97.1 |
| `./scripts/check-gpui-revision.sh` | Passed, exit 0; GPUI pins unchanged |
| `rustup run 1.97.1 cargo metadata --format-version 1 --locked` | Passed, exit 0 |
| `rustup run 1.97.1 cargo tree -p umark-ffi --locked` | Passed, exit 0; renderer-neutral graph |
| FFI forbidden-dependency assertion | Passed, exit 0; no GPUI/UI/source-editor/AppKit violation |
| `rustup run 1.97.1 cargo check --workspace --locked` | Passed, exit 0 |
| `rustup run 1.97.1 cargo fmt --all --check` | Passed, exit 0 |
| `rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed, exit 0 |
| `rustup run 1.97.1 cargo test -p umark-ffi --locked` | Passed, exit 0: 17 passed, 0 failed |
| `rustup run 1.97.1 cargo test --workspace --locked` | Passed, exit 0: 60 unit tests passed, 0 failed; doc tests passed with 0 tests |
| `./scripts/build-ffi-spike.sh` | Passed, exit 0; strict link and artifact audits passed |
| `./scripts/test-ffi-spike.sh` | Passed, exit 0; output exactly `F1` |

The workspace total is 17 FFI tests plus 43 source-editor tests; other crate
and doc-test targets report zero tests. Check, Clippy, and test retain the known
locked `block v0.1.6` future-incompatibility notice. No dependency was moved to
hide it.

## 10. Files in the Step 3D commit

Rust/C:

- `crates/umark-ffi/Cargo.toml`
- `crates/umark-ffi/src/lib.rs`
- `crates/umark-ffi/src/buffer.rs`
- `crates/umark-ffi/src/error.rs`
- `crates/umark-ffi/src/c_api.rs`
- `crates/umark-ffi/include/umark_ffi.h`

Swift/build:

- `macos/UmarkBridge/module.modulemap`
- `macos/FFISpike/main.swift`
- `scripts/build-ffi-spike.sh`
- `scripts/test-ffi-spike.sh`

Documents:

- `README.md`
- `docs/TOOLCHAIN.md`
- `docs/DEPENDENCIES.md`
- `docs/FFI_SPIKE.md`
- `docs/adr/005-rust-swift-ffi-boundary.md`
- `docs/BLOCKED_3D.md` (resolved history)
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/STEP_3D_HANDOFF.md`

The user's total execution plan is not part of the Step 3D commit. No GPUI
revision, third-party dependency, or unrelated file is changed.

## 11. Next step

After the Step 3D commit exists, proceed directly to Step 4A and normalize the
formal internal dependency graph. Do not treat the identity-roundtrip Probe as
the production Quick Look render API.
