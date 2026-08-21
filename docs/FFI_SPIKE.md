# Umark Rust ↔ Swift FFI Spike

## Scope

Step 3D validates the C ABI that the future Finder Quick Look extension will
use to call Rust from Swift. This is a synchronous command-line Probe. It does
not implement Markdown rendering, a Quick Look extension, an Xcode target, an
App bundle, or production packaging.

Accepted environment:

| Component | Version |
|---|---|
| macOS host | 26.6.2 (build 25G83) |
| Architecture | arm64 |
| Rust | official rustup 1.97.1 |
| Rust host | `aarch64-apple-darwin` |
| Xcode | 26.6 (build 17F113) |
| Swift | 6.3.3, driver 1.148.6 |
| Product deployment target | macOS 14.0 |

## ABI

The public header is `crates/umark-ffi/include/umark_ffi.h`. The stable v1
surface is:

```c
typedef struct UmarkBuffer {
    uint8_t *ptr;
    size_t len;
} UmarkBuffer;

uint32_t umark_ffi_version(void);

int32_t umark_ffi_probe_roundtrip(
    const uint8_t *input_ptr,
    size_t input_len,
    UmarkBuffer *out_payload,
    UmarkBuffer *out_error
);

void umark_buffer_free(UmarkBuffer *buffer);
```

`umark_ffi_version()` returns `1`. The Probe validates UTF-8 and returns the
exact input bytes as its payload; it never treats input as a C string. Chinese,
Emoji, and embedded NUL bytes therefore survive without truncation.

The header defines stable status constants for success, null input, impossible
slice length, invalid UTF-8, null output pointers, aliased output pointers, and
a caught Rust panic. Callers branch on the numeric status before reading the
corresponding output.

## Pointer and ownership contract

- `NULL + 0` is valid empty input.
- `NULL + non-zero length` is rejected before Rust constructs a slice.
- A non-null input pointer refers to at least `input_len` readable bytes for
  the duration of the synchronous call, and that byte range does not overlap
  either output object's storage.
- A null output or exact output alias returns a stable error status. Every
  non-null output is writable and initialized to `{NULL, 0}`; distinct output
  objects must not overlap in memory. Any initial output state other than
  `{NULL, 0}` aborts instead of silently losing an existing allocation.
- Success fills only `out_payload`; failure fills only `out_error` when an
  error output is available.
- Rust allocates non-empty output as `Box<[u8]>`. Swift copies the bytes and
  returns ownership through `umark_buffer_free`.
- `umark_buffer_free` clears the structure before releasing its allocation, so
  repeated calls on that same cleared structure are safe. Copying an owning
  `UmarkBuffer` and freeing both copies is prohibited.
- A shape-invalid non-empty buffer or internal unwind in the void free path
  aborts instead of silently pretending ownership was released.
- Swift must not use `free`, `deallocate`, or a no-copy `Data` deallocator for
  Rust-owned output.

The Swift wrapper uses `withUnsafeBytes`, performs one synchronous C call,
copies the payload/error bytes, and calls the Rust free function. Raw pointers
do not cross a closure, actor, or asynchronous boundary.

## Panic boundary

Every status-returning Probe operation that can unwind is inside
`catch_unwind`. An unwind panic maps to the stable panic status and a bounded
UTF-8 error payload; it does not unwind into Swift.

`catch_unwind` cannot recover from `panic=abort`, allocation aborts, invalid
foreign pointers, or other undefined behavior. The pointer preconditions in
the C header remain mandatory.

## Static library and toolchain isolation

`umark-ffi` produces both `rlib` and `staticlib`. Its dependency tree contains
only renderer-neutral internal crates and no GPUI, gpui-component, gpui-base,
umark-ui, umark-source-editor, or AppKit dependency.

The accepted static archive is:

```text
/Users/cheney/Documents/ai/umark/target/ffi-rustup-1.97.1/
  aarch64-apple-darwin/debug/libumark_ffi.a
```

It is built only through official rustup Rust 1.97.1 with
`MACOSX_DEPLOYMENT_TARGET=14.0`, a real macOS SDK, and the isolated
`target/ffi-rustup-1.97.1` directory. The build script checks the shim paths,
resolved toolchain paths, Rust release, host, SDK, deployment target, artifact
location, architecture, and compiler overrides/wrappers before linking Swift.

