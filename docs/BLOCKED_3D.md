# Resolved: Step 3D Rust staticlib ↔ Swift FFI Probe

## Status

> **Resolved — the official rustup Rust 1.97.1 toolchain produced an arm64
> macOS 14 artifact, the strict Swift link passed, and the Probe returned F1.**

This file is intentionally retained as the historical record of the original
Step 3D failure and the Step 3D-R resolution.

- Last completed baseline: `7026e64cf5ac052e0b4097c0f54161e2f23a18b5`.
- Host: macOS 26.6.2 (build 25G83), arm64.
- Xcode: 26.6 (build 17F113).
- Swift: 6.3.3, driver 1.148.6.
- Required minimum target: macOS 14.0.
- Blocked and resolved date: 2026-08-21.

## Resolution

Official rustup was installed without removing Homebrew Rust. The pinned
1.97.1 toolchain, components, and `aarch64-apple-darwin` target were installed,
then the static library was rebuilt in a new isolated directory with an
explicit macOS 14 deployment target:

```text
/Users/cheney/Documents/ai/umark/target/ffi-rustup-1.97.1/
  aarch64-apple-darwin/debug/libumark_ffi.a
```

The accepted build uses:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
export CARGO_TARGET_DIR="$PWD/target/ffi-rustup-1.97.1"
```

The FFI script now fails fast unless it resolves the official rustup-managed
Rust 1.97.1 host toolchain, the macOS 14 target, a real SDK, and the isolated
artifact path. It explicitly rejects Homebrew/Cellar binaries for this build.

## Root cause

The original active compiler was a Homebrew `packages.arm64_tahoe` Rust 1.97.1
bottle. Its precompiled standard library had been built for the bottle host:

```text
rustc:  /opt/homebrew/bin/rustc
sysroot: /opt/homebrew/Cellar/rust/1.97.1
```

The old archive contained 42 Umark objects at minos 14.0 and 390 precompiled
Rust sysroot objects at minos 26.0. A strict Swift link for
`arm64-apple-macosx14.0` correctly rejected the newer std/core/alloc/panic
objects. Changing only the final executable's load command could not make
those objects compatible with macOS 14.

The separate `nm` exit 1 had a different cause. Apple LLVM 21's default
bitcode reader could not decode LLVM 22 metadata emitted in Rust 1.97.1
members. It reported `Unknown attribute kind (105)` and `no symbols` for some
members, even though the native Mach-O symbol tables and required Umark exports
were present. This diagnostic was not ignored or hidden.

## Homebrew toolchain evidence

```text
rustc path: /opt/homebrew/bin/rustc
sysroot:    /opt/homebrew/Cellar/rust/1.97.1
Rust:       1.97.1
std minos:  26.0
strict macOS 14 Swift link: failed
```

## rustup toolchain evidence

```text
rustc shim:   /Users/cheney/.cargo/bin/rustc
actual rustc: /Users/cheney/.rustup/toolchains/1.97.1-aarch64-apple-darwin/bin/rustc
release:      1.97.1
commit-hash:  8bab26f4f68e0e26f0bb7960be334d5b520ea452
host:         aarch64-apple-darwin
LLVM version: 22.1.6
```

The compiler-reported default deployment target is
`MACOSX_DEPLOYMENT_TARGET=11.0`. Umark does not rely on that default; the
product build explicitly sets 14.0.

The isolated rustup archive listed 433 archive entries and contained 432
Mach-O objects: 390 Rust sysroot objects at minos 11.0 and 42 Umark objects at
minos 14.0. It contained zero minos 26 objects and no `/opt/homebrew` or
`Cellar/rust` path reference.

## Before / after deployment targets

| Evidence | Before: Homebrew | After: official rustup |
|---|---:|---:|
| Umark object minos | 14.0 | 14.0 |
| Rust sysroot object minos | 26.0 | 11.0 |
| Product build target | 14.0 | 14.0 |
| Swift link target | `arm64-apple-macosx14.0` | `arm64-apple-macosx14.0` |
| Final Probe minos | not accepted | 14.0 |
| Strict link result | failed | passed |

## Final nm result

The original diagnostic command remained useful evidence:

```bash
xcrun nm -gU libumark_ffi.a
```

On the rustup archive it still exited 1 because the default bitcode reader
encountered LLVM 22 attribute 105. The accepted native archive export check is:

```bash
xcrun nm --no-llvm-bc -gU libumark_ffi.a
```

The script first preserves the default command's complete stdout/stderr,
requires the three exports in its stdout, prints the stderr, and accepts status
1 only when every diagnostic exactly matches the pinned LLVM-reader or
symbol-free-member classification. It then uses `--no-llvm-bc` to disable the
incompatible embedded-bitcode reader and enumerate native Mach-O
globally-defined symbols across the archive. This is not a bitcode-integrity
claim, a stderr filter, or an ignored failure. The native command exited 0 with
empty stderr and 3,299 output lines. Exact lookup found each required export
once:

```text
_umark_ffi_version
_umark_ffi_probe_roundtrip
_umark_buffer_free
```

The final Swift executable was checked again with `xcrun nm -gU`; that command
also exited 0 with empty stderr and found the same three linked symbols.

## Final Swift link result

Swift was invoked with:

```text
-target arm64-apple-macosx14.0
-Xlinker -deployment_target_mismatches
-Xlinker error
```

The resulting `/tmp/umark-ffi-spike` is arm64, platform macOS, and minos 14.0.
It passed all eight runtime cases on the macOS 26 host and printed exactly:

```text
F1
```

The tested cases are ASCII, Chinese, Emoji, embedded NUL, empty input, invalid
UTF-8, null pointer with nonzero length, and repeated free. The Rust ABI suite
also passes its 17 focused tests. The final rustup workspace gate passed check,
format, Clippy, and all 60 unit tests with zero failures; the known locked
`block v0.1.6` future-incompatibility notice remains visible.

## Rejected workaround history

Before rustup was authorized, an isolated diagnostic rebuilt the standard
library with:

```bash
RUSTC_BOOTSTRAP=1 cargo build -Z build-std=std,panic_unwind ...
```

That experiment demonstrated that compatible standard-library objects removed
the deployment mismatch, but it was never adopted. `-Z build-std` is
nightly-only and experimental; `RUSTC_BOOTSTRAP=1` bypasses the stable-channel
guard; and the path would make every local, CI, and package build depend on an
unstable workaround. The accepted solution remains stable Rust 1.97.1 through
official rustup.

The project also did not suppress linker diagnostics, edit Mach-O load
commands, ignore `nm` status, raise the deployment target to macOS 26, change
Rust versions, update GPUI, uninstall Homebrew Rust, or discard the FFI work.

## Closure

The original deployment incompatibility and the symbol-inspection diagnostic
are both explained and covered by fail-fast checks. Step 3D now meets F1. The
authoritative current status is in `docs/IMPLEMENTATION_STATUS.md`; the compact
handoff is `docs/STEP_3D_HANDOFF.md`.
