# Step 4B Handoff: Rope-backed DocumentBuffer

## Status

Step 4B was accepted on 2026-08-21.

- Baseline SHA: `0c379469c26ccf6bd4acf92078b504510bdcd91a`.
- Baseline subject: `refactor: normalize Umark crate dependency graph`.
- Completion commit subject:
  `feat(document): add rope-backed document buffer`.
- Resolve the completion SHA from a checkout containing this document with:

  ```bash
  git log -1 --format=%H -- docs/STEP_4B_HANDOFF.md
  ```

The handoff intentionally records a path-based lookup rather than embedding
the commit's own SHA before that commit exists.

## Dependencies

The root Workspace pins, and among Umark member manifests only
`umark-document` directly consumes:

```toml
ropey = {
    version = "=1.6.1",
    default-features = false,
    features = ["simd", "cr_lines"]
}
thiserror = "=2.0.20"
```

`cr_lines` makes LF, CRLF, and standalone CR line endings, with CRLF treated
as one break. `unicode_lines` is not enabled, so U+2028 and the other extended
Unicode separators do not become Markdown line endings. Ropey 2 beta was not
required. `umark-document` gained no internal Umark dependency, and the
accepted Step 4A graph remains unchanged.

## Public types

- Text storage: `DocumentBuffer`, `DocumentSnapshot`, `DocumentRevision`.
- Positions: `Utf8Offset`, `Utf16Offset`, `CharOffset`, `LineIndex`.
- Validation: `OffsetEncoding`, `DocumentError`, `SourceSpan`.
- Carets/selections: `AnchorBias`, `TextAnchor`, `Selection`.
- Metadata: `TextEncoding`, `Utf8Bom`, `DocumentMetadata`, `LineEnding`.

Ropey is private. No public function, return type, iterator item, error, or
field exposes `ropey::Rope`, `RopeSlice`, or another Ropey type.

## DocumentBuffer API

Construction and state:

- `new`, `from_text`, and `from_text_with_metadata` preserve input text
  without trimming, BOM reinterpretation, or line-ending normalization;
- `is_empty`, byte/char/UTF-16/line lengths, revision, metadata, and preferred
  line ending expose typed state; and
- revision zero is initial, real mutations use checked addition, and revisions
  never wrap.

Reading:

- `chunks` borrows backend chunks without full materialization;
- `materialize_text` explicitly allocates the complete O(n) `String` and is
  reserved for parse/export/debug/test boundaries rather than keystrokes,
  layout, or render;
- `slice_to_string` and `line_to_string` allocate only requested content; and
- `line_span` includes LF/CRLF/CR, while `line_content_span` removes exactly
  that delimiter.

Position conversion:

- UTF-8 byte <-> char;
- char <-> UTF-16 code unit;
- UTF-8 byte <-> UTF-16 code unit;
- UTF-8 byte/char -> line; and
- line -> UTF-8 byte/char start.

Empty text has one empty line. A trailing line break creates Ropey's final
empty line. `LineIndex::new(len_lines())` is not readable; the document-end
position is represented by `len_bytes()` instead.

## Exact position rules

UTF-8 byte offsets are canonical. Offset types do not implicitly convert or
perform cross-coordinate arithmetic. The one-past-end offset is legal for
document positions.

Ropey's conversion result is always round-tripped before acceptance:

```text
UTF-8 requested -> char -> UTF-8 must equal requested
UTF-16 requested -> char -> UTF-16 must equal requested
```

Consequently an interior multi-byte UTF-8 position, an interior UTF-16
surrogate position, an out-of-bounds coordinate, an invalid line index, or a
reversed `SourceSpan` returns a typed `DocumentError`. There is no silent
clipping, normalization, or panic.

## Snapshot behavior

`DocumentBuffer::snapshot` clones Ropey's structurally shared tree without
materializing the full document. `DocumentSnapshot` is immutable and verified
at compile time as `Send + Sync`. Its chunks, lengths, conversions, line APIs,
metadata, and revision remain fixed after the source buffer changes. Internal
tests also verify Ropey instance sharing at snapshot creation.