The archive is non-fat arm64. Its 432 Mach-O object members comprise 390
official Rust sysroot objects at minos 11.0 and 42 Umark objects at minos 14.0;
there are no minos 26 objects and no Homebrew/Cellar Rust path references.

## Symbol verification

Apple LLVM 21's default `xcrun nm -gU` bitcode reader exits 1 when it encounters
LLVM 22 metadata in Rust 1.97.1 members. Its `Unknown attribute kind (105)`
diagnostic is a tool-reader incompatibility, not permission to ignore stderr.
The build script saves the complete default stdout/stderr, requires the three
exports in that stdout, and accepts a non-zero status only when every stderr
line exactly matches the pinned LLVM-reader or symbol-free-member diagnostics.
Any new diagnostic or status fails the build.

The accepted build then runs this native archive export check:

```bash
xcrun nm --no-llvm-bc -gU libumark_ffi.a
```

This disables the incompatible embedded-bitcode reader and enumerates native
Mach-O globally-defined symbols across the archive. It does not validate the
embedded bitcode. The command must exit 0 with empty stderr; the accepted run
produced 3,299 output lines. The build then performs exact, sorted symbol
lookup and found each required export once:

```text
_umark_ffi_version
_umark_ffi_probe_roundtrip
_umark_buffer_free
```

After Swift links, `xcrun nm -gU /tmp/umark-ffi-spike` must also exit 0 with
empty stderr and contain the same three symbols. No diagnostic or command
status is swallowed.

## Swift import and strict link

`macos/UmarkBridge/module.modulemap` imports the C header as module
`UmarkBridge`. `scripts/build-ffi-spike.sh` compiles Swift 6 with warnings as
errors and:

```text
-target arm64-apple-macosx14.0
-Xlinker -deployment_target_mismatches
-Xlinker error
```

The final `/tmp/umark-ffi-spike` is arm64, platform macOS, and minos 14.0.
The build does not create or require a second GPUI source, an Xcode project,
or a universal/Intel archive.

## Probe matrices

Swift runtime cases:

| Case | Expected and observed result |
|---|---|
| ASCII | Exact byte roundtrip |
| Chinese | Exact UTF-8 byte roundtrip |
| Emoji | Exact UTF-8 byte roundtrip |
| `a\0b` | Exact three-byte roundtrip |
| Empty input | Success with `{NULL, 0}` payload |
| Invalid UTF-8 | Error status, empty payload, readable Rust error bytes |
| `NULL + len 1` | Error status, empty payload, readable Rust error bytes |
| Repeated free | Buffer remains `{NULL, 0}` after both frees |

Before running those eight cases, Swift also asserts that
`umark_ffi_version()` equals `UMARK_FFI_ABI_VERSION`.

The 17-test Rust ABI suite additionally covers ABI version, impossible length,
null outputs, output aliasing, allocation/free ownership, panic conversion,
success-with-empty-error, and failure-with-empty-payload invariants.

The Swift executable prints only `F1` after every case passes. Any failed case
exits non-zero and identifies the failure on stderr.

## Result

> **F1 — accepted.**

The official rustup rebuild passed native-archive and linked-binary export
checks, strict Swift linking for `arm64-apple-macosx14.0`, arm64/minos auditing,
all eight Swift runtime cases, and the 17 focused Rust ABI tests. The Probe
printed exactly `F1`.

The previous Homebrew sysroot failure is retained as resolved history in
`docs/BLOCKED_3D.md`. Stable Rust 1.97.1, the GPUI revisions, and Umark's macOS
14 target were not changed to obtain this result.

## Limitations

- The payload is an identity roundtrip, not Quick Look HTML or JSON.
- No asynchronous callback, long-lived Rust handle, cancellation, or threading
  contract is tested.
- No Xcode project exists in this step, so `xcodebuild` is not applicable.
- Runtime execution occurred on the current macOS 26.6.2 host. The strict link,
  object audit, and final minos check establish the build contract; future
  Quick Look work still requires its own macOS 14-compatible CI/device matrix.
- Formal Quick Look attachment mapping, sandbox access, extension lifecycle,
  signing, and packaging remain later plan steps.
