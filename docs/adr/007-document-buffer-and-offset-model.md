# ADR 007: DocumentBuffer and Offset Model

## Status

Accepted on 2026-08-21 by Step 4B.

## Context

Umark needs one text source of truth that can support large Markdown documents,
native macOS UTF-16 boundaries, background snapshots, future transactions, and
exact source spans. A flat `String` makes mid-document edits O(n) and encourages
full-document cloning. Bare `usize` positions cannot distinguish UTF-8 bytes,
Unicode scalar values, UTF-16 code units, and lines. Exposing a third-party
rope would make every downstream crate depend on its package identity and
indexing semantics.

The document crate is a dependency of Markdown and therefore enters the FFI
link graph through `umark-ffi -> umark-markdown -> umark-document`. Its backend
and dependencies must preserve the accepted macOS 14 arm64 FFI boundary.

## Decision

`DocumentBuffer` owns a private Ropey rope, a `DocumentRevision`, and
`DocumentMetadata`. UTF-8 byte offsets are canonical. Public position APIs use
the distinct `Utf8Offset`, `Utf16Offset`, `CharOffset`, and `LineIndex` types.
UTF-16 exists only as a typed platform-boundary representation, not as the
stored text encoding.

`SourceSpan` is a fallibly constructed, half-open UTF-8 range. `TextAnchor`
combines a UTF-8 offset with `AnchorBias`, and `Selection` preserves its
anchor/head direction. Step 4B defines these values but defers transformations
across edits to Step 4C.

## Why Ropey 1.6.1

Ropey 1.6.1 is a stable release with tree-based editing, cheap structural
cloning, byte/char/UTF-16/line summaries, chunk traversal, and fallible index
APIs. It supports the exact conversions and immutable snapshot behavior Umark
requires without materializing the complete document. The Workspace pins
`=1.6.1` so a dependency resolution cannot silently alter indexing or line
semantics.

## Why not Ropey 2 beta

Ropey 2.0.0-beta.1 is not selected for Umark's document model because the
core persistence and editing boundary should not start on a prerelease API.
It remains present as a pre-existing dependency of the pinned upstream GPUI
graph. Cargo therefore resolves both 1.6.1 and 2.0.0-beta.1, but no shared
public Ropey type connects them.

## Feature selection

Ropey default features are disabled. Umark enables exactly:

- `simd`, to retain accelerated string-index operations; and
- `cr_lines`, to recognize LF, CRLF, and lone CR, with CRLF as one line break.

The default `unicode_lines` feature is deliberately absent. VT, FF, NEL,
U+2028, and U+2029 are not treated as Markdown line endings.

## UTF-8 byte offset as canonical position

Markdown source maps, file bytes, FFI payloads, and source spans align naturally
with UTF-8. Umark therefore stores persistent positions and spans as typed UTF-8
byte offsets. Char and line indices are derived views. Different offset types
have explicit constructors and accessors but no implicit arithmetic or
cross-encoding conversion.

## UTF-16 platform boundary

AppKit and other native text APIs commonly describe positions as UTF-16 code
units. `Utf16Offset` makes that boundary explicit. The document remains UTF-8;
conversion occurs at the boundary through `DocumentBuffer` or a snapshot.

## Exact-boundary validation

Ropey may map an index inside a UTF-8 scalar or UTF-16 surrogate pair to the
containing char. Umark does not accept that rounding. After a forward mapping,
it performs the reverse mapping and requires equality with the requested
index. A mismatch is an `InvalidUtf8Boundary` or `InvalidUtf16Boundary` error.
Out-of-range char and line positions, reversed spans, and revision exhaustion
also return typed errors rather than panicking or clamping. The exact document
end is a valid position.

## Private Rope backend

The rope fields in both buffer and snapshot are private. Public methods expose
Umark types, `&str` chunks behind opaque iterators, owned strings at explicit
allocation boundaries, and typed errors. They never expose Ropey concrete
types. Other Umark crates must not add a direct Ropey dependency merely to
operate on a `DocumentBuffer`.

## Snapshot model

`DocumentSnapshot` clones the persistent Ropey structure, capturing revision
and metadata without materializing the text. It is immutable and `Send + Sync`.
Later live edits do not change the snapshot's text or revision. Background
consumers must use the captured revision when deciding whether derived work is
still current.

## Line-ending policy

The rope preserves all original text bytes. LF, CRLF, and lone CR delimit
lines; CRLF is never split. A preferred line ending in metadata guides future
insertions but does not describe or normalize an entire mixed-ending document.
BOM presence is explicit metadata and is not represented by injecting U+FEFF
into the rope. File-byte BOM removal and preferred-ending detection belong to
Step 4D.

## Primitive edit boundary

Step 4B provides one crate-private replacement primitive so correctness and
revision behavior can be tested before transactions exist. It validates the
entire span first, converts exact UTF-8 boundaries to a Ropey char range, and
then removes/inserts only that range. A changed edit increments the revision
once with checked arithmetic. An identical replacement is a no-op. No public
caller can bypass the future transaction layer; Step 4C will own the public
mutation API, anchor migration, and unified undo/redo.

## Consequences

- Large-document edits and snapshots use Ropey's shared tree rather than flat
  full-text copies.
- Encoding confusion becomes a type error or an explicit conversion error.
- Exact validation adds a reverse-index check at external position boundaries.
- Explicit materialization remains available but is recognizable as O(n) and
  allocating at each call site.
- The document model can change rope implementation without breaking public
  consumers, provided its semantic contract remains stable.
- Two Ropey versions remain in the lockfile until the independent GPUI graph
  changes; this does not change ADR 006's internal Umark dependency graph.

## Rejected alternatives

### Flat `String` or `Vec<u8>` storage

Rejected because mid-document edits and immutable snapshots require copying
large suffixes or whole documents and invite accidental full-text work on the
keystroke path.

### Ropey 2.0 beta for version unification

Rejected because an unrelated upstream GPUI dependency is not a reason to put
Umark's durable document boundary on a prerelease API.

### Public Ropey access

Rejected because it leaks backend identity and indexing behavior into Editors,
Markdown, Workspace, and FFI, making a later backend upgrade ecosystem-wide.

### Bare `usize` positions

Rejected because the compiler cannot distinguish bytes, UTF-16 code units,
chars, and lines, and invalid implicit conversions would surface as text
corruption or native selection bugs.

### Normalize all line endings

Rejected because opening and editing a mixed-ending document must not rewrite
unrelated source bytes. Metadata records only the preferred future insertion.

### Public primitive mutation

Rejected because it would let Editors bypass Step 4C transactions, anchor
transforms, and undo/redo invariants.

## Upgrade procedure

1. Choose and pin a stable Ropey release independently from GPUI's version.
2. Audit default and optional features, especially line-ending behavior and
   UTF-16 summary/index APIs.
3. Confirm required conversions stay tree/chunk based and do not materialize
   the complete text.
4. Update only the Umark document dependency and its exact lockfile entries;
   do not update the GPUI revision as a side effect.
5. Verify public rustdoc contains no Ropey concrete type.
6. Run exact-boundary, mixed-line-ending, revision, snapshot isolation,
   `Send + Sync`, primitive edit, 1 MB, and 10 MB tests.
7. Run the locked Workspace checks, crate dependency graph assertion, and FFI
   probe, including arm64 and macOS 14 deployment inspection.
8. Update dependency policy, third-party notices, this ADR, and the Step
   handoff in the same commit.