## Primitive edit boundary

`DocumentBuffer::replace_primitive` and `PrimitiveEditOutcome` are
`pub(crate)`, not public. The primitive:

1. validates the full UTF-8 span before mutation;
2. requires exact character boundaries;
3. compares the existing slice for no-op detection;
4. prepares the checked next revision;
5. removes and inserts into a cloned rope; and
6. commits text and revision together only after success.

A changed edit advances revision exactly once. Equal replacement and
empty-with-empty replacement are no-ops. Invalid input leaves both text and
revision untouched. The primitive intentionally performs no anchor migration,
Undo recording, or public transaction construction; Step 4C owns those
responsibilities and must be the public mutation entry point.

## Correctness suites

The `umark-document` suite has 28 tests and no failures. It covers:

- empty, ASCII, Chinese, emoji, flags, ZWJ sequences, precomposed and
  decomposed accents, and mixed text;
- every legal UTF-8/char/UTF-16 round trip and the document end;
- illegal interior UTF-8/UTF-16 boundaries, bounds, reversed spans, and line
  indexes without panic;
- LF, CRLF, CR, trailing breaks, empty/final-empty lines, mixed endings, and
  the configured U+2028 behavior;
- primitive insert/delete/replace around multibyte text and CRLF, atomic
  invalid input, no-ops, and one-step revisions;
- immutable structurally shared snapshots and `Send + Sync`; and
- dynamically generated 1 MiB and 10 MiB documents, including 10 MiB middle
  conversion, insertion, snapshot, and line lookup.

No large fixture is committed and no machine-sensitive time threshold is
used. The complete Workspace result is 88 passed and 0 failed: 28 document,
17 FFI, and 43 source-editor tests.

## Verification record

All commands ran with official rustup Rust 1.97.1, explicit
`MACOSX_DEPLOYMENT_TARGET=14.0`, and the active macOS SDK. Every recorded exit
code was 0.

```bash
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh

rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-document --locked
rustup run 1.97.1 cargo tree -p umark-ffi --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-document --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-document --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```

The FFI script rebuilt the dependency chain and returned exactly `F1`. Its
static library remains arm64 with 432 Mach-O objects: 390 rustup sysroot
objects at minos 11.0 and 42 Umark objects at minos 14.0. The Swift Probe
remains arm64, platform macOS, minos 14.0. No FFI ABI or symbol changed.

The locked GPUI revisions and exact Step 4A internal dependency graph are
unchanged. The known transitive `block v0.1.6` future-incompatibility warning
remains visible and was not papered over.

## Files in Step 4B

- Root dependency lock and notices:
  `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY_NOTICES.md`.
- Document manifest and implementation:
  `crates/umark-document/Cargo.toml`,
  `crates/umark-document/src/lib.rs`, `buffer.rs`, `offset.rs`, `span.rs`,
  `anchor.rs`, `selection.rs`, `encoding.rs`, and `line_ending.rs`.
- Documentation:
  `docs/DOCUMENT_BUFFER.md`,
  `docs/adr/007-document-buffer-and-offset-model.md`,
  `docs/DEPENDENCIES.md`, `docs/IMPLEMENTATION_STATUS.md`, and this handoff.

The user's untracked total-plan Markdown file is not part of this step.

## Known limitations and next step

Step 4B deliberately does not implement:

- the public `EditTransaction`;
- anchor transformation or revision reconciliation;
- Undo/Redo or composition;
- file decoding, BOM stripping/restoration, loading, atomic save, or recovery;
- Markdown parsing;
- GPUI, Source Editor, or Rich Editor integration.

The reserved `transaction.rs`, `undo.rs`, `file_io.rs`, and `recovery.rs`
modules stay empty ownership boundaries.

The next step is **Step 4C: transactions, Anchor migration, and unified
Undo/Redo**. It must reuse Step 4B's private Rope-backed `DocumentBuffer`,
typed offsets, `SourceSpan`, `TextAnchor`, `Selection`, revision model, and
crate-private primitive edit. It must not introduce a second buffer or offset
system.
