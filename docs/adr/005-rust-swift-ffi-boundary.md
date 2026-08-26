# ADR 005: Rust and Swift FFI Boundary

## Status

Accepted on 2026-08-21 by the Step 3D F1 Probe; extended without an ABI-version
change by ADR 037 on 2026-08-26.

The accepted build uses official rustup-managed Rust 1.97.1, an isolated
target directory, and a strict arm64 macOS 14 Swift link. The original
Homebrew-toolchain failure and its resolution remain in
`docs/BLOCKED_3D.md`.

## Context

The future Finder Quick Look extension is a Swift extension process, while
Markdown parsing and safe HTML generation belong in Rust. The boundary must
preserve arbitrary UTF-8 bytes, including embedded NUL, make allocation
ownership explicit, and prevent a Rust unwind from crossing the C ABI.

The ABI must remain independent of GPUI so the extension does not link the
application UI stack. Its release artifacts must retain Umark's macOS 14.0
minimum deployment target regardless of the host machine used to build them.

## Decision

Use a versioned synchronous C ABI with pointer-and-length input and an explicit
Rust-owned output buffer:

```text
Swift-owned input bytes
  -> const uint8_t pointer + size_t length
  -> Rust validates arguments and UTF-8
  -> Rust-owned Box<[u8]> payload or error
  -> Swift copies bytes
  -> umark_buffer_free clears and releases the Rust allocation
```

The original v1 boundary exports:

- `umark_ffi_version`;
- `umark_ffi_probe_roundtrip`; and
- `umark_buffer_free`.

ADR 037 adds the production `umark_render_quicklook` operation and independent
`umark_quicklook_schema_version` after the renderer-neutral Markdown and HTML
layers. They reuse the same buffer, status, validation, ownership, and
panic-boundary rules; existing ABI values and functions are unchanged.

Release-sensitive artifacts use official rustup-managed Rust 1.97.1. They set
`MACOSX_DEPLOYMENT_TARGET=14.0`, use a clean toolchain-specific Cargo target
directory, keep deployment mismatches as linker errors, and audit both the
archive's native exports and final Mach-O. Homebrew Rust may remain installed
but is not used for these artifacts.

## Required invariants

- No C string crosses the boundary.
- `NULL + 0` represents empty input; `NULL + non-zero length` is invalid.
- Lengths that cannot form a Rust slice are rejected before slice creation.
- Null outputs and exact output aliases return stable statuses. Every non-null
  output is writable and initialized to `{NULL, 0}`, distinct output objects
  do not overlap in memory, and the input byte range does not overlap either
  output object's storage. Any other initial output state aborts rather than
  losing an allocation.
- Exactly one of payload or error is populated.
- Non-empty output is allocated and freed by Rust.
- Free clears the original structure before deallocation; repeat-free is safe
  only on that same cleared structure.
- A shape-invalid non-empty buffer or internal unwind in the void free path
  aborts rather than silently leaking or crossing the ABI.
- Copying an owning buffer and freeing both copies is prohibited.
- Swift copies output before freeing and never transfers the pointer to
  `Data(bytesNoCopy:)`, libc `free`, or Swift `deallocate`.
- Exported work is protected by `catch_unwind`; an unwind maps to a stable
  status instead of entering Swift.
- The FFI crate has no GPUI, gpui-component, gpui-base, UI, source-editor, or
  AppKit dependency.
- The static archive and final Swift executable are arm64; the executable is
  platform macOS with minos 14.0.

## Alternatives rejected

### NUL-terminated C strings

Rejected because Markdown and error payloads are byte sequences and embedded
NUL must not truncate them. C strings also make the input length and ownership
contract less explicit.

### Swift-allocated output buffers

Rejected for v1 because a caller-provided capacity/retry protocol adds another
failure surface and makes large result sizing more complex. Rust already knows
the exact result length and can return one boxed slice.

### Sharing Rust allocation with no-copy Swift Data

Rejected because Swift's standard deallocators do not call the Rust ownership
function. A custom lifetime wrapper could work, but is unnecessary and riskier
than copying at this synchronous extension boundary.

### Letting panic or language errors cross the ABI

Rejected because Rust unwinding through a foreign ABI is not a supported error
transport. Stable status codes plus a byte error payload keep failure explicit.

### Homebrew Rust for release-sensitive artifacts

Rejected after the Homebrew 1.97.1 bottle contributed macOS 26 precompiled
standard-library objects to an otherwise macOS 14 archive. The same Rust
version installed by official rustup supplied compatible minos 11 objects and
passed the strict link without changing Umark's deployment target.

### Nightly or `-Z build-std`

Rejected because it would replace a supported stable toolchain with an
experimental, permanently special build path. It was used only as historical
diagnostic evidence and is not part of local, CI, or packaging commands.

## Consequences

- Swift must copy payload bytes before returning ownership to Rust.
- Every new exported function must preserve the v1 validation and ownership
  contract and receive Rust and Swift tests.
- ABI status values and struct layout are compatibility surface and cannot be
  renumbered or reordered casually.
- `catch_unwind` handles unwind panics only; aborts, OOM, and invalid foreign
  pointers remain outside the recovery boundary and are documented as caller
  preconditions.
- The CLI Probe validates ABI mechanics only. It does not prove Quick Look
  extension registration, sandbox behavior, HTML correctness, signing, or
  packaging.
- Toolchain, Xcode, SDK, deployment target, FFI dependency, and packaging-host
  changes require the deployment and symbol audit to be repeated.
- Apple `nm`'s default LLVM metadata reader is not an archive-integrity oracle.
  Its status and complete stderr are preserved and strictly classified. The
  accepted native export audit then uses `nm --no-llvm-bc -gU` to enumerate
  native Mach-O globally-defined symbols across the archive with a required
  zero status and empty stderr; it does not validate embedded bitcode. A second
  required-symbol check runs on the linked executable.
