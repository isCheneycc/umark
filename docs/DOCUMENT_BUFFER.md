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

`DocumentSnapshot::previous_utf8_boundary` accepts an exact UTF-8 boundary,
converts it to `CharOffset`, moves to the preceding character, and converts
back. It returns the unchanged document start when no preceding character
exists. Callers must use this operation instead of subtracting a byte from a
half-open span end.

Ropey's tree summaries make byte, char, UTF-16, and line index conversions
normally O(log n), plus work bounded to the located rope chunk. Conversion
operates through Ropey indexing/chunk APIs and never materializes the complete
document first.

`DocumentRevision::INITIAL` is zero. Every changed primitive replacement
advances the revision exactly once using checked arithmetic; no-op edits do not
advance it, and exhaustion returns `DocumentError::RevisionExhausted` rather
than wrapping. A snapshot retains the revision it observed at creation.

A revision identifies technical text mutation, not saved/dirty state. A
multi-edit transaction advances once per changed primitive, and Undo, Redo,
composition updates, or composition cancel can also advance it. Committed
dirty state instead uses the branch-unique save-point identity described
below.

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

Each snapshot also carries an opaque, process-local `DocumentIdentity` shared
by snapshots from the same buffer. Independent documents can both have
revision zero, so background services use this unforgeable identity to reject
cross-document coalescing or completion. It is not a file identifier, content
hash, persisted value, or replacement for `DocumentRevision`.

Snapshots are suitable for background parsing and rendering inputs. A caller
must still compare revisions before applying derived results to a newer live
buffer.

`snapshot()` can intentionally capture the visible Rope during marked-text
composition for an active view. Background Markdown parsing and Recovery use
`committed_snapshot()`. Normal file persistence uses `snapshot_for_save()` so
it receives both committed bytes and the exact save-point candidate. Both
boundaries reject active composition, preventing transient input-method bytes
from becoming parse, Recovery, or file content. Snapshot also retains
unforgeable committed/transient provenance with a read-only query, so file,
Recovery, and Markdown Parse Service boundaries fail fast even if a caller
passes a general snapshot captured during composition.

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
- `Utf8Bom::{Absent, Present}`: whether strict file loading observed a BOM;
  the BOM marker is not stored as an added U+FEFF in the rope; and
- `preferred_line_ending`: which of LF, CRLF, or CR a future edit should insert,
  not a claim that the whole document uses one ending.

Step 4D strictly decodes file bytes, strips only an actual leading UTF-8 BOM,
detects a preferred line ending, and constructs this metadata. Buffer
constructors do not reinterpret or normalize supplied `&str` content.

## Transaction mutation boundary

Step 4C makes `DocumentBuffer::apply_transaction()` the only public entry for
committed forward text mutation. Source Editor, Rich Editor, image commands,
ordinary input, formatting, paste, and merge all submit the same
revision-guarded `EditTransaction` value. Its `EditKind` describes intent but
does not select another editing engine.

All `TextEdit` ranges are exact UTF-8 spans in the same pre-transaction state.
Overlap and any shared start coordinate are rejected. Application filters
content-identical no-ops, builds a shared Rope candidate, applies changed edits
from right to left, validates the requested post-edit directional selection,
then publishes Rope, revision, committed content-state identity, and history
together. Any error leaves text, revision, dirty state, Undo, and Redo
unchanged. A content no-op does not advance revision, create history, or clear
Redo.

The Step 4B `replace_primitive` foundation remains crate-private. Ropey also
remains private. No Editor, Markdown, Workspace, FFI, or UI caller can bypass
the transaction/history/composition invariants or depend on the concrete Rope
implementation.

## Anchors, selections, and history

`TextAnchor::transformed_by()` defines checked bias behavior for one
replacement. At an insertion point, `Before` remains before inserted bytes and
`After` follows them. For a non-empty replacement, a start/interior anchor
resolves to the corresponding new edge according to bias, the old exclusive
end maps to the new exclusive end, and later positions shift by the exact byte
delta.

`TransactionOutcome` and `HistoryOutcome` return an `AnchorTransform` built
from actual changed edit geometry. It migrates anchors or both selection
endpoints without losing anchor/head direction or bias. `DocumentBuffer` does
not own an editor's current selection or a global anchor registry; callers
submit full before/after selections and apply the returned transform to their
durable anchors.

The document owns one `UndoHistory`. Each entry retains only affected deleted
and inserted UTF-8 fragments, geometry, selection values, kind, group, and
logical state identity—not a materialized document or Rope snapshot. Undo and
Redo verify the live fragments, replay atomically, and restore the recorded
directional selection independently of the view's current caret. Adjacent
transactions with the same explicit `TransactionGroup` form one stack unit.
New changed input clears Redo; rejected and no-op input does not.

## Dirty state and composition

Dirty state compares an opaque, branch-unique committed content-state identity
with a document-bound `DocumentSavePoint`, not a boolean or revision number.
`snapshot_for_save()` atomically captures an immutable snapshot and its exact
save candidate, then closes transaction grouping before background I/O begins.
After durable persistence, `acknowledge_saved()` marks only that captured state:
later edits remain dirty, Undo can return to the persisted state, and a save
point issued by another document is rejected. There is deliberately no API
that marks whichever state happens to be current: only the candidate paired
with the bytes actually persisted can be acknowledged.

Input-method composition is the only public transient mutation path.
`begin_composition()` and `update_composition()` install marked text without
history. Empty marked text cancels an active composition and is ignored while
idle. An unmark signal reports an ambiguous state instead of guessing commit
versus cancel. `commit_composition()` records at most one original-to-final
history transaction, while `cancel_composition()` restores the exact original
fragment and selection without adding history or clearing Redo. During
composition, ordinary transactions, Undo/Redo, `snapshot_for_save()`, and
`committed_snapshot()` are rejected.
Transient/cancel outcomes keep Markdown parse and autosave gates closed; only
committed outcomes open them.

The transaction contract is in `docs/TRANSACTIONS_AND_UNDO.md`. Step 4D's
strict decoding, BOM handling, physical-byte revisions, atomic save, and
Recovery contracts are in `docs/FILE_IO_AND_RECOVERY.md`. File persistence
streams the immutable snapshot returned by `snapshot_for_save()` and
acknowledges that exact candidate only after durable persistence succeeds.
