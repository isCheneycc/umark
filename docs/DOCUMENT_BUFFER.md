# DocumentBuffer

`umark-document::DocumentBuffer` is Umark's single mutable source of truth for
open Markdown text. It stores the original UTF-8 text in a private Ropey 1.6.1
rope, a monotonic document revision, and metadata that describes encoding,
BOM presence, and the preferred line ending. It does not parse Markdown,
perform file I/O, or own Editor state.

## Position model

UTF-8 byte offsets are the canonical positions persisted across Umark's
document-facing boundaries. Four distinct newtypes prevent accidental mixing:

- `Utf8Offset`: an exact UTF-8 byte boundary;
- `Utf16Offset`: an exact UTF-16 code-unit boundary for platform APIs;
- `CharOffset`: a Unicode scalar-value index, matching Ropey's char index; and
- `LineIndex`: a zero-based real line index.

`SourceSpan` is a half-open UTF-8 range `[start, end)`. Its fallible constructor
rejects reversed endpoints; validating the endpoints against a particular
document remains the responsibility of `DocumentBuffer` or
`DocumentSnapshot`. `TextAnchor` adds `Before` or `After` bias to a UTF-8
position. `Selection` preserves its original anchor/head direction and both
biases rather than normalizing permanently to a range.

All public conversions return `Result`. Umark verifies the reverse conversion
after Ropey maps a byte or UTF-16 index, rejecting a byte inside a multibyte
UTF-8 scalar and a code unit inside a surrogate pair. A legal one-past-the-end
document position is accepted; an index beyond the corresponding length is
not clamped.

Ropey's tree summaries make byte, char, UTF-16, and line index conversions
normally O(log n), plus work bounded to the located rope chunk. Conversion
operates through Ropey indexing/chunk APIs and never materializes the complete
document first.

`DocumentRevision::INITIAL` is zero. Every changed primitive replacement
advances the revision exactly once using checked arithmetic; no-op edits do not
advance it, and exhaustion returns `DocumentError::RevisionExhausted` rather
than wrapping. A snapshot retains the revision it observed at creation.

## Reading text

`chunks()` is the normal non-allocating way to traverse all text.
`slice_to_string()` and `line_to_string()` allocate only the requested range.
`materialize_text()` is an explicit O(n) operation that allocates a complete
`String`; it is suitable for a background parse, debugging, tests, or a clear
export boundary. It must not be called for each key event, layout pass, or
render pass. `DocumentBuffer` deliberately does not implement `Display` or an
implicit conversion to `String`.

The Ropey backend stays private. No Umark public signature accepts or returns
`ropey::Rope`, `RopeSlice`, or Ropey iterators by concrete type. This allows a
future backend upgrade without forcing Source Editor, Rich Editor, Markdown,
Workspace, or FFI to adopt Ropey's package identity or indexing behavior.

## Snapshot model

`DocumentBuffer::snapshot()` clones Ropey's persistent tree rather than
materializing the text. The resulting `DocumentSnapshot` is immutable,
`Send + Sync`, and retains the revision and metadata observed at creation.
Subsequent buffer edits use copy-on-write structure: they do not change the
snapshot's content or revision. A snapshot exposes the same necessary read,
length, conversion, line, chunk, slice, and explicit materialization behavior
without exposing Ropey.

Snapshots are suitable for background parsing and rendering inputs. A caller
must still compare revisions before applying derived results to a newer live
buffer.

## Lines and metadata

With Ropey's `cr_lines` feature enabled and `unicode_lines` disabled, LF, CRLF,
and lone CR are line endings. CRLF is one break. VT, FF, NEL, U+2028, and
U+2029 remain ordinary Markdown content. `line_span()` includes the line
ending; `line_content_span()` excludes LF, CRLF, or CR. An empty document has
one empty line, and text ending in a line break has a final empty line. Only
indices below `len_lines()` identify real lines; document end is represented
by `len_bytes()`, not a fabricated line index.

Text is never normalized when constructed or read. Mixed line endings, a
trailing line ending, and literal U+FEFF content are preserved. Metadata says:

- `TextEncoding::Utf8`: the only supported text encoding in this version;
- `Utf8Bom::{Absent, Present}`: whether future file loading observed a BOM;
  the BOM marker is not stored as an added U+FEFF in the rope; and
- `preferred_line_ending`: which of LF, CRLF, or CR a future edit should insert,
  not a claim that the whole document uses one ending.

Step 4D will decode file bytes, strip an actual leading UTF-8 BOM, detect a
preferred line ending, and construct this metadata. Step 4B constructors do
not reinterpret or normalize supplied `&str` content.

## Mutation boundary

Step 4B contains one crate-private replacement primitive. It validates the
complete UTF-8 byte span before mutation, performs exact byte-to-char mapping,
and increments `DocumentRevision` exactly once for a changed replacement.
Identical replacement text and empty-with-empty insertion are no-ops and keep
the revision. Invalid edits leave both text and revision unchanged.

The primitive is intentionally not public. Step 4C will layer validated
transactions, anchor transformation, and unified undo/redo over it and become
the public mutation path. Step 4B does not implement transactions, undo/redo,
anchor migration, composition, dirty/save-point state, file I/O, recovery,
Markdown parsing, or GPUI integration.
