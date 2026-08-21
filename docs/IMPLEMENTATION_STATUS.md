# Umark Implementation Status

## Current milestone

M0 — Step 4B: Rope-backed `DocumentBuffer` — **accepted**

## Outcome

> **Step 4B passed: `umark-document` now owns a private Ropey-backed UTF-8
> text core, typed position model, exact-boundary conversions, immutable
> snapshots, and a crate-private primitive edit foundation.**

The accepted implementation preserves input text byte-for-byte, keeps Ropey
out of every public signature, and exposes no public mutation path that could
bypass the future transaction system. Its 28 tests include dynamically
generated 1 MiB and 10 MiB documents. The full Workspace has 88 passing unit
tests and no failures.

The prior milestone results remain accepted:

- Step 4A fixed and mechanically enforces the exact acyclic internal
  dependency graph across all 15 Workspace packages.
- Step 3D remains F1: the Rust static library is arm64, links into Swift with
  a strict macOS 14 deployment target, and passes the complete runtime Probe.
- The Step 3C input-foundation result remains B1 under the locked GPUI
  revisions and verified Simplified Pinyin environment.

## Baseline and locked environment

- Step 4B baseline: `0c379469c26ccf6bd4acf92078b504510bdcd91a`.
- Baseline subject: `refactor: normalize Umark crate dependency graph`.
- Workspace: 15 Cargo packages.
- Rust: official rustup 1.97.1, host/target `aarch64-apple-darwin`.
- Rust commit:
  `8bab26f4f68e0e26f0bb7960be334d5b520ea452`.
- Umark build deployment target: macOS 14.0, Apple Silicon arm64.
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.
- The locked transitive `block v0.1.6` future-incompatibility notice remains;
  no lint or dependency constraint was weakened to hide it.

Release-sensitive builds continue to use the official rustup toolchain. The
Homebrew Rust installation remains present but is not used to produce Umark
release artifacts.

## Accepted Step 4B document core

`umark-document` has exactly two external dependencies and no internal Umark
dependency:

```text
umark-document
├── ropey = 1.6.1 (default features off; simd + cr_lines)
└── thiserror = 2.0.20
```

`unicode_lines` is intentionally disabled. LF, CRLF, and standalone CR are
logical line endings; CRLF is one break, while U+2028 remains ordinary text.

The public model consists of:

- `DocumentBuffer`, `DocumentSnapshot`, and `DocumentRevision`;
- `Utf8Offset`, `Utf16Offset`, `CharOffset`, and `LineIndex`;
- `OffsetEncoding`, `DocumentError`, and `SourceSpan`;
- `AnchorBias`, `TextAnchor`, and directional `Selection`; and
- `TextEncoding`, `Utf8Bom`, `DocumentMetadata`, and `LineEnding`.

UTF-8 byte offsets are canonical. UTF-16 exists for platform boundaries and
char offsets count Unicode scalar values. Every fallible conversion verifies
the requested boundary by round trip, accepts the one-past-end document
position, and rejects an interior UTF-8 byte, interior surrogate position,
out-of-range coordinate, reversed span, or invalid line index without
clipping or panicking.

The Ropey `Rope` remains a private field. Read APIs provide chunk iteration,
explicit full materialization, allocated span/line extraction, exact position
conversion, and line spans with or without their delimiter. Empty documents
have one empty line; a trailing line ending produces Ropey's final empty line.
Metadata records UTF-8 encoding, BOM state, and the preferred future line
ending without normalizing stored text.

`DocumentBuffer::snapshot` clones Ropey's shared structure without first
materializing the text. A snapshot is immutable, `Send + Sync`, and retains
its captured text, metadata, and revision after the source buffer changes.

The only mutation foundation is `replace_primitive`, which is `pub(crate)`.
It validates before mutation, applies a replacement atomically through a
cloned rope, advances a checked revision exactly once for a real change, and
leaves both text and revision unchanged for a no-op or invalid input. Step 4C
must wrap this primitive in the formal public transaction API.

The crate source declares `#![forbid(unsafe_code)]`. Production code contains
no `unwrap`, `expect`, `todo!`, `unimplemented!`, or `panic!` path.

## Dependency and FFI regression

The Step 4A internal dependency graph remains exact and acyclic; only the
external `ropey` and `thiserror` leaves were added beneath `umark-document`.
The locked GPUI revisions did not move.

Because `umark-ffi -> umark-markdown -> umark-document`, the FFI Probe was
rebuilt and rerun. It still returns exactly `F1`. The accepted static library
is arm64 and contains 432 Mach-O objects: 390 rustup sysroot objects with
minos 11.0 and 42 Umark objects with minos 14.0. The linked Swift Probe is
arm64, platform macOS, minos 14.0. No FFI ABI or exported symbol changed, and
no Ropey type crosses the FFI boundary.

## Final quality gate

Every command below returned exit code 0:

| Validation | Result |
|---|---|
| GPUI revision check | Locked revisions unchanged |
| Exact internal dependency graph check | 15-package graph passed |
| Locked Cargo metadata | Passed |
| `cargo tree -p umark-document --locked` | Only Ropey 1.6.1 and thiserror 2.0.20 trees |
| `cargo tree -p umark-ffi --locked` | Passed; document dependency visible through Markdown |
| Workspace check | Passed |
| Rustfmt check | Passed |
| Workspace Clippy with `-D warnings` | Passed |
| `cargo test -p umark-document --locked` | 28 passed, 0 failed, including 1 MiB/10 MiB cases |
| Workspace tests | 88 passed, 0 failed: 28 document + 17 FFI + 43 source-editor |
| `cargo doc -p umark-document --no-deps` with `RUSTDOCFLAGS=-D warnings` | Passed |
| FFI Spike test | Rebuilt and returned exactly `F1` |
| `git diff --check` | Passed |

## Documentation

- Document core contract: `docs/DOCUMENT_BUFFER.md`.
- Architecture decision: `docs/adr/007-document-buffer-and-offset-model.md`.
- Step 4B continuation record: `docs/STEP_4B_HANDOFF.md`.
- Dependency inventory: `docs/DEPENDENCIES.md` and
  `THIRD_PARTY_NOTICES.md`.
- Prior boundaries: `docs/STEP_4A_HANDOFF.md` and
  `docs/STEP_3D_HANDOFF.md`.

## Remaining scope boundary

Step 4B does not implement the public `EditTransaction`, anchor migration,
Undo/Redo, composition, file loading/saving, recovery, Markdown parsing, GPUI
integration, or either formal editor. The reserved `transaction.rs`,
`undo.rs`, `file_io.rs`, and `recovery.rs` modules therefore remain empty
ownership boundaries rather than false implementations.

The next plan step is **Step 4C: transactions, Anchor migration, and unified
Undo/Redo**. It must reuse this `DocumentBuffer`, typed offsets, `SourceSpan`,
anchor/selection model, revision, and private primitive edit rather than
creating a second text core.
